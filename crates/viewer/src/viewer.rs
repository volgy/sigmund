pub(crate) mod controls;
use controls::{Icon, action};
mod annotations;
mod delay;
mod inspector;
mod metadata;
mod navigation;
mod plots;
mod psd;
mod selection;
#[cfg(not(target_arch = "wasm32"))]
mod updates;

use crate::{
    backend::Backend,
    library::{Change, Library, demo_choices},
    render::Spectrogram,
};
use eframe::egui::*;
use sigmund_core::{analysis::*, dsp::*};

pub const GOLD: Color32 = Color32::from_rgb(255, 183, 77);
pub(crate) const ICE: Color32 = Color32::from_rgb(107, 222, 232);
pub(crate) const MUTED: Color32 = Color32::from_rgb(144, 162, 178);
const LINE: Color32 = Color32::from_rgb(40, 53, 66);
const DARK: Color32 = Color32::from_rgb(11, 16, 23);
pub(crate) const PANEL: Color32 = Color32::from_rgb(20, 28, 37);
pub(crate) const PAPER: Color32 = Color32::from_rgb(227, 236, 242);

pub struct Viewer {
    about: Option<About>,
    #[cfg(not(target_arch = "wasm32"))]
    updates: updates::Updates,
    library: Library,
    gpu: Spectrogram,
    scope: Option<Scope>,
}

#[derive(Clone, Copy, PartialEq)]
struct View {
    start: f64,
    span: f64,
    low: f64,
    band: f64,
}
impl View {
    fn fit(len: u64) -> Self {
        Self {
            start: 0.,
            span: len as f64,
            low: -0.5,
            band: 1.,
        }
    }
    fn clamp(&mut self, len: u64, n: usize) {
        self.span = self.span.clamp(16f64.min(len as f64), len as f64);
        self.start = self.start.clamp(0., len as f64 - self.span);
        self.band = self.band.clamp(HEIGHT as f64 / n as f64, 1.);
        // Keep the displayed bounds aligned with the FFT bins requested for each tile.
        self.low = (self.low * n as f64).round() / n as f64;
        self.low = self.low.clamp(-0.5, 0.5 - self.band);
    }
    fn zoom(&mut self, anchor: f64, factor: f64, len: u64) {
        let span = (self.span * factor).clamp(16f64.min(len as f64), len as f64);
        self.start += anchor * (self.span - span);
        self.span = span;
        self.start = self.start.clamp(0., len as f64 - span);
    }
}

#[derive(Clone, Copy, Default)]
struct Mark {
    time: f64,
    freq: f64,
}

fn full_time([a, b]: [Mark; 2], len: u64) -> bool {
    (a.time - b.time).abs() == len as f64
}

fn full_band([a, b]: [Mark; 2]) -> bool {
    (a.freq - b.freq).abs() == 1.
}

// Both the selection readout and the PSD use whole sample boundaries.
fn sample_interval([a, b]: [Mark; 2]) -> (u64, u64) {
    (
        a.time.min(b.time).floor() as u64,
        a.time.max(b.time).ceil() as u64,
    )
}

struct Trace {
    probe: Probe,
    spectrum: Vec<f32>,
    traces: [Vec<f32>; 5],
}

#[derive(Default)]
enum Drag {
    #[default]
    New,
    Refine(usize),
    Tune(f64),
    Pan(View),
}

struct Scope {
    annotations: annotations::Overlays,
    metadata: Option<metadata::Dialog>,
    delay: Option<delay::Dialog>,
    direction: delay::DirectionSettings,
    groups: Vec<(String, usize)>,
    remove: Option<usize>,
    info: Recording,
    shared_center: Option<f64>,
    absolute: bool,
    backend: Backend,
    view: View,
    last_view: View,
    resume_at: f64,
    previous: Vec<View>,
    cursor: Mark,
    selection: Option<[Mark; 2]>,
    selection_editor: Option<selection::Editor>,
    copied_until: f64,
    active: usize,
    visible: Vec<usize>,
    cfg: Settings,
    floor: f32,
    ceiling: f32,
    mode: usize,
    tuned: bool,
    drag: Drag,
    wheel: f32,
    frequency_scroll: bool,
    nav_surface: navigation::Surface,
    trace: Option<Trace>,
    psd: Option<psd::Estimate>,
    approved: Option<PsdRequest>,
    issue: Option<String>,
    panel: bool,
    drawer: bool,
}

impl Viewer {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let ctx = &cc.egui_ctx;
        controls::theme(ctx);
        Self {
            library: Library::new(ctx),
            about: None,
            #[cfg(not(target_arch = "wasm32"))]
            updates: updates::Updates::new(),
            gpu: Spectrogram::new(cc.wgpu_render_state.as_ref().unwrap()),
            scope: None,
        }
    }
}

struct About {
    github: TextureHandle,
    pending: Option<Backend>,
    server: Option<String>,
}

impl About {
    const REPOSITORY: &str = "https://github.com/volgy/sigmund";

    fn new(ctx: &Context, scope: Option<&Scope>) -> Self {
        // GitHub's white Invertocat from https://brand.github.com/foundations/logo
        let mark = image::load_from_memory(include_bytes!("../../../design/github-mark-white.png"))
            .expect("embedded GitHub logo")
            .thumbnail(98, 96)
            .into_rgba8();
        let pixels = ColorImage::from_rgba_unmultiplied(
            [mark.width() as usize, mark.height() as usize],
            &mark,
        );
        let mut about = Self {
            github: ctx.load_texture("github-mark", pixels, TextureOptions::LINEAR),
            pending: None,
            server: None,
        };
        if scope.is_some_and(|s| s.backend.server) {
            match Backend::new(
                ctx,
                true,
                #[cfg(not(target_arch = "wasm32"))]
                None,
            )
            .and_then(|mut b| {
                b.request(Request::BuildInfo)?;
                Ok(b)
            }) {
                Ok(b) => about.pending = Some(b),
                Err(_) => about.server = Some("Unavailable".into()),
            }
        }
        about
    }

    fn github_link(&self, ui: &mut Ui) -> eframe::egui::Response {
        let logo = Image::new(&self.github).fit_to_original_size(0.5);
        let link = ui
            .add(Button::new(logo).frame_when_inactive(false))
            .on_hover_text(Self::REPOSITORY);
        link.widget_info(|| {
            WidgetInfo::labeled(WidgetType::Link, ui.is_enabled(), "Sigmund on GitHub")
        });
        if link.clicked() {
            ui.ctx().open_url(OpenUrl::new_tab(Self::REPOSITORY));
        }
        link
    }

    fn license(ui: &mut Ui) {
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.label("© 2026 Peter Volgyesi");
            let source = match sigmund_core::COMMIT {
                "unknown" => Self::REPOSITORY.to_owned(),
                sha => format!("{}/tree/{sha}", Self::REPOSITORY),
            };
            ui.hyperlink_to("Source code", source);
        });
        ui.label("You may redistribute Sigmund under the license below. No warranty.");
        ui.collapsing("GNU General Public License v3 only", |ui| {
            ScrollArea::vertical().max_height(200.).show(ui, |ui| {
                ui.add(Label::new(include_str!("../../../LICENSE")).wrap());
            });
        });
    }
}

impl Viewer {
    fn show_about(&mut self, ctx: &Context) {
        let Some(about) = &mut self.about else { return };
        if let Some(reply) = about.pending.as_mut().and_then(Backend::poll) {
            about.pending = None;
            about.server = Some(match reply {
                Ok(Reply::BuildInfo(info)) => info,
                _ => "Unavailable".into(),
            });
        }
        let mut open = true;
        Window::new("About Sigmund")
            .open(&mut open)
            .default_width(460.)
            .collapsible(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                let mut text = format!("Sigmund {}", sigmund_core::BUILD);
                if let Some(info) = &about.server {
                    text.push_str(&format!("\n\nServer {info}"));
                }
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    ui.spacing_mut().button_padding = Vec2::splat(6.);
                    ui.spacing_mut().item_spacing.x = 12.;
                    about.github_link(ui);
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width());
                        ui.monospace(&text);
                    });
                });
                if about.pending.is_some() {
                    ui.spinner();
                } else if ui.button("Copy build information").clicked() {
                    ctx.copy_text(text);
                }
                #[cfg(not(target_arch = "wasm32"))]
                self.updates.show(ui);
                About::license(ui);
            });
        if !open || ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.about = None;
        }
    }

    fn brand(&self, ui: &mut Ui) -> bool {
        let (r, logo) = ui.allocate_exact_size(vec2(33., 32.), Sense::click());
        let p = ui.painter();
        let at = |x, y| r.min + vec2(x, y);
        let wave = (0..=24)
            .map(|i| at(2. + i as f32 * 0.83, 12. - 4. * (i as f32 * 0.28).sin()))
            .collect();
        p.add(Shape::line(wave, Stroke::new(2.5, GOLD)));
        p.add(Shape::line(
            vec![at(1., 20.), at(20., 20.), at(25., 17.), at(30., 5.)],
            Stroke::new(3.5, GOLD),
        ));
        for x in [5., 21.] {
            p.line_segment([at(x, 20.), at(x, 26.)], Stroke::new(3., GOLD));
        }
        p.circle_filled(at(22., 6.), 2.6, GOLD);
        let name = ui.add(
            Label::new(RichText::new("sigmund").size(22.).strong().color(PAPER))
                .sense(Sense::click()),
        );
        let brand = logo | name;
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(release) = self.updates.available() {
            ui.painter()
                .circle_filled(brand.rect.right_top() + vec2(5., 5.), 3.5, GOLD);
            return brand
                .on_hover_text(format!("Sigmund {} is available", release.version))
                .clicked();
        }
        brand.on_hover_text("About Sigmund").clicked()
    }
}

impl eframe::App for Viewer {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        #[cfg(not(target_arch = "wasm32"))]
        self.updates.poll(&ctx);
        if let Some(opened) = self.library.poll(&ctx) {
            self.gpu.clear();
            let mut next = Scope::new(opened.info, opened.backend);
            if !next.info.is_demo() {
                next.groups = self.library.groups().collect();
            }
            if let Some(old) = &self.scope {
                next.panel = old.panel;
                next.drawer = old.drawer;
                next.annotations.enabled = old.annotations.enabled;
                if let Some(change) = opened.change {
                    next.restore(old, change);
                }
            }
            self.scope = Some(next);
        }
        let typing = ctx.egui_wants_keyboard_input();
        let modal = self.scope.as_ref().is_some_and(|s| {
            s.metadata.is_some() || s.selection_editor.is_some() || s.delay.is_some()
        });
        if !modal && self.about.is_none() && !typing && !self.library.editing_location() {
            if ctx.input(|i| i.key_pressed(Key::O)) {
                self.library.show(&ctx);
            }
            if ctx.input(|i| i.key_pressed(Key::B)) {
                self.library.toggle(&ctx);
            }
        }
        Panel::top("header")
            .frame(
                Frame::new()
                    .fill(PANEL)
                    .inner_margin(Margin::symmetric(14, 10)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if self.brand(ui) {
                        self.about = Some(About::new(&ctx, self.scope.as_ref()));
                    }
                    ui.add_space(10.);
                    if action(ui, Icon::Open, "Open…", false)
                        .on_hover_text("Open a recording (O)")
                        .clicked()
                    {
                        self.library.show(&ctx);
                    }
                    ui.separator();
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if let Some(s) = &mut self.scope {
                            if action(ui, Icon::Analysis, "Analysis", s.panel).clicked() {
                                s.panel = !s.panel;
                            }
                            if action(ui, Icon::Trace, "Trace", s.drawer).clicked() {
                                s.drawer = !s.drawer;
                            }
                        }
                        if action(ui, Icon::Files, "Files", self.library.files_visible())
                            .on_hover_text("Toggle the Files sidebar (B)")
                            .clicked()
                        {
                            self.library.toggle(&ctx);
                        }
                        if let Some(s) = &mut self.scope {
                            if self.library.opening() {
                                ui.spinner();
                            }
                            if !self.library.modal()
                                && self.about.is_none()
                                && (action(ui, Icon::Info, "Metadata", s.metadata.is_some())
                                    .on_hover_text("Inspect the active recording (M)")
                                    .clicked()
                                    || (!typing && !modal && ctx.input(|i| i.key_pressed(Key::M))))
                            {
                                s.metadata = Some(metadata::Dialog::new(s.active));
                            }
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                ui.add(
                                    Label::new(RichText::new(&s.info.name).size(15.).strong())
                                        .truncate(),
                                );
                            });
                        }
                    });
                });
            });
        if let Some(index) = self.library.sidebar(ui, modal)
            && let Some(s) = &mut self.scope
        {
            s.select(index);
        }
        if let Some(s) = &mut self.scope {
            if !self.library.modal()
                && s.delay.is_none()
                && s.metadata.is_none()
                && s.selection_editor.is_none()
                && self.about.is_none()
                && !typing
                && !ctx.egui_wants_keyboard_input()
            {
                s.keys(&ctx);
            }
            s.update(&mut self.gpu);
            s.draw(ui, &mut self.gpu);
            s.edit_selection(&ctx);
            if let Some(mut dialog) = s.delay.take() {
                if dialog.show(&ctx, s) {
                    if dialog.pending() {
                        s.backend.cancel();
                    }
                } else {
                    s.delay = Some(dialog);
                }
            }
            if let Some(dialog) = &mut s.metadata
                && dialog.show(&ctx, &s.info, &s.groups)
            {
                if dialog.pending() {
                    s.backend.cancel();
                }
                s.metadata = None;
            }
            if let Some(index) = s.remove.take() {
                self.library.remove(&ctx, index);
            }
        } else {
            CentralPanel::default()
                .frame(Frame::new().fill(DARK))
                .show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space((ui.available_height() * 0.5 - 120.).max(0.));
                        if self.library.opening() {
                            ui.spinner();
                        } else {
                            if self.library.modal() || self.about.is_some() {
                                ui.disable();
                            }
                            if action(ui, Icon::Open, "Open recording…", false).clicked() {
                                self.library.show(&ctx);
                            }
                            ui.add_space(6.);
                            let width = ui.available_width().min(350.);
                            ui.allocate_ui_with_layout(
                                vec2(width, 0.),
                                Layout::top_down(Align::Min),
                                |ui| {
                                    controls::inset().inner_margin(12).show(ui, |ui| {
                                        if let Some(demo) = demo_choices(ui) {
                                            self.library.open_demo(&ctx, demo);
                                        }
                                    });
                                },
                            );
                        }
                    });
                });
        }
        self.library.dialog(&ctx);
        self.show_about(&ctx);
    }
}

// One reference must be valid for every track, even when panning or changing visibility.
fn shared_center(info: &Recording) -> Option<f64> {
    let center = info.channels.first()?.captures.first()?.freq?;
    info.channels
        .iter()
        .all(|ch| !ch.captures.is_empty() && ch.captures.iter().all(|cap| cap.freq == Some(center)))
        .then_some(center)
        .filter(|f| f.is_finite())
}

impl Scope {
    fn frequency_center(&self) -> Option<f64> {
        self.shared_center.filter(|_| self.absolute)
    }

    fn frequency_button(&mut self, ui: &mut Ui) {
        let (label, hint) = if self.absolute {
            (
                "Abs Hz",
                "Absolute frequencies. Click to show offsets from the center.",
            )
        } else {
            (
                "Rel Hz",
                "Offsets from the center. Click to show absolute frequencies.",
            )
        };
        let button = Button::new(label).min_size(vec2(64., 0.));
        if ui
            .add_enabled(self.shared_center.is_some(), button)
            .on_hover_text(hint)
            .on_disabled_hover_text(
                "Relative frequencies only. All channels and captures must share a known center to use absolute frequencies.",
            )
            .clicked()
        {
            self.absolute = !self.absolute;
        }
    }

    fn channel_label(&self, index: usize) -> String {
        if self.info.is_demo() {
            format!("CH{index}")
        } else {
            format!("CH {:02}", index + 1)
        }
    }

    fn new(info: Recording, backend: Backend) -> Self {
        let view = View::fit(info.len);
        let count = info.channels.len();
        let visible = (0..if info.is_demo() { count } else { count.min(4) }).collect();
        let shared_center = shared_center(&info);
        Self {
            annotations: annotations::Overlays::default(),
            metadata: None,
            delay: None,
            direction: delay::DirectionSettings::new(&info),
            groups: vec![(String::new(), info.channels.len())],
            remove: None,
            shared_center,
            absolute: shared_center.is_some(),
            info,
            backend,
            view,
            last_view: view,
            resume_at: 0.,
            previous: vec![],
            visible,
            active: 0,
            cursor: Mark {
                time: view.span * 0.5,
                freq: 0.,
            },
            selection: None,
            selection_editor: None,
            copied_until: 0.,
            cfg: Settings::default(),
            floor: -109.,
            ceiling: -22.,
            mode: 0,
            trace: None,
            psd: None,
            approved: None,
            issue: None,
            panel: true,
            drawer: true,
            tuned: false,
            drag: Drag::New,
            wheel: 0.,
            frequency_scroll: false,
            nav_surface: Default::default(),
        }
    }

    // The replacement owns a fresh backend. Only migrate view state, never
    // cached results, pending jobs or consent for a particular S3 transfer.
    fn restore(&mut self, old: &Self, change: Change) {
        let removed = match change {
            Change::Add => 0..0,
            Change::Remove(group) => {
                let start: usize = old.groups[..group].iter().map(|(_, size)| size).sum();
                start..start + old.groups[group].1
            }
        };
        let remap = |ch: usize| {
            if ch < removed.start {
                Some(ch)
            } else if ch >= removed.end {
                Some(ch - removed.len())
            } else {
                None
            }
        };
        self.visible = old.visible.iter().copied().filter_map(remap).collect();
        self.active = remap(old.active)
            .or_else(|| self.visible.first().copied())
            .unwrap_or_else(|| removed.start.min(self.info.channels.len() - 1));
        if self.visible.is_empty() {
            self.visible.push(self.active);
        }
        if change == Change::Add {
            let first = old.info.channels.len();
            if self.visible.len() == 8 {
                let i = self.visible.iter().position(|&i| i != self.active).unwrap();
                self.visible.remove(i);
            }
            self.visible
                .extend((first..self.info.channels.len()).take(8 - self.visible.len()));
        }
        // Preserve a deliberate scale choice across compatible channel edits.
        if old.shared_center.is_some() && self.shared_center.is_some() {
            self.absolute = old.absolute;
        }
        self.cfg = old.cfg;
        self.floor = old.floor;
        self.ceiling = old.ceiling;
        self.mode = old.mode;
        // Anchor the cursor and viewport to a surviving recording. Time zero
        // can move in either direction when the earliest input changes.
        let anchor = if remap(old.active).is_some() {
            old.active
        } else {
            (0..old.info.channels.len())
                .find(|&i| remap(i) == Some(self.active))
                .unwrap()
        };
        let before = &old.info.channels[anchor];
        let after = &self.info.channels[self.active];
        // Entering a set may also reveal gaps within a standalone recording.
        let translate_time = |t: f64| {
            let i = before
                .captures
                .partition_point(|c| c.start <= t as u64)
                .saturating_sub(1);
            let new_start = after.captures.get(i).unwrap_or(&after.captures[0]).start;
            t + (new_start as i64 - before.captures[i].start as i64) as f64
        };
        let len = self.info.len;
        let translate = |mut v: View| {
            if v.span >= old.info.len as f64 {
                v.span = len as f64;
            } else {
                v.start = translate_time(v.start + v.span / 2.) - v.span / 2.;
            }
            v.clamp(len, old.cfg.n);
            v
        };
        self.previous = old.previous.iter().copied().map(translate).collect();
        self.view = translate(old.view);
        self.last_view = self.view;
        self.cursor = old.cursor;
        self.cursor.time = translate_time(old.cursor.time).clamp(0., (len - 1) as f64);
        self.selection = old.selection.and_then(|marks| {
            let shifted = marks.map(|mut mark| {
                mark.time = translate_time(mark.time).clamp(0., len as f64);
                mark
            });
            (shifted[0].time != shifted[1].time).then_some(shifted)
        });
        self.tuned = old.tuned && self.selection.is_some();
    }

    fn update(&mut self, gpu: &mut Spectrogram) {
        let result = self.backend.poll();
        if self.annotations.pending() && !self.backend.busy {
            self.annotations.receive(result);
        } else if let Some(dialog) = &mut self.metadata
            && dialog.pending()
            && !self.backend.busy
        {
            dialog.receive(result, &self.info, &self.groups);
        } else if let Some(dialog) = &mut self.delay
            && dialog.pending()
            && !self.backend.busy
        {
            dialog.receive(result);
        } else if let Some(result) = result {
            match result {
                Ok(Reply::Image(tile, data)) if data.len() == WIDTH * HEIGHT => {
                    gpu.insert(tile, &data)
                }
                Ok(Reply::Trace {
                    probe,
                    spectrum,
                    traces,
                }) if spectrum.len() == probe.cfg.n => {
                    self.trace = Some(Trace {
                        probe,
                        spectrum,
                        traces,
                    });
                }
                Ok(Reply::Psd(batch))
                    if batch.sum.len() == batch.request.cfg.n
                        && batch.windows > 0
                        && batch.next > batch.request.start
                        && batch.next <= batch.request.end =>
                {
                    if let Some(estimate) = &mut self.psd {
                        estimate.add(batch);
                    }
                }
                Err(e) => self.issue = Some(e),
                _ => self.issue = Some("Invalid analysis response".into()),
            }
        }
        if !self.backend.busy {
            if let Some(dialog) = &mut self.delay {
                dialog.request(&mut self.backend, &self.info.key);
            } else if let Some(dialog) = &mut self.metadata {
                dialog.request(&mut self.backend, &self.info.key);
            }
        }
    }

    fn request(&mut self, job: Job) {
        if let Err(e) = self.backend.request(Request::Analyze {
            key: self.info.key.clone(),
            job,
        }) {
            self.issue = Some(e);
        }
    }

    fn focus(&mut self) {
        if let Some([a, b]) = self.selection {
            self.previous.push(self.view);
            self.view.start = a.time.min(b.time);
            self.view.span = (b.time - a.time).abs().max(16.);
            self.view.clamp(self.info.len, self.cfg.n);
        }
    }

    fn fit(&mut self) {
        self.previous.push(self.view);
        self.view = View::fit(self.info.len);
    }

    fn select(&mut self, index: usize) {
        self.active = index;
        if !self.visible.contains(&index) {
            if self.visible.len() >= 8 {
                self.visible.remove(0);
            }
            self.visible.push(index);
        }
    }

    fn solo(&mut self) {
        if self.visible.len() == 1 {
            self.all();
        } else {
            self.visible = vec![self.active];
        }
    }

    fn all(&mut self) {
        let start = self.active / 8 * 8;
        self.visible = (start..(start + 8).min(self.info.channels.len())).collect();
    }

    fn keys(&mut self, ctx: &Context) {
        ctx.input(|i| {
            if i.key_pressed(Key::F) {
                self.fit();
            }
            if i.key_pressed(Key::Z) {
                self.focus();
            }
            if i.key_pressed(Key::Backspace)
                && let Some(v) = self.previous.pop()
            {
                self.view = v;
            }
            if i.key_pressed(Key::Escape) {
                self.selection = None;
                self.tuned = false;
            }
            if i.key_pressed(Key::D) {
                self.drawer = !self.drawer;
            }
            if i.key_pressed(Key::P) {
                self.panel = !self.panel;
            }
            if i.key_pressed(Key::S) {
                self.solo();
            }
            if i.key_pressed(Key::T) && self.band().is_some() {
                self.tuned = !self.tuned;
            }
            let count = self.info.channels.len();
            if i.key_pressed(Key::ArrowDown) {
                self.select((self.active + 1) % count);
            }
            if i.key_pressed(Key::ArrowUp) {
                self.select((self.active + count - 1) % count);
            }
            for (n, key) in [
                Key::Num0,
                Key::Num1,
                Key::Num2,
                Key::Num3,
                Key::Num4,
                Key::Num5,
                Key::Num6,
                Key::Num7,
                Key::Num8,
                Key::Num9,
            ]
            .into_iter()
            .skip(usize::from(!self.info.is_demo()))
            .take(count)
            .enumerate()
            {
                if i.key_pressed(key) {
                    self.select(n);
                }
            }
        });
    }

    fn band(&self) -> Option<Band> {
        let [a, b] = self.selection?;
        let width = (b.freq - a.freq).abs();
        (width > 0. && width < 1.).then_some(Band {
            center: (a.freq + b.freq) * 0.5,
            width,
        })
    }

    fn probe(&self) -> Probe {
        Probe {
            channel: self.active,
            time: self.cursor.time as i64,
            cfg: self.cfg,
            span: 4096,
            band: if self.tuned { self.band() } else { None },
        }
    }

    fn draw(&mut self, ui: &mut Ui, gpu: &mut Spectrogram) {
        let last_surface = std::mem::take(&mut self.nav_surface);
        Panel::bottom("status")
            .frame(
                Frame::new()
                    .fill(PANEL)
                    .inner_margin(Margin::symmetric(15, 6)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if let Some(e) = &self.issue {
                        ui.colored_label(GOLD, e);
                        if ui.button("Retry").clicked() {
                            self.issue = None;
                        }
                    } else {
                        ui.colored_label(ICE, &self.backend.label);
                        ui.separator();
                        ui.monospace(format!(
                            "{} CH    {}S/s    {} samples",
                            self.info.channels.len(),
                            units(self.info.rate, ""),
                            sample_count(self.info.len)
                        ));
                        ui.colored_label(GOLD, &self.info.warning);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if self.backend.busy {
                                ui.spinner();
                            }
                            last_surface.status(ui);
                        });
                    }
                });
            });
        let wide = ui.available_width() > 740.;
        if !wide && self.panel {
            Window::new("Analysis")
                .default_width(270.)
                .min_width(246.)
                .resizable(true)
                .vscroll(true)
                .show(ui.ctx(), |ui| {
                    self.inspector(ui);
                });
        }
        if self.panel && wide {
            let panel = Panel::right("analysis")
                .default_size(300.)
                .size_range(276. ..=ui.available_width() - 420.)
                .resizable(true)
                .frame(Frame::new().fill(PANEL).inner_margin(15))
                .show(ui, |ui| {
                    ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| self.inspector(ui));
                });
            let edge = panel.response.rect.left_center();
            ui.painter().rect_filled(
                Rect::from_center_size(edge + vec2(1., 0.), vec2(3., 36.)),
                2.,
                MUTED,
            );
        }
        if self.drawer {
            let height = ui.available_height();
            // Keep space for the time ruler, toolbar and all visible channels.
            let horizontal_margin = 13;
            let min_height =
                self.trace_min_height(ui.available_width() - 2. * horizontal_margin as f32);
            let max_height = (height - 140. - self.visible.len() as f32 * 20.).max(min_height);
            let panel = Panel::bottom("trace")
                .default_size((height * 0.25).clamp(125., 220.))
                .size_range(min_height..=max_height)
                .resizable(true)
                .frame(
                    Frame::new()
                        .fill(DARK)
                        .inner_margin(Margin::symmetric(horizontal_margin, 10)),
                )
                .show(ui, |ui| self.waveform(ui));
            let edge = panel.response.rect.center_top();
            ui.painter().rect_filled(
                Rect::from_center_size(edge + vec2(0., 1.), vec2(36., 3.)),
                2.,
                MUTED,
            );
        }
        CentralPanel::default()
            .frame(Frame::new().fill(DARK).inner_margin(13))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if action(ui, Icon::Fit, "Fit", false).clicked() {
                        self.fit();
                    }
                    ui.add_enabled_ui(self.selection.is_some(), |ui| {
                        if action(ui, Icon::Focus, "Focus", false).clicked() {
                            self.focus();
                        }
                    });
                    ui.add_enabled_ui(!self.previous.is_empty(), |ui| {
                        if action(ui, Icon::Back, "Back", false).clicked() {
                            self.view = self.previous.pop().unwrap();
                        }
                    });
                    ui.separator();
                    for (label, factor) in [("−", 2.), ("+", 0.5)] {
                        if ui
                            .add(
                                Button::new(RichText::new(label).size(16.))
                                    .min_size(Vec2::splat(30.))
                                    .corner_radius(15.),
                            )
                            .clicked()
                        {
                            self.view.zoom(0.5, factor, self.info.len);
                        }
                    }
                    ui.monospace(units(self.view.span / self.info.rate, "s"));
                    ui.separator();
                    if ui
                        .add(Button::new("Solo").selected(self.visible.len() == 1))
                        .clicked()
                    {
                        self.solo();
                    }
                    let label = if self.info.channels.len() > 8 {
                        "Group of 8"
                    } else {
                        "All"
                    };
                    if ui
                        .add(Button::new(label).selected(
                            self.visible.len() == self.info.channels.len().min(8)
                                && self.visible.len() > 1,
                        ))
                        .clicked()
                    {
                        self.all();
                    }
                    // Wrap the display controls together on narrow panels.
                    ui.allocate_ui_with_layout(
                        vec2(166., ui.spacing().interact_size.y),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            self.annotations.button(ui);
                            self.frequency_button(ui);
                        },
                    );
                    if self.step(ui.max_rect().width() - 76.)
                        > 8 * (self.cfg.n / self.cfg.overlap) as u64
                    {
                        ui.colored_label(GOLD, "PREVIEW").on_hover_text(
                            "Sparse sampling can miss short bursts. Zoom in to see more detail.",
                        );
                    }
                });
                self.view.clamp(self.info.len, self.cfg.n);
                let missing = self.tracks(ui, gpu);
                if last_surface != self.nav_surface {
                    ui.ctx().request_repaint();
                }
                if self.info.s3 {
                    let now = ui.input(|i| i.time);
                    if self.view != self.last_view {
                        self.last_view = self.view;
                        self.backend.cancel();
                        self.resume_at = now + 0.1;
                    }
                    if now < self.resume_at {
                        ui.ctx()
                            .request_repaint_after(std::time::Duration::from_secs_f64(
                                self.resume_at - now,
                            ));
                        return;
                    }
                }
                if self.delay.is_none() && !self.backend.busy && self.issue.is_none() {
                    let probe = self.probe();
                    let psd = self.pending_psd();
                    if self.info.channels[self.active]
                        .capture(probe.time as u64)
                        .is_some()
                        && self.trace.as_ref().is_none_or(|t| t.probe != probe)
                        && (missing.is_none() || self.trace.is_none())
                    {
                        self.request(Job::Trace(probe));
                    } else if let Some(mask) = self.annotations.missing(&self.visible) {
                        self.annotations
                            .request(&mut self.backend, &self.info.key, mask);
                    } else if let Some(tile) = missing {
                        self.request(Job::Image(tile));
                    } else if let Some(request) = psd {
                        self.request(Job::Psd(request));
                    }
                }
            });
    }
}

fn sample_count(count: u64) -> String {
    let mut digits = count.to_string();
    let mut i = digits.len();
    while i > 3 {
        i -= 3;
        digits.insert(i, ',');
    }
    digits
}

fn units(value: f64, unit: &str) -> String {
    axis_units(value, unit, f64::INFINITY)
}

fn axis_units(value: f64, unit: &str, tick_step: f64) -> String {
    let (scale, prefix) = match value.abs() {
        v if v >= 1e9 => (1e9, "G"),
        v if v >= 1e6 => (1e6, "M"),
        v if v >= 1e3 => (1e3, "k"),
        v if v == 0. || v >= 1. => (1., ""),
        v if v >= 1e-3 => (1e-3, "m"),
        v if v >= 1e-6 => (1e-6, "µ"),
        _ => (1e-9, "n"),
    };
    // Retain distinct tick labels for narrow spans around high RF frequencies.
    let precision = (scale / tick_step).log10().ceil().clamp(3., 12.) as usize;
    let s = format!("{:.*}", precision, value / scale);
    format!(
        "{} {prefix}{unit}",
        s.trim_end_matches('0').trim_end_matches('.')
    )
}

#[cfg(all(test, not(target_arch = "wasm32")))]
fn demo_recording() -> Recording {
    static INFO: std::sync::OnceLock<Recording> = std::sync::OnceLock::new();
    INFO.get_or_init(|| sigmund_core::recording::Demo::Uca.generate().describe())
        .clone()
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn about_logo_opens_the_repository_in_a_new_tab() {
        let ctx = Context::default();
        let about = About::new(&ctx, None);
        let mut rect = Rect::NOTHING;
        ctx.run_ui(RawInput::default(), |ui| {
            rect = about.github_link(ui).rect;
        })
        .drop_without_applying_deltas();
        let pos = rect.center();
        let click = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let output = ctx.run_ui(
            RawInput {
                events: vec![Event::PointerMoved(pos), click(true), click(false)],
                ..Default::default()
            },
            |ui| {
                about.github_link(ui);
            },
        );
        let opened = output.platform_output.commands.iter().any(|command| {
            matches!(command, OutputCommand::OpenUrl(link)
                if link.new_tab && link.url == "https://github.com/volgy/sigmund")
        });
        output.drop_without_applying_deltas();
        assert!(opened);
    }

    #[test]
    fn absolute_frequency_requires_a_known_center_on_every_capture() {
        let mut info = demo_recording();
        assert_eq!(shared_center(&info), Some(915e6));
        // Check the last channel as well as the first.
        info.channels[4].captures[0].freq = None;
        assert_eq!(shared_center(&info), None);
        info.channels[4].captures[0].freq = Some(914e6);
        assert_eq!(shared_center(&info), None);
        let mut second = info.channels[4].captures[0].clone();
        second.start = info.len / 2;
        second.stored = second.start;
        info.channels[4].captures[0].end = second.start;
        info.channels[4].captures[0].freq = Some(915e6);
        info.channels[4].captures.push(second);
        assert_eq!(shared_center(&info), None);
        info.channels[4].captures[1].freq = Some(915e6);
        assert_eq!(shared_center(&info), Some(915e6));
    }

    #[test]
    fn edits_preserve_measurements_and_reindex_visible_channels() {
        let data = demo_recording();
        let scope = |groups: Vec<usize>, delay: u64| {
            let mut info = data.clone();
            info.channels.truncate(groups.iter().sum());
            info.len += delay;
            if delay != 0 {
                for ch in &mut info.channels[..2] {
                    ch.captures[0].start += delay;
                    ch.captures[0].end += delay;
                }
            }
            let mut s = Scope::new(
                info,
                Backend::new(&Context::default(), false, None).unwrap(),
            );
            s.groups = groups.into_iter().map(|n| (String::new(), n)).collect();
            s
        };
        let mut old = scope(vec![2], 0);
        assert_eq!(old.frequency_center(), Some(915e6));
        old.absolute = false;
        old.active = 1;
        old.visible = vec![1];
        old.previous.push(old.view);
        old.view.span = 500.;
        old.view.start = 250.;
        old.cursor.time = 400.;
        old.selection = Some([
            Mark {
                time: 300.,
                freq: 0.1,
            },
            Mark {
                time: 600.,
                freq: 0.2,
            },
        ]);
        old.tuned = true;
        old.cfg.n = 512;
        let mut added = scope(vec![2, 1], 100);
        added.restore(&old, Change::Add);
        assert_eq!(added.frequency_center(), None);
        assert_eq!((added.active, added.visible.as_slice()), (1, &[1, 2][..]));
        assert_eq!((added.view.start, added.cursor.time), (350., 500.));
        assert_eq!(added.previous[0].span, added.info.len as f64);
        assert_eq!(sample_interval(added.selection.unwrap()), (400, 700));
        assert!(added.tuned && added.cfg.n == 512);
        let mut removed = scope(vec![2], 0);
        removed.restore(&added, Change::Remove(1));
        assert_eq!(removed.visible, [1]);
        assert_eq!((removed.view.start, removed.cursor.time), (250., 400.));
        let mut remaining = scope(vec![1], 0);
        remaining.restore(&added, Change::Remove(0));
        assert_eq!(remaining.active, 0);
        assert_eq!(remaining.visible, [0]);
        assert_eq!(remaining.cursor.time, 500.);
    }
}
