//! Native read-only library roots. All paths on the wire use '/'.
mod s3;
use anyhow::{Context, Result, ensure};
pub use s3::{Location, cancellable};
use sigmund_core::{
    analysis::{Entry, Page},
    recording::{Session, is_sigmf},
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

fn component(s: &str) -> bool {
    !matches!(s, "" | "." | "..") && !s.contains(['/', '\\', ':', '\0'])
}

fn relative(path: &str) -> Result<()> {
    ensure!(
        path.is_empty() || path.split('/').all(component),
        "Invalid library path"
    );
    Ok(())
}

fn checked(root: &Path, path: &str) -> Result<PathBuf> {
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
    (component(name) && (directory || is_sigmf(Path::new(name)))).then(|| Entry {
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

    pub fn open(&self, path: &str) -> Result<Arc<Session>> {
        relative(path)?;
        ensure!(is_sigmf(Path::new(path)), "Choose a SigMF recording");
        Session::resolve(Path::new(path), |p| self.input(p))
    }

    pub fn open_set(&self, paths: &[String], require_utc: bool) -> Result<Arc<Session>> {
        for path in paths {
            relative(path)?;
            ensure!(is_sigmf(Path::new(path)), "Choose a SigMF recording");
        }
        Session::resolve_set(paths, require_utc, |p| self.input(p))
    }

    fn input(&self, path: &Path) -> Result<Input> {
        let key = path.to_str().context("Invalid recording path")?;
        #[cfg(windows)]
        let key = &key.replace('\\', "/");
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
