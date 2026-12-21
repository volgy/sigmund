//! Selecting a recording determines the engine. There is no processing-mode switch.
use crate::backend::Backend;
use crate::viewer::controls::{Icon, action};
use eframe::egui::*;
use sigmund_core::analysis::{Recording, Reply, Request};

enum Target {
    File(String),
    Server(String, String),
    Catalog(String),
}

pub struct Library {
    pub visible: bool,
    pub opening: bool,
    url: String,
    catalog: Option<(String, Vec<String>)>,
    pending: Option<Backend>,
    problem: Option<String>,
    retry: Option<Target>,
}

impl Library {
    pub fn new(ctx: &Context) -> Self {
        #[cfg(target_arch = "wasm32")]
        let url = web_sys::window()
            .unwrap()
            .location()
            .origin()
            .unwrap_or_default();
        #[cfg(not(target_arch = "wasm32"))]
        let url = std::env::var("SIGMUND_SERVER").unwrap_or_default();
        let mut library = Self {
            visible: false,
            url,
            catalog: None,
            pending: None,
            opening: false,
            problem: None,
            retry: None,
        };
        #[cfg(target_arch = "wasm32")]
        let path = String::new();
        #[cfg(not(target_arch = "wasm32"))]
        let path = std::env::args().nth(1).unwrap_or_default();
        library.start(ctx, Target::File(path));
        library
    }

    fn start(&mut self, ctx: &Context, target: Target) {
        let (url, request) = match &target {
            Target::File(path) => ("", Request::Open(path.clone())),
            Target::Server(url, name) => (url.as_str(), Request::Open(name.clone())),
            Target::Catalog(url) => (url.as_str(), Request::Catalog),
        };
        self.problem = None;
        self.opening = !matches!(target, Target::Catalog(_));
        match Backend::new(ctx, url).and_then(|mut b| {
            b.request(request)?;
            Ok(b)
        }) {
            Ok(backend) => self.pending = Some(backend),
            Err(e) => self.failed(e),
        }
        self.retry = Some(target);
    }

    fn failed(&mut self, error: String) {
        self.problem = Some(error);
        self.visible = true;
        self.opening = false;
    }

    pub fn show(&mut self, ctx: &Context) {
        self.visible = true;
        if !self.url.is_empty() {
            self.start(ctx, Target::Catalog(self.url.clone()));
        }
    }

    pub fn poll(&mut self, ctx: &Context) -> Option<(Recording, Backend)> {
        #[cfg(target_arch = "wasm32")]
        if let Some(name) = crate::backend::selected_files() {
            self.start(ctx, Target::File(name));
        }
        let result = self.pending.as_mut()?.poll()?;
        let backend = self.pending.take()?;
        self.opening = false;
        ctx.request_repaint();
        match result {
            Ok(Reply::Opened(info))
                if (1..=64).contains(&info.channels.len())
                    && info.len > 0
                    && info.rate.is_finite()
                    && info.rate > 0.
                    && info.len <= i64::MAX as u64
                    && info.channels.iter().all(|c| {
                        c.len > 0
                            && c.len <= info.len
                            && c.offset.checked_add(c.len).is_some()
                            && !c.captures.is_empty()
                    }) =>
            {
                self.visible = false;
                return Some((info, backend));
            }
            Ok(Reply::Catalog(names)) => self.catalog = Some((backend.url, names)),
            Ok(_) => self.failed("Unexpected server response".into()),
            Err(e) => self.failed(e),
        }
        None
    }

    pub fn dialog(&mut self, ctx: &Context) {
        if !self.visible {
            return;
        }
        let mut visible = true;
        let mut target = None;
        Window::new("Open recording").open(&mut visible).collapsible(false)
            .default_width(460.).anchor(Align2::CENTER_CENTER, Vec2::ZERO).show(ctx, |ui| {
            ui.add_space(8.);
            ui.horizontal(|ui| {
                if action(ui, Icon::Open, "Open local files…", false).clicked() {
                    #[cfg(not(target_arch = "wasm32"))]
                    if let Some(p) = rfd::FileDialog::new()
                        .add_filter("SigMF", &["sigmf-meta","sigmf-data","sigmf-collection"]).pick_file() {
                        target = Some(Target::File(p.to_string_lossy().into()));
                    }
                    #[cfg(target_arch = "wasm32")]
                    crate::backend::pick_file();
                }
                if ui.button("Array demo").clicked() { target = Some(Target::File(String::new())); }
            });
            #[cfg(target_arch = "wasm32")]
            ui.weak("Select the metadata and data files together. Include all members for a collection.");
            ui.add_space(10.);
            ui.separator();
            ui.add_space(6.);
            ui.horizontal(|ui| {
                ui.strong("Server recordings");
                if !self.url.is_empty() && ui.button("Refresh").clicked() {
                    target = Some(Target::Catalog(self.url.clone()));
                }
            });
            if let Some((url, names)) = &self.catalog {
                if names.is_empty() { ui.weak("No SigMF recordings found."); }
                ScrollArea::vertical().max_height(300.).show(ui, |ui| {
                    for name in names {
                        if ui.selectable_label(false, name).clicked() {
                            target = Some(Target::Server(url.clone(), name.clone()));
                        }
                    }
                });
            }
            #[cfg(not(target_arch = "wasm32"))]
            ui.horizontal(|ui| {
                ui.add(TextEdit::singleline(&mut self.url).desired_width(320.).hint_text("http://localhost:8080"));
                if ui.add_enabled(!self.url.trim().is_empty(), Button::new("Connect")).clicked() {
                    self.catalog = None;
                    target = Some(Target::Catalog(self.url.clone()));
                }
            });
            if self.pending.is_some() { ui.spinner(); }
            if let Some(e) = &self.problem {
                ui.colored_label(crate::viewer::GOLD, e);
                if cfg!(target_arch = "wasm32") && matches!(self.retry, Some(Target::File(_))) {
                    ui.weak("Select all the required files together and try again.");
                } else if ui.button("Retry").clicked() { target = self.retry.take(); }
            }
        });
        if !visible || ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.visible = false;
            self.pending = None;
            self.opening = false;
            self.problem = None;
        } else if let Some(target) = target {
            self.start(ctx, target);
        }
        #[cfg(target_arch = "wasm32")]
        ctx.request_repaint_after(std::time::Duration::from_millis(150));
    }
}
