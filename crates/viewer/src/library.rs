//! The temporary picker and persistent Files sidebar navigate independently.
use crate::{
    backend::Backend,
    viewer::{GOLD, ICE, MUTED, PANEL, PAPER, controls::Icon},
};
use eframe::egui::*;
use sigmund_core::analysis::{Location, Page, Recording, Reply, Request};

#[cfg(not(target_arch = "wasm32"))]
mod saved;
mod widgets;
use widgets::{FolderAction, row, section};

#[derive(Default)]
pub struct Library {
    files: Browser,
    visible: bool,
    picker: Option<Browser>,
}

#[derive(Default)]
struct Browser {
    opening: bool,
    pending: Option<Backend>,
    last: Option<Request>,
    problem: Option<String>,
    folder: Option<Folder>,
    parents: Vec<Folder>,
    home: bool,
    // Explicit folder choices stay in Files across unrelated recording opens.
    working_folder: bool,
    active: Option<Active>,
    #[cfg(not(target_arch = "wasm32"))]
    saved: saved::Saved,
    #[cfg(not(target_arch = "wasm32"))]
    local: Option<std::path::PathBuf>,
    #[cfg(target_arch = "wasm32")]
    local: crate::backend::LocalFiles,
    #[cfg(target_arch = "wasm32")]
    names: Option<Vec<String>>,
    #[cfg(target_arch = "wasm32")]
    missing: Vec<String>,
}

#[derive(Clone)]
enum Active {
    Library(Location),
    // A native file stays identifiable even when the sidebar changes roots.
    #[cfg(not(target_arch = "wasm32"))]
    File(std::path::PathBuf),
}

fn join(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        name.into()
    } else {
        format!("{parent}/{name}")
    }
}

// Empty library identifies a local selection and never goes over the wire.
fn root(library: &str) -> Location {
    Location {
        library: library.into(),
        path: String::new(),
    }
}

fn recording(name: &str) -> &str {
    name.strip_suffix(".sigmf-meta")
        .or_else(|| name.strip_suffix(".sigmf-data"))
        .unwrap_or(name)
}

struct Folder {
    loc: Location,
    page: Page,
    filter: String,
    offset: f32,
    reveal: bool,
}

impl Folder {
    fn target(&self, name: &str) -> Location {
        Location {
            library: self.loc.library.clone(),
            path: join(&self.loc.path, name),
        }
    }

    fn update(&mut self, mut page: Page, append: bool) {
        if append {
            self.page.entries.append(&mut page.entries);
            self.page.next = page.next;
        } else {
            self.page = page;
        }
        // Adjacent pages can contain opposite halves of a pair. Prefer the
        // metadata entry and still allow data-only entries to be selected.
        let entries = &mut self.page.entries;
        entries.sort_by(|a, b| {
            b.directory
                .cmp(&a.directory)
                .then_with(|| recording(&a.name).cmp(recording(&b.name)))
                .then_with(|| b.name.cmp(&a.name))
        });
        entries.dedup_by(|a, b| {
            !a.directory && !b.directory && recording(&a.name) == recording(&b.name)
        });
    }

    fn current(&self, active: Option<&Location>) -> Option<String> {
        let active = active?;
        let (parent, name) = active.path.rsplit_once('/').unwrap_or(("", &active.path));
        (self.loc.library == active.library && parent == self.loc.path)
            .then(|| recording(name).to_owned())
    }
}

impl Library {
    pub fn new(ctx: &Context) -> Self {
        let mut library = Self::default();
        #[cfg(not(target_arch = "wasm32"))]
        let path = std::env::args().nth(1).unwrap_or_default();
        #[cfg(target_arch = "wasm32")]
        let path = String::new();
        library.files.start(ctx, Request::Open(path));
        library
    }

    pub fn files_visible(&self) -> bool {
        self.visible
    }

    pub fn modal(&self) -> bool {
        self.picker.is_some() || self.editing_location()
    }

    pub fn editing_location(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        return self.picker.as_ref().unwrap_or(&self.files).saved.editing();
        #[cfg(target_arch = "wasm32")]
        false
    }

    pub fn opening(&self) -> bool {
        self.picker.as_ref().unwrap_or(&self.files).opening
    }

    pub fn show(&mut self, ctx: &Context) {
        if self.modal() {
            return;
        }
        let mut picker = Browser {
            local: self.files.local.clone(),
            active: self.files.active.clone(),
            #[cfg(not(target_arch = "wasm32"))]
            saved: self.files.saved.clone(),
            ..Default::default()
        };
        picker.locations(ctx);
        self.picker = Some(picker);
    }

    pub fn toggle(&mut self, ctx: &Context) {
        self.visible = !self.visible;
        if self.visible && self.files.pending.is_none() {
            self.files.show_root(ctx);
        }
    }

    fn dismiss(&mut self) {
        self.picker = None;
    }

    fn show_in_files(&mut self) {
        if let Some(picker) = self.picker.take() {
            self.files = picker;
            self.visible = true;
        }
    }

    fn accept(&mut self, ctx: &Context) {
        if let Some(mut picker) = self.picker.take() {
            if self.files.working_folder {
                // An outstanding sidebar open must not replace the new recording.
                if self.files.opening {
                    self.files.cancel();
                }
                #[cfg(target_arch = "wasm32")]
                if !picker.local.same_selection(&self.files.local) {
                    picker.clear_local_active();
                }
                self.files.active = picker.active;
                let active = self.files.active_location();
                if let Some(folder) = &mut self.files.folder {
                    folder.reveal = folder.current(active.as_ref()).is_some();
                }
            } else if picker.active.is_some() {
                if let Some(folder) = &mut picker.folder {
                    folder.reveal = true;
                }
                self.files = picker;
            } else {
                // The demo has no folder. Keep the user's place in Files.
                self.files.cancel();
                self.files.active = None;
            }
        }
        if self.visible
            && !self.files.working_folder
            && self.files.folder.is_none()
            && self.files.active.is_some()
        {
            self.files.show_root(ctx);
        }
    }

    pub fn poll(&mut self, ctx: &Context) -> Option<(Recording, Backend)> {
        // Only the foreground browser consumes file selections and replies.
        #[cfg(target_arch = "wasm32")]
        if self.visible || self.modal() {
            let browser = self.picker.as_mut().unwrap_or(&mut self.files);
            browser.selection(ctx);
            if browser.working_folder && self.modal() {
                self.show_in_files();
            }
        }
        let result = self.picker.as_mut().unwrap_or(&mut self.files).poll(ctx);
        if result.is_some() {
            self.accept(ctx);
        } else if !self.visible
            && self.picker.is_none()
            && self.files.problem.is_some()
            && matches!(self.files.last, Some(Request::Open(_)))
        {
            // A command-line recording can fail before either browser is visible.
            self.picker = Some(std::mem::take(&mut self.files));
        }
        result
    }

    pub fn sidebar(&mut self, ui: &mut Ui) {
        if !self.visible {
            return;
        }
        let max = (ui.available_width() - 440.).clamp(240., 540.);
        let panel = Panel::left("files")
            .default_size(300.)
            .size_range(240. ..=max)
            .resizable(true)
            .frame(Frame::new().fill(PANEL).inner_margin(12))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Files").strong().size(16.));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("×").on_hover_text("Hide files (B)").clicked() {
                            self.visible = false;
                        }
                    });
                });
                ui.separator();
                if self.modal() {
                    ui.disable();
                }
                self.files.contents(ui, false);
            });
        let edge = panel.response.rect.right_center();
        ui.painter()
            .rect_filled(Rect::from_center_size(edge, vec2(3., 36.)), 2., MUTED);
    }

    pub fn dialog(&mut self, ctx: &Context) {
        let editing = self.editing_location();
        let mut visible = true;
        if editing {
            #[cfg(not(target_arch = "wasm32"))]
            self.picker
                .as_mut()
                .unwrap_or(&mut self.files)
                .saved
                .editor(ctx);
        } else if let Some(picker) = &mut self.picker {
            Window::new("Open recording")
                .open(&mut visible)
                .collapsible(false)
                .default_size(vec2(540., 410.))
                .min_width(320.)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.set_min_height(ui.available_height().min(350.));
                    picker.contents(ui, true);
                });
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(name) = self
            .picker
            .as_mut()
            .unwrap_or(&mut self.files)
            .saved
            .changed
            .take()
        {
            self.files.invalidate(&name);
            if let Some(picker) = &mut self.picker {
                picker.invalidate(&name);
                self.files.saved = picker.saved.clone();
            }
        }
        let Some(picker) = &self.picker else { return };
        if editing {
            return;
        }
        if picker.working_folder {
            self.show_in_files();
        } else if !visible
            || (!ctx.egui_wants_keyboard_input() && ctx.input(|i| i.key_pressed(Key::Escape)))
        {
            self.dismiss();
        }
    }
}

impl Browser {
    fn start(&mut self, ctx: &Context, request: Request) {
        self.pending = None;
        self.problem = None;
        self.opening = matches!(request, Request::Open(_) | Request::OpenLibrary(_));
        self.last = Some(request.clone());
        #[cfg(target_arch = "wasm32")]
        self.missing.clear();
        if !self.home
            && let Request::List(loc, None) = &request
            && let Some(i) = self
                .parents
                .iter()
                .position(|f| f.loc.library == loc.library && f.loc.path == loc.path)
        {
            self.folder = Some(self.parents.remove(i));
            self.parents.truncate(i);
            self.last = None;
            return;
        }
        if let Err(e) = self.dispatch(ctx, request) {
            self.failed(e)
        }
    }

    fn dispatch(&mut self, ctx: &Context, request: Request) -> Result<(), String> {
        let loc = match &request {
            Request::List(l, _) | Request::OpenLibrary(l) => Some(l),
            _ => None,
        };
        let local = loc.is_some_and(|l| l.library.is_empty());
        let server = cfg!(target_arch = "wasm32") && !local && !matches!(request, Request::Open(_));
        #[cfg(not(target_arch = "wasm32"))]
        let storage = match loc {
            Some(_) if local => Some(
                sigmund_storage::Root::disk(self.local.as_ref().ok_or("Select a folder")?)
                    .map_err(|e| e.to_string())?,
            ),
            Some(l) => Some(self.saved.root(&l.library).ok_or("Location unavailable")?),
            None => None,
        };
        #[cfg(target_arch = "wasm32")]
        if let Request::List(l, _) = &request
            && local
        {
            self.listed(l.clone(), self.local.list(&l.path), false);
            self.last = None;
            return Ok(());
        }
        let mut backend = Backend::new(
            ctx,
            server,
            #[cfg(not(target_arch = "wasm32"))]
            storage,
        )?;
        if let Some(l) = loc
            && !local
        {
            let source = if server { "Server" } else { "S3" };
            backend.label = format!("{source} · {}", l.library);
        }
        #[cfg(target_arch = "wasm32")]
        let request = match request {
            Request::OpenLibrary(l) if local => {
                let (parent, name) = l.path.rsplit_once('/').unwrap_or(("", &l.path));
                self.local.use_folder(parent);
                Request::Open(name.into())
            }
            req => req,
        };
        backend.request(request)?;
        self.pending = Some(backend);
        Ok(())
    }

    fn failed(&mut self, error: String) {
        self.problem = Some(error);
        self.opening = false;
    }

    fn show_root(&mut self, ctx: &Context) {
        #[cfg(not(target_arch = "wasm32"))]
        if self.saved.editing() {
            return;
        }
        if self.folder.is_none() && self.local_name().is_some() {
            self.start(ctx, Request::List(root(""), None));
        } else if self.folder.is_none() {
            self.locations(ctx);
        }
    }

    fn locations(&mut self, _ctx: &Context) {
        self.home = true;
        self.cancel();
        #[cfg(target_arch = "wasm32")]
        if self.names.is_none() {
            self.start(_ctx, Request::Libraries);
        }
    }

    fn cancel(&mut self) {
        self.pending = None;
        self.opening = false;
        self.problem = None;
        self.last = None;
        #[cfg(not(target_arch = "wasm32"))]
        self.saved.cancel();
        #[cfg(target_arch = "wasm32")]
        self.missing.clear();
    }

    fn active_location(&self) -> Option<Location> {
        match self.active.as_ref()? {
            Active::Library(loc) => Some(loc.clone()),
            #[cfg(not(target_arch = "wasm32"))]
            Active::File(path) => Some(Location {
                library: String::new(),
                path: path
                    .strip_prefix(self.local.as_ref()?)
                    .ok()?
                    .iter()
                    .map(|p| p.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/"),
            }),
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn clear_local_active(&mut self) {
        if matches!(&self.active, Some(Active::Library(l)) if l.library.is_empty()) {
            self.active = None;
        }
    }

    fn local_name(&self) -> Option<String> {
        #[cfg(not(target_arch = "wasm32"))]
        return self.local.as_ref().map(|p| {
            p.file_name()
                .unwrap_or(p.as_os_str())
                .to_string_lossy()
                .into_owned()
        });
        #[cfg(target_arch = "wasm32")]
        (!self.local.name.is_empty()).then(|| self.local.name.clone())
    }

    fn listed(&mut self, loc: Location, page: Page, append: bool) {
        self.home = false;
        if self
            .folder
            .as_ref()
            .is_none_or(|f| f.loc.path != loc.path || f.loc.library != loc.library)
        {
            if let Some(previous) = self.folder.take()
                && loc.library == previous.loc.library
                && loc.path.rsplit_once('/').map_or("", |p| p.0) == previous.loc.path
            {
                self.parents.push(previous);
            } else {
                self.parents.clear();
            }
            self.folder = Some(Folder {
                loc,
                page: Page {
                    entries: vec![],
                    next: None,
                },
                filter: String::new(),
                offset: 0.,
                reveal: true,
            });
        }
        self.folder.as_mut().unwrap().update(page, append);
    }

    #[cfg(target_arch = "wasm32")]
    fn selection(&mut self, ctx: &Context) {
        let path = self
            .folder
            .as_ref()
            .map(|f| f.loc.path.clone())
            .unwrap_or_default();
        let Some((folder, adding)) = self.local.selected(&path) else {
            return;
        };
        if folder {
            self.working_folder = true;
        }
        let retry = self.last.clone();
        self.cancel();
        if !adding {
            self.folder = None;
            self.parents.clear();
            self.clear_local_active();
        }
        let mut loc = root("");
        if adding {
            loc.path = path;
        }
        let page = self.local.list(&loc.path);
        self.listed(loc, page, false);
        if adding && let Some(req) = retry {
            self.start(ctx, req);
        } else if !folder && let Some(f) = &self.folder {
            match f.page.entries.as_slice() {
                [e] => self.start(ctx, Request::OpenLibrary(f.target(&e.name))),
                [] => self.failed("Choose SigMF metadata, data or a collection.".into()),
                _ => {}
            }
        }
    }

    fn opened(&mut self) {
        self.active = match &self.last {
            #[cfg(not(target_arch = "wasm32"))]
            Some(Request::OpenLibrary(l)) if l.library.is_empty() => self
                .local
                .as_ref()
                .map(|root| Active::File(root.join(&l.path))),
            Some(Request::OpenLibrary(l)) => Some(Active::Library(l.clone())),
            #[cfg(not(target_arch = "wasm32"))]
            Some(Request::Open(path)) if !path.is_empty() => {
                let path = std::path::absolute(path).unwrap_or_else(|_| path.into());
                self.local = path.parent().map(std::path::Path::to_owned);
                self.folder = None;
                self.parents.clear();
                Some(Active::File(path))
            }
            _ => None,
        };
        self.cancel();
    }

    fn poll(&mut self, ctx: &Context) -> Option<(Recording, Backend)> {
        let result = self.pending.as_mut()?.poll()?;
        let backend = self.pending.take()?;
        self.opening = false;
        ctx.request_repaint();
        match result {
            Ok(Reply::Opened(info))
                if (1..=64).contains(&info.channels.len())
                    && info.len > 0
                    && info.len <= i64::MAX as u64
                    && info.rate.is_finite()
                    && info.rate > 0.
                    && info.channels.iter().all(|c| {
                        c.len > 0
                            && c.len <= info.len
                            && c.offset.checked_add(c.len).is_some()
                            && !c.captures.is_empty()
                    }) =>
            {
                self.opened();
                return Some((info, backend));
            }
            #[cfg(target_arch = "wasm32")]
            Ok(Reply::Libraries(names)) => self.names = Some(names),
            Ok(Reply::Page(page)) => {
                if let Some(Request::List(loc, token)) = self.last.take() {
                    self.listed(loc, page, token.is_some());
                }
            }
            #[cfg(target_arch = "wasm32")]
            Ok(Reply::Missing(files)) => self.missing = files,
            Ok(_) => self.failed("Unexpected response".into()),
            Err(e) => self.failed(e),
        }
        None
    }

    fn contents(&mut self, ui: &mut Ui, picker: bool) {
        ui.spacing_mut().button_padding = vec2(8., 5.);
        ui.spacing_mut().item_spacing = vec2(5., 5.);
        let mut request = None;
        if let Some(e) = &self.problem {
            ui.colored_label(GOLD, e);
            ui.horizontal(|ui| {
                if self.last.is_some() && ui.button("Retry").clicked() {
                    request = self.last.clone();
                }
                if ui.button("Dismiss").clicked() {
                    self.cancel();
                }
            });
        }
        if self.pending.is_some() && !self.opening {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak("Loading…");
                if ui.button("Cancel").clicked() {
                    self.cancel();
                }
            });
        }
        #[cfg(target_arch = "wasm32")]
        {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(180));
            if !self.missing.is_empty() {
                section(ui, "MISSING FILES");
                ScrollArea::vertical()
                    .id_salt("missing")
                    .max_height(100.)
                    .show(ui, |ui| {
                        for name in &self.missing {
                            ui.monospace(name);
                        }
                    });
                if ui.button("Add files…").clicked() {
                    crate::backend::LocalFiles::add_companions();
                }
                ui.separator();
            }
        }
        let local_name = self.local_name();
        let active = self.active_location();
        if self.home || self.folder.is_none() {
            self.sources(ui, &mut request, picker);
        } else if let Some(folder) = &mut self.folder {
            let local_name = local_name.filter(|_| folder.loc.library.is_empty());
            match folder.show(
                ui,
                local_name.as_deref(),
                active.as_ref(),
                &mut request,
                picker && self.pending.is_none(),
            ) {
                Some(FolderAction::Locations) => self.locations(ui.ctx()),
                Some(FolderAction::ShowInFiles) => {
                    self.cancel();
                    self.working_folder = true;
                    return;
                }
                None => {}
            }
        }
        if let Some(req) = request {
            if !picker
                && let Request::List(loc, None) = &req
                && (self.home
                    || self
                        .folder
                        .as_ref()
                        .is_none_or(|f| f.loc.path != loc.path || f.loc.library != loc.library))
            {
                self.working_folder = true;
            }
            self.start(ui.ctx(), req);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn invalidate(&mut self, name: &str) {
        if matches!(&self.last, Some(Request::List(l, _) | Request::OpenLibrary(l)) if l.library == name)
        {
            self.cancel();
        }
        if self.folder.as_ref().is_some_and(|f| f.loc.library == name) {
            self.working_folder = false;
            self.folder = None;
            self.parents.clear();
        }
        if matches!(&self.active, Some(Active::Library(l)) if l.library == name) {
            self.active = None;
        }
    }

    fn sources(&mut self, ui: &mut Ui, request: &mut Option<Request>, picker: bool) {
        ScrollArea::vertical()
            .id_salt("sources")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                section(ui, "THIS COMPUTER");
                let file_label = if cfg!(target_arch = "wasm32") {
                    "Open files…"
                } else {
                    "Open file…"
                };
                let folder_label = if picker {
                    "Open folder in Files…"
                } else {
                    "Browse folder…"
                };
                let file = picker && row(ui, Icon::Spectrum, file_label, "", false).clicked();
                let folder = row(ui, Icon::Open, folder_label, "", false).clicked();
                #[cfg(target_arch = "wasm32")]
                {
                    ui.weak("Files stay on this computer.");
                    if file || folder {
                        crate::backend::LocalFiles::pick(folder);
                    }
                }
                #[cfg(not(target_arch = "wasm32"))]
                {
                    if file
                        && let Some(p) = rfd::FileDialog::new()
                            .add_filter(
                                "SigMF",
                                &["sigmf-meta", "sigmf-data", "sigmf-collection", "sigmf"],
                            )
                            .pick_file()
                    {
                        *request = Some(Request::Open(p.to_string_lossy().into()));
                    }
                    if folder && let Some(p) = rfd::FileDialog::new().pick_folder() {
                        self.working_folder = true;
                        self.local = Some(p);
                        self.folder = None;
                        self.parents.clear();
                        *request = Some(Request::List(root(""), None));
                    }
                }
                if let Some(name) = self.local_name()
                    && self
                        .folder
                        .as_ref()
                        .is_none_or(|f| !f.loc.library.is_empty() || !f.loc.path.is_empty())
                    && row(ui, Icon::Open, &name, "LOCAL", false).clicked()
                {
                    *request = Some(Request::List(root(""), None));
                }
                if let Some(f) = &self.folder {
                    let name = if f.loc.library.is_empty() {
                        self.local_name().unwrap_or_default()
                    } else {
                        f.loc.library.clone()
                    };
                    section(ui, "CONTINUE BROWSING");
                    if row(ui, Icon::Back, &join(&name, &f.loc.path), "", false).clicked() {
                        self.cancel();
                        self.home = false;
                    }
                }
                #[cfg(not(target_arch = "wasm32"))]
                self.saved.show(ui, request, picker);
                #[cfg(target_arch = "wasm32")]
                {
                    ui.horizontal(|ui| {
                        section(ui, "SERVER LIBRARIES");
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if widgets::tool(ui, Icon::Refresh, "Refresh libraries").clicked() {
                                *request = Some(Request::Libraries);
                            }
                        });
                    });
                    if let Some(names) = &self.names {
                        if names.is_empty() {
                            ui.weak("No server libraries configured.");
                        }
                        for name in names {
                            if row(ui, Icon::Cloud, name, "", false).clicked() {
                                *request = Some(Request::List(root(name), None));
                            }
                        }
                    }
                }
                if !picker {
                    return;
                }
                ui.add_space(8.);
                ui.separator();
                if row(ui, Icon::Array, "Array Demo", "8 CH", false).clicked() {
                    *request = Some(Request::Open(String::new()));
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sigmund_core::analysis::Entry;

    fn page(names: &[&str]) -> Page {
        Page {
            entries: names
                .iter()
                .map(|name| Entry {
                    name: name.to_string(),
                    directory: false,
                })
                .collect(),
            next: None,
        }
    }

    #[test]
    fn pairs_merge_across_pages_and_collections_stay_distinct() {
        let mut b = Browser::default();
        b.listed(
            root("Lab"),
            page(&["array.sigmf-collection", "array.sigmf-data"]),
            false,
        );
        b.listed(
            root("Lab"),
            page(&["array.sigmf-meta", "extra.sigmf-data"]),
            true,
        );
        let f = b.folder.unwrap();
        let names = f
            .page
            .entries
            .iter()
            .map(|e| e.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            [
                "array.sigmf-meta",
                "array.sigmf-collection",
                "extra.sigmf-data"
            ]
        );
        assert_eq!(
            f.current(Some(&f.target("array.sigmf-data"))).as_deref(),
            Some("array")
        );
        assert_eq!(f.current(Some(&f.target("other/array.sigmf-data"))), None);
    }

    #[test]
    fn parent_and_sidebar_restore_the_previous_folder() {
        let mut b = Browser::default();
        let ctx = Context::default();
        b.listed(root("Lab"), page(&[]), false);
        let f = b.folder.as_mut().unwrap();
        f.filter = "2026".into();
        f.offset = 560.;
        f.page.next = Some("cursor".into());
        let child = f.target("2026");
        b.listed(child, page(&[]), false);
        b.start(&ctx, Request::List(root("Lab"), None));
        assert!(b.pending.is_none());
        let mut library = Library {
            files: b,
            ..Default::default()
        };
        library.toggle(&ctx);
        library.show(&ctx);
        assert!(library.files_visible() && library.modal());
        let picker = library.picker.as_mut().unwrap();
        picker.listed(root("Other"), page(&[]), false);
        picker.failed("unavailable".into());
        library.dismiss();
        assert!(library.files_visible() && !library.modal());
        library.toggle(&ctx);
        library.toggle(&ctx);
        let f = library.files.folder.unwrap();
        assert_eq!(f.filter, "2026");
        assert_eq!(f.offset, 560.);
        assert_eq!(f.page.next.as_deref(), Some("cursor"));
    }

    #[test]
    fn hiding_files_after_an_error_does_not_open_the_picker() {
        let ctx = Context::default();
        let mut library = Library::default();
        library.files.listed(root("Lab"), page(&[]), false);
        library.toggle(&ctx);
        library.files.last = Some(Request::List(root("Lab"), None));
        library.files.failed("unavailable".into());
        library.toggle(&ctx);
        library.poll(&ctx);
        assert!(!library.modal());
        assert!(library.files.folder.is_some());
    }

    #[test]
    fn show_in_files_keeps_the_recording_and_preserves_the_chosen_prefix() {
        let ctx = Context::default();
        let mut library = Library::default();
        library.files.active = Some(Active::Library(Location {
            library: "Lab".into(),
            path: "June/run.sigmf-data".into(),
        }));
        library.show(&ctx);
        let picker = library.picker.as_mut().unwrap();
        picker.listed(root("Lab"), page(&[]), false);
        let june = picker.folder.as_ref().unwrap().target("June");
        picker.listed(june, page(&["run.sigmf-meta"]), false);
        let folder = picker.folder.as_mut().unwrap();
        folder.filter = "run".into();
        folder.offset = 150.;
        picker.working_folder = true;
        library.show_in_files();
        assert!(library.files_visible() && !library.modal());
        let f = library.files.folder.as_ref().unwrap();
        assert_eq!(
            f.current(library.files.active_location().as_ref())
                .as_deref(),
            Some("run")
        );

        library.toggle(&ctx);
        library.show(&ctx);
        let picker = library.picker.as_mut().unwrap();
        picker.last = Some(Request::OpenLibrary(Location {
            library: "Lab".into(),
            path: "July/run.sigmf-meta".into(),
        }));
        picker.opened();
        library.accept(&ctx);
        assert!(!library.files_visible() && !library.modal());
        library.toggle(&ctx);
        let f = library.files.folder.as_ref().unwrap();
        assert_eq!(f.loc.path, "June");
        assert_eq!(f.filter, "run");
        assert_eq!(f.offset, 150.);
        assert_eq!(library.files.parents.len(), 1);
        assert_eq!(f.current(library.files.active_location().as_ref()), None);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn local_highlight_depends_on_the_full_path() {
        let ctx = Context::default();
        let mut library = Library::default();
        let dir = std::env::current_dir().unwrap();
        library.files.local = Some(dir.join("archive"));
        library.files.working_folder = true;
        library.files.listed(
            Location {
                library: String::new(),
                path: "June".into(),
            },
            page(&["run.sigmf-meta"]),
            false,
        );
        for (base, expected) in [("archive", Some("run")), ("other", None)] {
            library.show(&ctx);
            let picker = library.picker.as_mut().unwrap();
            picker.last = Some(Request::Open(
                dir.join(base)
                    .join("June/run.sigmf-data")
                    .to_string_lossy()
                    .into_owned(),
            ));
            picker.opened();
            library.accept(&ctx);
            let f = library.files.folder.as_ref().unwrap();
            assert_eq!(
                f.current(library.files.active_location().as_ref())
                    .as_deref(),
                expected
            );
        }
    }

    #[test]
    fn successful_picker_selection_follows_without_changing_visibility() {
        let ctx = Context::default();
        for visible in [false, true] {
            let mut library = Library {
                visible,
                ..Default::default()
            };
            library.files.listed(root("Old"), page(&[]), false);
            library.show(&ctx);
            let picker = library.picker.as_mut().unwrap();
            picker.listed(root("Lab"), page(&["run.sigmf-meta"]), false);
            let f = picker.folder.as_mut().unwrap();
            f.reveal = false;
            picker.last = Some(Request::OpenLibrary(f.target("run.sigmf-meta")));
            picker.opened();
            library.accept(&ctx);
            assert_eq!(library.files_visible(), visible);
            assert!(!library.modal());
            let f = library.files.folder.as_ref().unwrap();
            assert!(f.reveal);
            assert_eq!(
                f.current(library.files.active_location().as_ref())
                    .as_deref(),
                Some("run")
            );
        }
    }
}
