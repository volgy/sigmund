use super::*;
use sigmund_core::storage::Input;
use std::{cell::RefCell, path::Path};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{HtmlInputElement, MessageEvent, Worker, WorkerOptions, WorkerType};

thread_local! {
    static SESSION: RefCell<Option<Arc<Session>>> = const { RefCell::new(None) };
    static FILES: RefCell<std::collections::BTreeMap<String, web_sys::File>> = const { RefCell::new(std::collections::BTreeMap::new()) };
}

#[wasm_bindgen]
pub fn analyze(bytes: &[u8], files: js_sys::Array) -> Vec<u8> {
    let response = postcard::from_bytes(bytes)
        .map_err(|e| e.to_string())
        .and_then(|request| {
            if matches!(request, Request::Open(_) | Request::OpenSet(_)) {
                FILES.with(|f| {
                    *f.borrow_mut() = files
                        .iter()
                        .map(|v| {
                            let pair: js_sys::Array = v.unchecked_into();
                            (
                                pair.get(0).as_string().unwrap_or_default(),
                                pair.get(1).unchecked_into(),
                            )
                        })
                        .collect()
                });
            }
            SESSION.with(|s| local(&mut s.borrow_mut(), request).map_err(|e| format!("{e:#}")))
        });
    postcard::to_allocvec(&response).unwrap()
}

fn lookup(path: &Path) -> Option<Input> {
    FILES.with(|files| {
        files
            .borrow()
            .get(path.to_str()?)
            .cloned()
            .map(Input::browser)
    })
}

pub(super) fn open(path: &str) -> anyhow::Result<Arc<Session>> {
    Session::resolve(Path::new(path), |p| {
        lookup(p).ok_or_else(|| anyhow::anyhow!("Include {}", p.display()))
    })
}

pub(super) fn open_set(set: &OpenSet) -> anyhow::Result<Arc<Session>> {
    Session::resolve_set(&set.paths, set.require_utc, |p| {
        lookup(p).ok_or_else(|| anyhow::anyhow!("Include {}", p.display()))
    })
}

pub(super) fn missing(path: &str) -> Vec<String> {
    let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
    let parent = Path::new(parent);
    sigmund_core::recording::missing_files(Path::new(name), |p| lookup(&parent.join(p)))
        .into_iter()
        .map(|p| parent.join(p).display().to_string())
        .collect()
}

fn input(id: &str) -> HtmlInputElement {
    web_sys::window()
        .unwrap()
        .document()
        .unwrap()
        .get_element_by_id(id)
        .unwrap()
        .unchecked_into()
}

// Only user-selected File handles live here. Preserve directory names across
// the worker boundary so recordings can have identical basenames.
#[derive(Clone, Default)]
pub struct LocalFiles {
    pub name: String,
    // Supplying missing companions may copy the file map without changing the selection.
    selection: std::rc::Rc<()>,
    dirs: std::rc::Rc<std::collections::BTreeMap<String, Vec<web_sys::File>>>,
}

impl LocalFiles {
    pub fn same_selection(&self, other: &Self) -> bool {
        std::rc::Rc::ptr_eq(&self.selection, &other.selection)
    }

    pub fn pick(folder: bool) {
        input(if folder { "folder" } else { "files" }).click();
    }

    pub fn add_companions() {
        input("companions").click();
    }

    pub fn selected(&mut self, current: &str) -> Option<(bool, bool)> {
        // The input that delivered the selection identifies the operation, even
        // if a previous file chooser was cancelled.
        for id in ["files", "folder", "companions"] {
            let picker = input(id);
            let files = picker.files()?;
            if files.length() == 0 {
                continue;
            }
            let folder = id == "folder";
            let adding = id == "companions";
            if !adding {
                self.selection = Default::default();
                self.dirs = Default::default();
                self.name = "Selected files".into();
            }
            for i in 0..files.length() {
                let f = files.get(i)?;
                let path = if folder {
                    let rel = js_sys::Reflect::get(&f, &"webkitRelativePath".into())
                        .ok()?
                        .as_string()?;
                    let (base, rest) = rel.split_once('/')?;
                    self.name = base.to_owned();
                    rest.rsplit_once('/').map_or("", |p| p.0).to_owned()
                } else if adding {
                    current.to_owned()
                } else {
                    String::new()
                };
                let group = std::rc::Rc::make_mut(&mut self.dirs)
                    .entry(path)
                    .or_default();
                if adding {
                    group.retain(|old| old.name() != f.name());
                }
                group.push(f);
            }
            picker.set_value("");
            return Some((folder, adding));
        }
        None
    }

    pub fn list(&self, path: &str) -> Page {
        let prefix = if path.is_empty() {
            String::new()
        } else {
            format!("{path}/")
        };
        let dirs = self
            .dirs
            .keys()
            .filter_map(|key| {
                let rest = key.strip_prefix(&prefix)?;
                (!rest.is_empty()).then(|| rest.split('/').next().unwrap())
            })
            .collect::<std::collections::BTreeSet<_>>();
        let mut entries = dirs
            .into_iter()
            .map(|name| Entry {
                name: name.into(),
                directory: true,
            })
            .collect::<Vec<_>>();
        if let Some(files) = self.dirs.get(path) {
            entries.extend(
                files
                    .iter()
                    .map(|f| f.name())
                    .filter(|s| {
                        sigmund_core::recording::is_sigmf(Path::new(s)) || s.ends_with(".sigmf")
                    })
                    .map(|name| Entry {
                        name,
                        directory: false,
                    }),
            );
        }
        Page {
            entries,
            next: None,
        }
    }

    pub fn use_paths(&self, paths: &[String]) {
        FILES.with(|f| {
            let mut selected = f.borrow_mut();
            selected.clear();
            let folders = paths
                .iter()
                .map(|path| path.rsplit_once('/').map_or("", |(dir, _)| dir))
                .collect::<std::collections::BTreeSet<_>>();
            for dir in folders {
                if let Some(files) = self.dirs.get(dir) {
                    for file in files {
                        let key = Path::new(dir).join(file.name()).display().to_string();
                        selected.insert(key, file.clone());
                    }
                }
            }
        });
    }
}

pub struct Transport {
    worker: Worker,
    _onmessage: Closure<dyn FnMut(MessageEvent)>,
    _onerror: Closure<dyn FnMut()>,
}

impl Transport {
    pub(super) fn new(
        ctx: Context,
        server: bool,
        replies: Sender<Response>,
    ) -> Result<Self, String> {
        let options = WorkerOptions::new();
        options.set_type(WorkerType::Module);
        let worker =
            Worker::new_with_options("worker.js", &options).map_err(|_| "Cannot start worker")?;
        let errors = replies.clone();
        let wake = ctx.clone();
        let onmessage = Closure::new(move |event: MessageEvent| {
            let data = event.data();
            let result = if let Some(message) = data.as_string() {
                Err(message)
            } else {
                postcard::from_bytes(&js_sys::Uint8Array::new(&data).to_vec())
                    .unwrap_or_else(|_| Err("Invalid server reply".into()))
            };
            let _ = replies.send(result);
            ctx.request_repaint();
        });
        let onerror = Closure::new(move || {
            let _ = errors.send(Err("Analysis worker failed to start".into()));
            wake.request_repaint();
        });
        worker.set_onmessage(Some(onmessage.as_ref().unchecked_ref()));
        worker.set_onerror(Some(onerror.as_ref().unchecked_ref()));
        worker
            .post_message(&server.into())
            .map_err(|_| "Cannot initialize worker")?;
        Ok(Self {
            worker,
            _onmessage: onmessage,
            _onerror: onerror,
        })
    }

    pub(super) fn cancel(&self) {
        let _ = self.worker.post_message(&JsValue::NULL);
    }

    pub(super) fn send(&self, request: Request) -> Result<(), String> {
        if matches!(&request, Request::Open(name) if !name.is_empty())
            || matches!(&request, Request::OpenSet(set) if set.library.is_empty())
        {
            let files = FILES.with(|files| {
                std::mem::take(&mut *files.borrow_mut())
                    .into_iter()
                    .map(|(name, file)| js_sys::Array::of2(&name.into(), file.as_ref()))
                    .collect::<js_sys::Array>()
            });
            self.worker
                .post_message(&files)
                .map_err(|_| "Cannot send files")?;
        }
        let bytes = postcard::to_allocvec(&request).map_err(|e| e.to_string())?;
        self.worker
            .post_message(&js_sys::Uint8Array::from(bytes.as_slice()))
            .map_err(|_| "Cannot send request".into())
    }
}

impl Drop for Transport {
    fn drop(&mut self) {
        self.worker.terminate();
    }
}
