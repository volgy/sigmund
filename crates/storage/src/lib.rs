//! Native read-only library roots. All paths on the wire use '/'.
mod s3;
use anyhow::{Context, Result, ensure};
pub use s3::{Location, cancellable};
use sigmund_core::{
    analysis::{Entry, Page},
    recording::{Session, is_sigmf, valid_component},
    storage::Input,
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};
pub use tokio_util::sync::CancellationToken;

const PAGE: usize = 256;

#[derive(Clone)]
pub enum Root {
    Disk(PathBuf),
    Bucket(Arc<s3::Bucket>),
}

fn relative(path: &str) -> Result<()> {
    ensure!(
        path.is_empty() || path.split('/').all(valid_component),
        "Invalid library path"
    );
    Ok(())
}

fn checked(root: &Path, path: &str) -> Result<PathBuf> {
    // Reject drive prefixes and alternate data streams before pushing any
    // component onto the native Windows library root.
    ensure!(
        !cfg!(windows) || !path.contains(':'),
        "Invalid Windows library path"
    );
    let mut p = root.to_owned();
    if !path.is_empty() {
        for part in path.split('/') {
            p.push(part);
            let info = p
                .symlink_metadata()
                .with_context(|| format!("Cannot access {part}"))?;
            ensure!(!info.is_symlink(), "Links are not allowed");
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                ensure!(
                    info.file_attributes() & 0x400 == 0,
                    "Reparse points are not allowed"
                );
            }
        }
    }
    ensure!(p.canonicalize()?.starts_with(root), "Outside library");
    Ok(p)
}

fn entry(name: &str, directory: bool) -> Option<Entry> {
    (valid_component(name) && (directory || is_sigmf(Path::new(name)))).then(|| Entry {
        name: name.into(),
        directory,
    })
}

impl Root {
    pub fn disk(path: &Path) -> Result<Self> {
        let root = path.canonicalize()?;
        ensure!(root.is_dir(), "Expected a recordings directory");
        Ok(Self::Disk(root))
    }

    pub fn list(&self, path: &str, token: Option<String>) -> Result<Page> {
        relative(path)?;
        let mut page = match self {
            Self::Bucket(b) => b.list(path, token)?,
            Self::Disk(root) => {
                let mut entries = Vec::new();
                for item in fs::read_dir(checked(root, path)?)? {
                    let item = item?;
                    let kind = item.file_type()?;
                    if (kind.is_dir() || kind.is_file())
                        && let Some(name) = item.file_name().to_str()
                        && (!cfg!(windows) || !name.contains(':'))
                        && let Some(e) = entry(name, kind.is_dir())
                    {
                        entries.push(e);
                    }
                }
                entries.sort_by(|a, b| a.name.cmp(&b.name));
                let start = token.map(|s| s.parse::<usize>()).transpose()?.unwrap_or(0);
                let end = start.saturating_add(PAGE);
                let next = (entries.len() > end).then(|| end.to_string());
                Page {
                    entries: entries.into_iter().skip(start).take(PAGE).collect(),
                    next,
                }
            }
        };
        page.entries
            .sort_by(|a, b| b.directory.cmp(&a.directory).then(a.name.cmp(&b.name)));
        Ok(page)
    }

    // Keep keys relative even when the first component looks like a Windows
    // drive (e.g. "A:01"). Strip this internal prefix before accessing storage.
    fn recording_path(key: &str) -> Result<String> {
        relative(key)?;
        let path = format!("./{key}");
        ensure!(is_sigmf(Path::new(&path)), "Choose a SigMF recording");
        Ok(path)
    }

    pub fn open(&self, path: &str) -> Result<Arc<Session>> {
        let path = Self::recording_path(path)?;
        Session::resolve(Path::new(&path), |p| self.input(p))
    }

    pub fn open_set(&self, paths: &[String], require_utc: bool) -> Result<Arc<Session>> {
        let paths = paths
            .iter()
            .map(|p| Self::recording_path(p))
            .collect::<Result<Vec<_>>>()?;
        Session::resolve_set(&paths, require_utc, |p| self.input(p))
    }

    fn input(&self, path: &Path) -> Result<Input> {
        let key = path.to_str().context("Invalid recording path")?;
        #[cfg(windows)]
        let key = &key.replace('\\', "/");
        let key = key.strip_prefix("./").context("Invalid recording path")?;
        relative(key)?;
        match self {
            Self::Disk(root) => {
                let p = checked(root, key)?;
                ensure!(p.is_file(), "Expected regular file");
                Input::disk(&p)
            }
            Self::Bucket(b) => b.open(key),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_keys_require_normal_components() {
        for path in [
            "/a:b", "a:b//x", "a:b/./x", "a:b/../x", "a:b/..", "x\\y:z", "x\0y",
        ] {
            assert!(relative(path).is_err(), "{path:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn timestamped_disk_library() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let folder = dir.path().join("run:01");
        fs::create_dir(&folder)?;
        fs::write(
            folder.join("12:34:56.sigmf-meta"),
            r#"{"global":{"core:version":"1.2.6","core:datatype":"ci8","core:sample_rate":1000000},"captures":[{"core:sample_start":0}],"annotations":[]}"#,
        )?;
        fs::write(folder.join("12:34:56.sigmf-data"), [0; 32])?;
        let root = Root::disk(dir.path())?;
        assert_eq!(root.list("", None)?.entries[0].name, "run:01");
        let page = root.list("run:01", None)?;
        assert_eq!(page.entries.len(), 2);
        assert_eq!(root.open("run:01/12:34:56.sigmf-data")?.len, 16);
        assert_eq!(
            root.open_set(&["run:01/12:34:56.sigmf-meta".into()], false)?
                .len,
            16
        );
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn windows_disk_rejects_drive_prefixes_and_streams() -> Result<()> {
        let dir = tempfile::tempdir()?;
        for key in [
            "C:/run.sigmf-data",
            "dir/C:run.sigmf-meta",
            "run:stream.sigmf-data",
        ] {
            assert_eq!(
                checked(dir.path(), key).unwrap_err().to_string(),
                "Invalid Windows library path"
            );
        }
        Ok(())
    }

    #[test]
    fn paginated_subdirectory() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let folder = dir.path().join("captures");
        fs::create_dir(&folder)?;
        for n in 0..=PAGE {
            fs::write(folder.join(format!("{n}.sigmf-meta")), [])?;
        }
        fs::write(folder.join("private.txt"), [])?;
        let root = Root::disk(dir.path())?;
        assert!(root.list("/captures", None).is_err());
        assert!(root.list("captures/..", None).is_err());
        let first = root.list("captures", None)?;
        assert_eq!(first.entries.len(), PAGE);
        let last = root.list("captures", first.next)?;
        assert_eq!(last.entries.len(), 1);
        assert!(last.next.is_none());
        assert!(!first.entries.iter().any(|e| e.name == last.entries[0].name));
        Ok(())
    }
}
