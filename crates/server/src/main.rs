//! Read-only analysis service for explicitly configured library roots.
use anyhow::{Context, Result, ensure};
use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use sigmund_core::{
    analysis::Location,
    analysis::{Reply, Request},
    recording::Session,
};
use std::{
    collections::BTreeMap,
    env,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tokio::sync::Semaphore;
use tower_http::services::ServeDir;

use sigmund_storage::Root;

#[derive(Default)]
struct Libraries(BTreeMap<String, Root>);

impl Libraries {
    fn add(&mut self, spec: &str) -> Result<()> {
        let (name, path) = spec
            .split_once('=')
            .context("Use --library NAME=DIR or NAME=s3://bucket/prefix/")?;
        let name = name.trim();
        ensure!(
            !name.is_empty() && !path.is_empty() && !self.0.contains_key(name),
            "Missing or duplicate library name or path"
        );
        let root = if path.starts_with("s3://") {
            sigmund_storage::Location {
                name: name.into(),
                uri: path.into(),
                ..Default::default()
            }
            .root()?
        } else {
            Root::disk(Path::new(path))?
        };
        self.0.insert(name.into(), root);
        Ok(())
    }
    fn get(&self, location: &Location) -> Result<&Root> {
        self.0.get(&location.library).context("Unknown library")
    }
}

struct Library {
    roots: Libraries,
    sessions: Mutex<Vec<Arc<Session>>>,
    slots: Arc<Semaphore>,
}

impl Library {
    fn new(roots: Libraries) -> Self {
        Self {
            roots,
            sessions: Mutex::default(),
            slots: Arc::new(Semaphore::new(4)),
        }
    }
    fn handle(&self, request: Request) -> Result<Reply> {
        match request {
            Request::BuildInfo => Ok(Reply::BuildInfo(sigmund_core::BUILD.into())),
            Request::Libraries => Ok(Reply::Libraries(self.roots.0.keys().cloned().collect())),
            Request::List(loc, token) => {
                Ok(Reply::Page(self.roots.get(&loc)?.list(&loc.path, token)?))
            }
            Request::Open(_) => anyhow::bail!("Use a configured library"),
            Request::OpenLibrary(loc) => {
                let mut session = self.roots.get(&loc)?.open(&loc.path)?;
                let key = format!("{:?}/{:?}/{}", loc.library, loc.path, session.key);
                Arc::get_mut(&mut session).unwrap().key = key;
                let info = session.describe();
                let mut sessions = self.sessions.lock().unwrap();
                sessions.retain(|s| s.key != session.key);
                if sessions.len() >= 8 {
                    sessions.remove(0);
                }
                sessions.push(session);
                Ok(Reply::Opened(info))
            }
            Request::Analyze { key, job } => {
                let session = self
                    .sessions
                    .lock()
                    .unwrap()
                    .iter()
                    .find(|s| s.key == key)
                    .cloned()
                    .context("Recording changed or session expired. Reopen it to continue.")?;
                session.analyze(job)
            }
        }
    }
}

async fn analyze(State(library): State<Arc<Library>>, body: Bytes) -> Response {
    let Ok(request) = postcard::from_bytes(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Ok(permit) = library.slots.clone().try_acquire_owned() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let token = sigmund_storage::CancellationToken::new();
    let _cancel_on_disconnect = token.clone().drop_guard();
    let result = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let response = sigmund_storage::cancellable(token, || library.handle(request))
            .map_err(|e| e.to_string());
        postcard::to_allocvec(&response)
    })
    .await;
    match result {
        Ok(Ok(bytes)) => (
            [
                (header::CONTENT_TYPE, "application/octet-stream"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            bytes,
        )
            .into_response(),
        _ => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

#[cfg(feature = "embed-web")]
async fn embedded(uri: axum::http::Uri) -> Response {
    // Trunk.toml disables filename hashing. Only serve the viewer's known assets.
    let (mime, data): (&str, &'static [u8]) = match uri.path() {
        "/" | "/index.html" => (
            "text/html; charset=utf-8",
            include_bytes!("../../../dist/index.html"),
        ),
        "/worker.js" => ("text/javascript", include_bytes!("../../../dist/worker.js")),
        "/sigmund.js" => (
            "text/javascript",
            include_bytes!("../../../dist/sigmund.js"),
        ),
        "/sigmund_bg.wasm" => (
            "application/wasm",
            include_bytes!("../../../dist/sigmund_bg.wasm"),
        ),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    (
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        data,
    )
        .into_response()
}

#[tokio::main]
async fn main() -> Result<()> {
    let mut args = env::args().skip(1);
    let mut roots = Libraries::default();
    let mut bind = "127.0.0.1:8080".to_string();
    let mut web = None;
    let usage = "sigmund-server [--library NAME=DIR|s3://bucket/prefix/ ...] [--bind 127.0.0.1:8080] [--web DIR] | --version";
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--version" | "-V" => {
                println!("sigmund-server {}", sigmund_core::BUILD);
                return Ok(());
            }
            "--library" => roots.add(&args.next().context(usage)?)?,
            "--bind" => bind = args.next().context(usage)?,
            "--web" => web = Some(PathBuf::from(args.next().context(usage)?)),
            "--help" | "-h" => {
                println!("{usage}");
                return Ok(());
            }
            _ => anyhow::bail!(usage),
        }
    }
    let library = Library::new(roots);
    let mut app = Router::new()
        .route("/api/v2/analysis", post(analyze))
        .layer(DefaultBodyLimit::max(16384));
    #[cfg(not(feature = "embed-web"))]
    let web = web.or_else(|| {
        Path::new("dist/index.html")
            .is_file()
            .then(|| "dist".into())
    });
    #[cfg(feature = "embed-web")]
    if web.is_none() {
        app = app.fallback(axum::routing::get(embedded));
    }
    if let Some(web) = web {
        ensure!(web.join("index.html").is_file(), "Missing web index.html");
        let assets = web.canonicalize()?;
        ensure!(
            library.roots.0.values().all(|root| match root {
                Root::Disk(dir) => !dir.starts_with(&assets) && !assets.starts_with(dir),
                _ => true,
            }),
            "Do not serve recordings as web assets"
        );
        app = app.fallback_service(ServeDir::new(web));
    }
    let listener = tokio::net::TcpListener::bind(bind).await?;
    println!(
        "Sigmund at http://{} • {} libraries • no authentication",
        listener.local_addr()?,
        library.roots.0.len()
    );
    axum::serve(listener, app.with_state(Arc::new(library))).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sigmund_core::{
        analysis::*,
        dsp::{Probe, Settings},
    };
    use std::fs;

    #[test]
    fn nested_libraries_are_independent() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut roots = Libraries::default();
        for (name, count) in [("Lab", 8), ("Field", 12)] {
            let base = dir.path().join(name);
            let nested = base.join("day one");
            fs::create_dir_all(&nested)?;
            fs::write(
                nested.join("tone.sigmf-meta"),
                r#"{"global":{"core:version":"1.2.6","core:datatype":"ci8","core:sample_rate":1000000},"captures":[{"core:sample_start":0}],"annotations":[]}"#,
            )?;
            fs::write(nested.join("tone.sigmf-data"), vec![0; count * 2])?;
            roots.add(&format!("{name}={}", base.display()))?;
        }
        let library = Library::new(roots);
        let open = |name: &str, path: &str| {
            library.handle(Request::OpenLibrary(Location {
                library: name.into(),
                path: path.into(),
            }))
        };
        let path = "day one/tone.sigmf-data";
        let Reply::Opened(a) = open("Lab", path)? else {
            panic!()
        };
        let Reply::Opened(b) = open("Field", path)? else {
            panic!()
        };
        assert_ne!(a.key, b.key);
        assert_eq!((a.len, b.len), (8, 12));
        assert!(open("Lab", "../Field/day one/tone.sigmf-data").is_err());
        assert!(open("Unknown", path).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.path().join("Field"), dir.path().join("Lab/link"))?;
            assert!(open("Lab", "link/day one/tone.sigmf-meta").is_err());
        }
        Ok(())
    }

    #[test]
    fn only_library_recordings_can_be_analyzed() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut roots = Libraries::default();
        let spec = format!("Lab={}", dir.path().display());
        roots.add(&spec)?;
        assert!(roots.add(&spec).is_err());
        let library = Library::new(roots);
        let loc = |p: &str| Location {
            library: "Lab".into(),
            path: p.into(),
        };
        let open = |p: &str| library.handle(Request::OpenLibrary(loc(p)));
        let name = "tone.sigmf-meta";
        fs::write(
            dir.path().join(name),
            r#"{"global":{"core:version":"1.2.6","core:datatype":"ci8","core:sample_rate":1000000},"captures":[{"core:sample_start":0}],"annotations":[]}"#,
        )?;
        fs::write(dir.path().join("tone.sigmf-data"), [64, 0].repeat(8192))?;
        let Reply::Page(page) = library.handle(Request::List(loc(""), None))? else {
            panic!()
        };
        assert_eq!(page.entries.len(), 2);
        assert!(open("../tone.sigmf-meta").is_err());
        assert!(open("tone.sigmf-data").is_ok());
        assert!(library.handle(Request::Open(name.into())).is_err());
        let Reply::Opened(info) = open(name)? else {
            panic!()
        };
        let job = Job::Image(Tile {
            channel: 0,
            start: 2048,
            step: 16,
            cfg: Settings::default(),
            first_bin: 0,
            bins: 2048,
        });
        let request = |key| Request::Analyze { key, job };
        assert!(library.handle(request("stale".into())).is_err());
        let encoded = postcard::to_allocvec(&request(info.key))?;
        let reply = library.handle(postcard::from_bytes(&encoded)?)?;
        let Reply::Image(_, data) = reply else {
            panic!()
        };
        assert_eq!(data.len(), WIDTH * HEIGHT);
        assert_eq!(data[(HEIGHT / 2 - 1) * WIDTH], 231);
        #[cfg(unix)]
        {
            let alias = dir.path().join("linked.sigmf-data");
            std::os::unix::fs::symlink(dir.path().join("tone.sigmf-data"), alias)?;
            fs::copy(dir.path().join(name), dir.path().join("linked.sigmf-meta"))?;
            assert!(open("linked.sigmf-meta").is_err());
        }
        Ok(())
    }
    fn remote(agent: &ureq::Agent, url: &str, request: Request) -> anyhow::Result<Reply> {
        use std::io::Read;
        let body = postcard::to_allocvec(&request)?;
        let mut bytes = vec![];
        agent
            .post(&format!("{url}/api/v2/analysis"))
            .set("Content-Type", "application/octet-stream")
            .send_bytes(&body)?
            .into_reader()
            .take(32 * 1024 * 1024)
            .read_to_end(&mut bytes)?;
        postcard::from_bytes::<sigmund_core::analysis::Response>(&bytes)?
            .map_err(anyhow::Error::msg)
    }

    #[test]
    #[ignore = "requires a running Sigmund server and a local copy of the same recording"]
    fn desktop_matches_server() -> anyhow::Result<()> {
        let url = std::env::var("SIGMUND_TEST_URL")?;
        let path = std::env::var("SIGMUND_TEST_PATH")?;
        let agent = ureq::Agent::new();
        let Reply::BuildInfo(build) = remote(&agent, &url, Request::BuildInfo)? else {
            panic!("Missing server build information")
        };
        assert_eq!(build.lines().next(), Some(sigmund_core::VERSION));
        let session = Session::open(Path::new(&path))?;
        let info = session.describe();
        let Reply::Libraries(names) = remote(&agent, &url, Request::Libraries)? else {
            panic!()
        };
        assert_eq!(names, ["Lab"]);
        let loc = Location {
            library: "Lab".into(),
            path: info.name.clone(),
        };
        let Reply::Opened(server) = remote(&agent, &url, Request::OpenLibrary(loc))? else {
            panic!()
        };
        assert_eq!(server.len, info.len);
        let cfg = Settings::default();
        let time = (info.len / 2) as i64;
        for job in [
            Job::Image(Tile {
                channel: 0,
                start: time as u64,
                step: 1,
                cfg,
                first_bin: 0,
                bins: cfg.n,
            }),
            Job::Psd(PsdRequest {
                channel: 0,
                cfg,
                start: 0,
                end: info.len,
                band: None,
            }),
            Job::Trace(Probe {
                channel: 0,
                time,
                cfg,
                span: 2048,
                band: None,
            }),
        ] {
            let request = Request::Analyze {
                key: server.key.clone(),
                job,
            };
            let a = session.analyze(job)?;
            let b = remote(&agent, &url, request)?;
            assert_eq!(postcard::to_allocvec(&a)?, postcard::to_allocvec(&b)?);
        }
        Ok(())
    }
}
