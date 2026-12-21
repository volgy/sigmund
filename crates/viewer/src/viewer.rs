pub(crate) mod controls;
use controls::{Icon, action};
mod inspector;
mod plots;
mod psd;

use crate::{backend::Backend, library::Library, render::Spectrogram};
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
}

struct Scope {
    info: Recording,
    backend: Backend,
    view: View,
    last_view: View,
    resume_at: f64,
    previous: Vec<View>,
    cursor: Mark,
    selection: Option<[Mark; 2]>,
    active: usize,
    visible: Vec<usize>,
    cfg: Settings,
    floor: f32,
    ceiling: f32,
    mode: usize,
    tuned: bool,
    drag: Drag,
    wheel: f32,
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
            gpu: Spectrogram::new(cc.wgpu_render_state.as_ref().unwrap()),
            scope: None,
        }
    }
}

struct About {
    pending: Option<Backend>,
    server: Option<String>,
}

impl About {
    fn new(ctx: &Context, scope: Option<&Scope>) -> Self {
        let mut about = Self {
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

    fn show(&mut self, ctx: &Context) -> bool {
        if let Some(reply) = self.pending.as_mut().and_then(Backend::poll) {
            self.pending = None;
            self.server = Some(match reply {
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
                if let Some(info) = &self.server {
                    text.push_str(&format!("\n\nServer {info}"));
                }
                ui.monospace(&text);
                if self.pending.is_some() {
                    ui.spinner();
                } else if ui.button("Copy build information").clicked() {
                    ctx.copy_text(text);
                }
            });
        open
    }
}

fn brand(ui: &mut Ui) -> bool {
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
        Label::new(RichText::new("sigmund").size(22.).strong().color(PAPER)).sense(Sense::click()),
    );
    (logo | name).on_hover_text("About Sigmund").clicked()
}

impl eframe::App for Viewer {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if let Some((info, backend)) = self.library.poll(&ctx) {
            self.gpu.clear();
            let mut next = Scope::new(info, backend);
            if let Some(old) = &self.scope {
                next.panel = old.panel;
                next.drawer = old.drawer;
            }
            self.scope = Some(next);
        }
        let typing = ctx.egui_wants_keyboard_input();
        if self.about.is_none() && !typing && !self.library.editing_location() {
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
                    if brand(ui) {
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
                        if let Some(s) = &self.scope {
                            if self.library.opening() {
                                ui.spinner();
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
        self.library.sidebar(ui);
        if let Some(s) = &mut self.scope {
            if !self.library.modal()
                && self.about.is_none()
                && !typing
                && !ctx.egui_wants_keyboard_input()
            {
                s.keys(&ctx);
            }
            s.update(&mut self.gpu);
            s.draw(ui, &mut self.gpu);
        } else {
            CentralPanel::default()
                .frame(Frame::new().fill(DARK))
                .show(ui, |ui| {
                    ui.centered_and_justified(|ui| {
                        if self.library.opening() {
                            ui.spinner();
                        } else {
                            ui.weak("Open a SigMF recording to start");
                        }
                    });
                });
        }
        self.library.dialog(&ctx);
        if let Some(about) = &mut self.about
            && (!about.show(&ctx) || ctx.input(|i| i.key_pressed(Key::Escape)))
        {
            self.about = None;
        }
    }
}

impl Scope {
    fn new(info: Recording, backend: Backend) -> Self {
        let view = View::fit(info.len);
        let visible = (0..info.channels.len().min(4)).collect();
        Self {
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
        }
    }

    fn update(&mut self, gpu: &mut Spectrogram) {
        if let Some(result) = self.backend.poll() {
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
        (width > 0.).then_some(Band {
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
                            self.info.len
                        ));
                        ui.colored_label(GOLD, &self.info.warning);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if self.backend.busy {
                                ui.spinner();
                            }
                            if ui.available_width() > 350. {
                                ui.colored_label(
                                    MUTED,
                                    "Scroll to zoom   ·   Right-drag to pan   ·   Drag to select",
                                );
                            }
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
                    if self.step(ui.max_rect().width() - 76.)
                        > 8 * (self.cfg.n / self.cfg.overlap) as u64
                    {
                        ui.colored_label(GOLD, "PREVIEW").on_hover_text(
                            "Sparse sampling can miss short bursts. Zoom in to see more detail.",
                        );
                    }
                });
                self.view.clamp(self.info.len, self.cfg.n);
                self.navigator(ui);
                let missing = self.tracks(ui, gpu, ui.available_height());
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
                if !self.backend.busy && self.issue.is_none() {
                    let probe = self.probe();
                    let psd = self.pending_psd();
                    if self.info.channels[self.active]
                        .capture(probe.time as u64)
                        .is_some()
                        && self.trace.as_ref().is_none_or(|t| t.probe != probe)
                        && (missing.is_none() || self.trace.is_none())
                    {
                        self.request(Job::Trace(probe));
                    } else if let Some(tile) = missing {
                        self.request(Job::Image(tile));
                    } else if let Some(request) = psd {
                        self.request(Job::Psd(request));
                    }
                }
            });
    }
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
