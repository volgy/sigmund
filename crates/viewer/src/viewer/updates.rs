//! Desktop release notifications. Only the browser downloads packages.
use super::{GOLD, MUTED};
use anyhow::{Context as _, Result, ensure};
use directories::ProjectDirs;
use eframe::egui::{Button, Context, Ui};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Read,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, SystemTime},
};

const RELEASES: &str = "https://github.com/volgy/sigmund/releases";
const LATEST: &str = "https://api.github.com/repos/volgy/sigmund/releases/latest";
const INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

fn archive(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("macos", "aarch64") => Some("macos-arm64.dmg"),
        ("windows", "x86_64") => Some("windows-x86_64.zip"),
        ("linux", "x86_64") => Some("linux-x86_64.tar.gz"),
        ("linux", "aarch64") => Some("linux-arm64.tar.gz"),
        _ => None,
    }
}

fn download_url(version: &Version) -> Option<String> {
    let suffix = archive(std::env::consts::OS, std::env::consts::ARCH)?;
    Some(format!(
        "{RELEASES}/download/v{version}/sigmund-{version}-{suffix}"
    ))
}

#[derive(Serialize, Deserialize)]
pub(super) struct Release {
    pub version: Version,
    download: Option<String>,
}

impl Release {
    // A cached URL must still match this platform and the canonical GitHub URL.
    fn package(&self) -> Option<String> {
        download_url(&self.version).filter(|url| self.download.as_ref() == Some(url))
    }
}

fn parse(json: serde_json::Value) -> Result<Release> {
    ensure!(json["draft"] == false && json["prerelease"] == false);
    let tag = json["tag_name"]
        .as_str()
        .and_then(|s| s.strip_prefix('v'))
        .context("Missing version")?;
    let version = Version::parse(tag)?;
    ensure!(version.pre.is_empty() && version.build.is_empty());
    let assets = json["assets"].as_array().context("Missing assets")?;
    let download = download_url(&version).filter(|url| {
        assets
            .iter()
            .any(|asset| asset["browser_download_url"] == url.as_str())
    });
    Ok(Release { version, download })
}

fn fetch() -> Result<Release> {
    let response = ureq::get(LATEST)
        .set("User-Agent", "Sigmund")
        .timeout(Duration::from_secs(10))
        .call()?;
    parse(serde_json::from_reader(
        response.into_reader().take(1024 * 1024),
    )?)
}

#[derive(Default, Serialize, Deserialize)]
struct Cache {
    checked: Option<SystemTime>,
    latest: Option<Release>,
}

impl Cache {
    fn delay(&self, now: SystemTime) -> Duration {
        self.checked
            .and_then(|t| now.duration_since(t).ok())
            .map_or(Duration::ZERO, |age| INTERVAL.saturating_sub(age))
    }
}

pub(super) struct Updates {
    current: Version,
    dirs: Option<ProjectDirs>,
    automatic: bool,
    cache: Cache,
    pending: Option<Receiver<Result<Release>>>,
    failed: bool,
    save_failed: bool,
}

impl Updates {
    pub fn new() -> Self {
        // Only CI's tagged packages opt into network access at launch.
        let dirs = option_env!("SIGMUND_RELEASE_TAG")
            .and_then(|_| ProjectDirs::from("com", "volgy", "sigmund"));
        let automatic = dirs.as_ref().is_some_and(|d| {
            matches!(
                d.config_dir().join("disable-update-checks").try_exists(),
                Ok(false)
            )
        });
        let cache = dirs
            .as_ref()
            .and_then(|d| fs::read(d.cache_dir().join("updates.json")).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            current: Version::parse(env!("CARGO_PKG_VERSION")).unwrap(),
            dirs,
            automatic,
            cache,
            pending: None,
            failed: false,
            save_failed: false,
        }
    }

    pub fn available(&self) -> Option<&Release> {
        self.cache
            .latest
            .as_ref()
            .filter(|release| release.version > self.current)
    }

    fn check(&mut self, ctx: &Context) {
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        self.failed = false;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(fetch());
            ctx.request_repaint();
        });
    }

    pub fn poll(&mut self, ctx: &Context) {
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => return,
                Ok(Ok(release)) => self.cache.latest = Some(release),
                _ => self.failed = true,
            }
            self.pending = None;
            self.cache.checked = Some(SystemTime::now());
            if let Some(dirs) = &self.dirs {
                let dir = dirs.cache_dir();
                let _ = fs::create_dir_all(dir).and_then(|_| {
                    fs::write(dir.join("updates.json"), serde_json::to_vec(&self.cache)?)
                });
            }
        }
        if self.automatic {
            let delay = self.cache.delay(SystemTime::now());
            if delay.is_zero() {
                self.check(ctx);
            } else {
                ctx.request_repaint_after(delay);
            }
        }
    }

    pub fn show(&mut self, ui: &mut Ui) {
        ui.separator();
        if let Some(release) = self.available() {
            let version = &release.version;
            ui.colored_label(GOLD, format!("Sigmund {version} is available"));
            ui.horizontal(|ui| {
                let notes = format!("{RELEASES}/tag/v{version}");
                if let Some(url) = release.package() {
                    ui.hyperlink_to("Download update", url);
                    ui.hyperlink_to("Release notes", notes);
                } else {
                    ui.hyperlink_to("View release and downloads", notes);
                }
            });
        }
        ui.horizontal(|ui| {
            if ui
                .add_enabled(self.pending.is_none(), Button::new("Check for updates"))
                .clicked()
            {
                self.check(ui.ctx());
            }
            if self.pending.is_some() {
                ui.spinner();
            } else if self.failed {
                ui.colored_label(MUTED, "Could not check for updates.");
            } else if self.cache.latest.is_some() && self.available().is_none() {
                ui.colored_label(MUTED, "No newer stable release.");
            }
        });
        if let Some(dirs) = &self.dirs {
            if ui
                .checkbox(&mut self.automatic, "Automatically check for updates daily")
                .changed()
            {
                let dir = dirs.config_dir();
                let path = dir.join("disable-update-checks");
                self.save_failed = if self.automatic {
                    fs::remove_file(path)
                } else {
                    fs::create_dir_all(dir).and_then(|_| fs::write(path, []))
                }
                .is_err();
                ui.ctx().request_repaint();
            }
            if self.save_failed {
                ui.colored_label(GOLD, "Could not save the update preference.");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_stable_releases_with_matching_archives_offer_downloads() {
        let mut json = json!({
            "tag_name": "v0.10.0", "draft": false, "prerelease": false,
            "assets": [
                {"browser_download_url": "https://github.com/volgy/sigmund/releases/download/v0.10.0/sigmund-0.10.0-macos-arm64.dmg"},
                {"browser_download_url": "https://github.com/volgy/sigmund/releases/download/v0.10.0/sigmund-0.10.0-linux-arm64.tar.gz"},
                {"browser_download_url": "https://github.com/volgy/sigmund/releases/download/v0.10.0/sigmund-0.10.0-linux-x86_64.tar.gz"},
                {"browser_download_url": "https://github.com/volgy/sigmund/releases/download/v0.10.0/sigmund-0.10.0-windows-x86_64.zip"}
            ]
        });
        let release = parse(json.clone()).unwrap();
        assert_eq!(release.package(), download_url(&Version::new(0, 10, 0)));
        assert_eq!(archive("macos", "aarch64"), Some("macos-arm64.dmg"));
        assert_eq!(archive("macos", "x86_64"), None);
        json["assets"] = json!([{"browser_download_url": "https://example.org/package.zip"}]);
        assert!(parse(json.clone()).unwrap().package().is_none());
        for (field, value) in [
            ("draft", json!(true)),
            ("prerelease", json!(true)),
            ("tag_name", json!("v0.10.0-rc.1")),
            ("tag_name", json!("vbad")),
        ] {
            let mut invalid = json.clone();
            invalid[field] = value;
            assert!(parse(invalid).is_err());
        }
    }

    #[test]
    fn daily_check_survives_restart_and_clock_changes() {
        let now = SystemTime::now();
        let mut cache = Cache::default();
        assert!(cache.delay(now).is_zero());
        cache.checked = Some(now);
        let restored: Cache = serde_json::from_slice(&serde_json::to_vec(&cache).unwrap()).unwrap();
        assert_eq!(restored.delay(now), INTERVAL);
        assert_eq!(
            restored.delay(now + INTERVAL - Duration::from_secs(1)),
            Duration::from_secs(1)
        );
        assert!(restored.delay(now + INTERVAL).is_zero());
        assert!(restored.delay(now - Duration::from_secs(1)).is_zero());
    }

    #[test]
    fn failed_refresh_preserves_a_known_update() {
        let ctx = Context::default();
        let mut updates = Updates::new();
        updates.dirs = None;
        updates.automatic = false;
        updates.current = Version::new(0, 9, 0);
        let (tx, rx) = mpsc::channel();
        updates.pending = Some(rx);
        updates.poll(&ctx);
        assert!(updates.pending.is_some());
        tx.send(Ok(Release {
            version: Version::new(0, 10, 0),
            download: None,
        }))
        .unwrap();
        updates.poll(&ctx);
        assert!(updates.available().is_some());
        let (tx, rx) = mpsc::channel();
        updates.pending = Some(rx);
        tx.send(Err(anyhow::anyhow!("offline"))).unwrap();
        updates.poll(&ctx);
        assert!(updates.failed && updates.available().is_some());
        updates.current = Version::new(0, 10, 0);
        assert!(updates.available().is_none());
        updates.current = Version::new(0, 11, 0);
        assert!(updates.available().is_none());
    }
}
