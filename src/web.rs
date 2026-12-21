use super::*;
use sigmund_core::storage::Input;
use std::{cell::RefCell, path::Path};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{HtmlInputElement, MessageEvent, Worker, WorkerOptions, WorkerType};

thread_local! {
    static SESSION: RefCell<Option<Arc<Session>>> = const { RefCell::new(None) };
    static FILES: RefCell<Vec<web_sys::File>> = const { RefCell::new(Vec::new()) };
}

#[wasm_bindgen]
pub fn analyze(bytes: &[u8], files: js_sys::Array) -> Vec<u8> {
    let response = postcard::from_bytes(bytes)
        .map_err(|e| e.to_string())
        .and_then(|request| {
            if matches!(request, Request::Open(_)) {
                FILES
                    .with(|f| *f.borrow_mut() = files.iter().map(|v| v.unchecked_into()).collect());
            }
            SESSION.with(|s| local(&mut s.borrow_mut(), request).map_err(|e| format!("{e:#}")))
        });
    postcard::to_allocvec(&response).unwrap()
}

pub(super) fn open(path: &str) -> anyhow::Result<Arc<Session>> {
    Session::resolve(Path::new(path), None, |path| {
        FILES.with(|files| {
            files
                .borrow()
                .iter()
                .find(|file| Path::new(&file.name()) == path)
                .cloned()
                .map(Input::browser)
                .ok_or_else(|| anyhow::anyhow!("Include {} in your file selection", path.display()))
        })
    })
}

fn input() -> HtmlInputElement {
    web_sys::window()
        .unwrap()
        .document()
        .unwrap()
        .get_element_by_id("files")
        .unwrap()
        .unchecked_into()
}

pub fn pick_file() {
    input().click();
}

pub fn selected_files() -> Option<String> {
    let files = input().files()?;
    if files.length() == 0 {
        return None;
    }
    let mut selected = Vec::new();
    for i in 0..files.length() {
        selected.push(files.get(i)?);
    }
    selected.sort_by_key(|file| {
        match Path::new(&file.name()).extension().and_then(|s| s.to_str()) {
            Some("sigmf-collection") => 0,
            Some("sigmf-meta") => 1,
            _ => 2,
        }
    });
    let name = selected[0].name();
    FILES.with(|f| *f.borrow_mut() = selected);
    input().set_value("");
    Some(name)
}

pub struct Transport {
    worker: Worker,
    _onmessage: Closure<dyn FnMut(MessageEvent)>,
    _onerror: Closure<dyn FnMut()>,
}

impl Transport {
    pub(super) fn new(
        ctx: Context,
        url: String,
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
            .post_message(&url.into())
            .map_err(|_| "Cannot initialize worker")?;
        Ok(Self {
            worker,
            _onmessage: onmessage,
            _onerror: onerror,
        })
    }

    pub(super) fn send(&self, request: Request) -> Result<(), String> {
        if let Request::Open(name) = &request
            && !name.is_empty()
        {
            let files = FILES.with(|files| files.borrow_mut().drain(..).collect::<js_sys::Array>());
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
