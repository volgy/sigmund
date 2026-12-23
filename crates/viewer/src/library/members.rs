//! The inputs of a live view are independent of the folder currently being browsed.
use super::*;

#[derive(Clone)]
pub(super) struct Members {
    pub set: OpenSet,
    pub sizes: Vec<usize>,
    pub rate: f64,
    // Include individual recordings reached through a collection, mapping each
    // dataset to its first channel even when it contains multiple lanes.
    loaded: std::collections::BTreeMap<String, usize>,
    #[cfg(target_arch = "wasm32")]
    pub local: crate::backend::LocalFiles,
    #[cfg(not(target_arch = "wasm32"))]
    pub storage: Option<sigmund_storage::Root>,
}

pub(crate) struct Opened {
    pub info: Recording,
    pub backend: Backend,
    pub sizes: Vec<usize>,
    pub change: Option<Change>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Change {
    Add,
    Remove(usize),
}

pub(super) fn selection(paths: impl IntoIterator<Item = String>) -> Result<Request, String> {
    let mut unique = Vec::<String>::new();
    for path in paths {
        if let Some(existing) = unique.iter_mut().find(|p| recording(p) == recording(&path)) {
            if path.ends_with(".sigmf-meta") {
                *existing = path;
            }
        } else {
            if unique.len() == 64 {
                return Err("Choose at most 64 recordings".into());
            }
            unique.push(path);
        }
    }
    if unique.len() == 1 {
        return Ok(Request::Open(unique.pop().unwrap()));
    }
    if unique.is_empty()
        || unique
            .iter()
            .any(|p| !p.ends_with(".sigmf-meta") && !p.ends_with(".sigmf-data"))
    {
        return Err("Select individual SigMF recordings together or open one collection".into());
    }
    Ok(Request::OpenSet(OpenSet {
        library: String::new(),
        paths: unique,
        require_utc: false,
    }))
}

impl Browser {
    // Native picker paths remain usable when the sidebar moves to a different folder.
    fn input_path(&self, loc: &Location) -> String {
        #[cfg(not(target_arch = "wasm32"))]
        if loc.library.is_empty()
            && let Some(root) = &self.local
        {
            return root.join(&loc.path).to_string_lossy().into_owned();
        }
        loc.path.clone()
    }

    pub(super) fn inputs(&self, info: &Recording, sizes: Vec<usize>) -> Option<Members> {
        let (library, paths) = match self.last.as_ref()? {
            Request::OpenSet(set) => (set.library.clone(), set.paths.clone()),
            Request::OpenLibrary(loc) => (loc.library.clone(), vec![self.input_path(loc)]),
            Request::Open(path) if !path.is_empty() => {
                #[cfg(not(target_arch = "wasm32"))]
                let path = &std::path::absolute(path)
                    .ok()?
                    .to_string_lossy()
                    .into_owned();
                (String::new(), vec![path.clone()])
            }
            _ => return None,
        };
        let require_utc = info
            .channels
            .iter()
            .all(|c| c.captures.iter().any(|cap| cap.utc.is_some()));
        let mut loaded = std::collections::BTreeMap::new();
        let mut first = 0;
        for (path, &size) in paths.iter().zip(&sizes) {
            if path.ends_with(".sigmf-collection") {
                for (i, channel) in info.channels.iter().enumerate().skip(first).take(size) {
                    let stem = channel.recording_stem();
                    let file = if library.is_empty() {
                        std::path::Path::new(path)
                            .with_file_name(stem)
                            .to_string_lossy()
                            .into_owned()
                    } else {
                        // Library keys use '/' on every host, even for drive-like stems.
                        join(path.rsplit_once('/').map_or("", |(dir, _)| dir), stem)
                    };
                    loaded.entry(file).or_insert(i);
                }
            } else {
                loaded.insert(recording(path).to_owned(), first);
            }
            first += size;
        }
        Some(Members {
            rate: info.rate,
            loaded,
            #[cfg(not(target_arch = "wasm32"))]
            storage: self
                .revision
                .as_ref()
                .and_then(|(m, _)| m.storage.clone())
                .or_else(|| self.saved.root(&library)),
            #[cfg(target_arch = "wasm32")]
            local: self
                .revision
                .as_ref()
                .map_or_else(|| self.local.clone(), |(m, _)| m.local.clone()),
            set: OpenSet {
                library,
                paths,
                require_utc,
            },
            sizes,
        })
    }

    pub(super) fn compatible(&self, current: &Members) -> bool {
        let Some(folder) = &self.folder else {
            return false;
        };
        if current.set.library != folder.loc.library {
            return false;
        }
        #[cfg(target_arch = "wasm32")]
        if current.set.library.is_empty() {
            return self.local.same_selection(&current.local);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if !current.set.library.is_empty() {
            return matches!((&current.storage, self.saved.root(&folder.loc.library)),
                (Some(sigmund_storage::Root::Bucket(old)), Some(sigmund_storage::Root::Bucket(new))) if std::sync::Arc::ptr_eq(old, &new));
        }
        true
    }

    pub(super) fn rows(&self, members: &Members) -> Vec<String> {
        #[cfg(not(target_arch = "wasm32"))]
        if members.set.library.is_empty() {
            return members
                .loaded
                .keys()
                .map(|p| {
                    self.relative_file(std::path::Path::new(p))
                        .unwrap_or_default()
                })
                .collect();
        }
        members.loaded.keys().cloned().collect()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn relative_file(&self, path: &std::path::Path) -> Option<String> {
        Some(
            path.strip_prefix(self.local.as_ref()?)
                .ok()?
                .iter()
                .map(|p| p.to_string_lossy())
                .collect::<Vec<_>>()
                .join("/"),
        )
    }

    pub(super) fn revise(
        &mut self,
        ctx: &Context,
        current: &Members,
        change: Change,
        paths: Vec<String>,
    ) {
        let set = OpenSet {
            paths,
            ..current.set.clone()
        };
        self.revision = Some((current.clone(), change));
        #[cfg(target_arch = "wasm32")]
        if let Some((m, _)) = &mut self.revision
            && m.local.same_selection(&self.local)
        {
            m.local = self.local.clone();
        }
        self.start(ctx, Request::OpenSet(set));
    }
}

impl Library {
    pub(crate) fn groups(&self) -> impl Iterator<Item = (String, usize)> {
        self.current
            .iter()
            .flat_map(|m| m.set.paths.iter().cloned().zip(m.sizes.iter().copied()))
    }

    pub fn remove(&mut self, ctx: &Context, index: usize) {
        let Some(current) = &self.current else { return };
        if self.opening() || self.modal() || current.sizes.len() < 2 || index >= current.sizes.len()
        {
            return;
        }
        let mut paths = current.set.paths.clone();
        paths.remove(index);
        self.files
            .revise(ctx, current, Change::Remove(index), paths);
    }

    pub(super) fn add(&mut self, ctx: &Context, location: Location) -> Option<usize> {
        let current = self.current.as_ref()?;
        if self.files.opening
            || location.library != current.set.library
            || !self.files.compatible(current)
        {
            return None;
        }
        let path = self.files.input_path(&location);
        if let Some(&i) = current.loaded.get(recording(&path)) {
            return Some(i);
        }
        let mut paths = current.set.paths.clone();
        paths.push(path);
        self.files.revise(ctx, current, Change::Add, paths);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn picker_combines_pairs_and_keeps_distinct_directories() {
        let choose = |names: &[&str]| selection(names.iter().map(|s| s.to_string()));
        let pair = ["day/a.sigmf-data", "day/a.sigmf-meta"];
        assert!(matches!(choose(&pair), Ok(Request::Open(path)) if path == pair[1]));
        let Ok(Request::OpenSet(set)) = choose(&[pair[0], "night/a.sigmf-data", pair[1]]) else {
            panic!()
        };
        assert_eq!(set.paths, [pair[1], "night/a.sigmf-data"]);
        assert!(choose(&[pair[0], "array.sigmf-collection"]).is_err());
    }
}
