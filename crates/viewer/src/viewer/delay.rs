//! Read-only selection analysis. Only one measurement is in flight at a time.
mod direction;
pub(super) use direction::Setup as DirectionSettings;
mod table;
mod xcorr;
use super::*;
use sigmund_core::delay::{
    Calibration, Delay, DelayRequest, Fit, MAX_SAMPLES, MIN_OVERLAP, MIN_SAMPLES, Method, Phase,
    Quality,
};

#[derive(Clone, Copy, Debug, PartialEq, Hash)]
enum Mode {
    Tdoa,
    Calibration,
    Direction,
}

#[derive(Clone, Copy, PartialEq)]
enum Estimator {
    Correlation,
    Regression,
}

#[derive(Clone, Copy)]
struct CalibrationView<'a> {
    data: &'a Calibration,
    estimator: Estimator,
}

impl<'a> CalibrationView<'a> {
    fn fit(self, d: &'a Delay) -> Option<(f64, &'a Phase)> {
        if d.quality == Quality::Unresolved {
            return None;
        }
        match self.estimator {
            Estimator::Correlation => Some((d.samples, &d.aligned)),
            Estimator::Regression => self.data.regression.as_ref().map(|f| (f.samples, &f.phase)),
        }
    }
}

// Free-space approximation for propagation in air.
const SPEED_OF_LIGHT_M_S: f64 = 299_792_458.;
const DEFAULT_PATH_M: f64 = 10_000.;
const CALIBRATION_LAG: usize = 32;

fn default_max_lag(rate: f64, samples: u64) -> usize {
    // Round outward so a path difference of exactly 10 km is in range.
    let lag = (DEFAULT_PATH_M * rate / SPEED_OF_LIGHT_M_S).ceil() as u64;
    lag.min(samples.min(MAX_SAMPLES).saturating_sub(1)) as usize
}

fn meters(seconds: f64) -> String {
    let distance = (seconds * SPEED_OF_LIGHT_M_S).round();
    let sign = if distance < 0. { "-" } else { "" };
    format!("{sign}{} m", sample_count(distance.abs() as u64))
}

fn lag_label(lag: f64, rate: f64, precision: f64) -> String {
    let t = lag / rate;
    format!("{}  ·  {}", axis_units(t, "s", precision / rate), meters(t))
}

struct Row {
    channel: usize,
    results: [Option<Result<Delay, String>>; 3],
    calibration: Option<Box<Calibration>>,
}

impl Row {
    fn view(&self, method: Method, estimator: Estimator) -> Option<CalibrationView<'_>> {
        (method == Method::Calibration).then_some(CalibrationView {
            data: self.calibration.as_deref()?,
            estimator,
        })
    }
}

pub(super) struct Dialog {
    query: DelayRequest,
    rows: Vec<Row>,
    pending: Option<(usize, Method)>,
    focus: usize,
    warning: Option<String>,
    transfer: [Option<u64>; 3],
    normalization: Method,
    estimator: Estimator,
    coarse: bool,
    calibration_limit: usize,
    mode: Mode,
    size: Option<Vec2>,
    draft_limit: usize,
    plot: xcorr::Plot,
    direction: direction::Panel,
}

fn center_warning(scope: &Scope, start: u64, end: u64) -> Option<String> {
    let centers: Vec<_> = scope
        .visible
        .iter()
        .map(|&ch| {
            (
                ch,
                selection::channel_center(&scope.info.channels[ch], start, end),
            )
        })
        .collect();
    let first = centers[0].1;
    if first.is_ok() && centers.iter().all(|&(_, c)| c == first) {
        return None;
    }
    Some(
        centers
            .into_iter()
            .map(|(ch, c)| {
                let value = c.map_or_else(str::to_owned, |hz| axis_units(hz, "Hz", 0.001));
                format!("{}  {value}", scope.channel_label(ch))
            })
            .collect::<Vec<_>>()
            .join("     ·     "),
    )
}

impl Dialog {
    pub fn new(scope: &Scope, marks: [Mark; 2]) -> Self {
        let (start, end) = sample_interval(marks);
        let reference = scope.active;
        let max_lag = default_max_lag(scope.info.rate, end - start);
        let band = scope.band().unwrap_or(Band {
            center: 0.,
            width: 1.,
        });
        let mut dialog = Self {
            query: DelayRequest {
                reference,
                target: reference,
                start,
                end,
                band,
                max_lag,
            },
            rows: vec![],
            pending: None,
            focus: 0,
            transfer: [None; 3],
            normalization: Method::Global,
            estimator: Estimator::Correlation,
            coarse: false,
            calibration_limit: CALIBRATION_LAG.min((end - start).saturating_sub(1) as usize),
            mode: Mode::Tdoa,
            size: None,
            draft_limit: max_lag,
            plot: Default::default(),
            direction: direction::Panel::new(scope, start, end, band),
            warning: center_warning(scope, start, end),
        };
        dialog.reset(scope, reference);
        dialog
    }

    fn reset(&mut self, scope: &Scope, reference: usize) {
        self.query.reference = reference;
        self.rows = scope
            .visible
            .iter()
            .filter(|&&ch| ch != reference)
            .map(|&channel| Row {
                channel,
                results: [None, None, None],
                calibration: None,
            })
            .collect();
        self.focus = 0;
        self.plot = Default::default();
        self.transfer = [self.transfer_size(scope); 3];
    }

    fn transfer_size(&self, scope: &Scope) -> Option<u64> {
        let info = &scope.info;
        let frames = self.query.end - self.query.start;
        let bytes = self
            .rows
            .iter()
            .map(|r| {
                let a = &info.channels[self.query.reference];
                let b = &info.channels[r.channel];
                // Different inputs can share a basename. Count both until we
                // can prove the lanes share an interleaved frame.
                let stride = a.frame_size + b.frame_size;
                frames.saturating_mul(stride as u64)
            })
            .fold(0u64, u64::saturating_add);
        (info.s3 && bytes > 64 * 1024 * 1024).then_some(bytes)
    }

    fn active_method(&self) -> Method {
        match self.mode {
            Mode::Tdoa => self.normalization,
            Mode::Calibration => Method::Calibration,
            Mode::Direction => Method::Global,
        }
    }

    fn limit(&self, method: Method) -> usize {
        if method == Method::Calibration {
            self.calibration_limit
        } else {
            self.query.max_lag
        }
    }

    pub fn pending(&self) -> bool {
        self.pending.is_some() || self.direction.pending
    }

    pub fn request(&mut self, backend: &mut Backend, key: &str) {
        if self.mode == Mode::Direction {
            self.direction.request(backend, key);
            return;
        }
        let norm = self.active_method();
        let max_lag = self.limit(norm);
        if max_lag != self.draft_limit
            || self.transfer[norm as usize].is_some()
            || !(MIN_SAMPLES..=MAX_SAMPLES).contains(&(self.query.end - self.query.start))
        {
            return;
        }
        let Some((i, row)) = self
            .rows
            .iter_mut()
            .enumerate()
            .find(|(_, r)| r.results[norm as usize].is_none())
        else {
            return;
        };
        let query = DelayRequest {
            target: row.channel,
            max_lag,
            ..self.query
        };
        match backend.request(Request::Analyze {
            key: key.into(),
            job: match norm {
                Method::Global => Job::Delay(query),
                Method::Overlap => Job::DelayOverlap(query),
                Method::Calibration => self.direction.calibration_job(query),
            },
        }) {
            Ok(()) => self.pending = Some((i, norm)),
            Err(e) => row.results[norm as usize] = Some(Err(e)),
        }
    }

    pub fn receive(&mut self, reply: Option<sigmund_core::analysis::Response>) {
        if self.direction.pending {
            self.direction.receive(reply);
            return;
        }
        let Some((i, norm)) = self.pending.take() else {
            return;
        };
        let margin = if norm == Method::Overlap {
            MIN_OVERLAP
        } else {
            1
        };
        let radius = self
            .limit(norm)
            .min((self.query.end - self.query.start) as usize - margin);
        let row = &mut self.rows[i];
        row.results[norm as usize] = reply.map(|r| {
            let valid_fit = |fit: &Fit| {
                fit.samples.abs() <= radius as f64
                    && fit.phase.radians.is_finite()
                    && fit.phase.magnitude.is_finite()
                    && !fit.phase.groups.is_empty()
            };
            let d = match r? {
                Reply::Delay(d) if norm != Method::Calibration => d,
                Reply::Calibration(d, c)
                    if norm == Method::Calibration
                        && c.gain_db.is_finite()
                        && valid_fit(&c.coarse)
                        && c.regression.as_ref().is_none_or(valid_fit) =>
                {
                    row.calibration = Some(c);
                    d
                }
                _ => return Err("Invalid delay response".into()),
            };
            if d.samples.abs() <= radius as f64
                && d.aligned.magnitude.is_finite()
                && d.curve.len() == 4 * radius + 1
                && !d.aligned.groups.is_empty()
                && !d.synced.groups.is_empty()
            {
                Ok(d)
            } else {
                Err("Invalid delay response".into())
            }
        });
    }

    pub fn show(&mut self, ctx: &Context, scope: &mut Scope) -> bool {
        let n = self.query.end - self.query.start;
        let valid = (MIN_SAMPLES..=MAX_SAMPLES).contains(&n);
        let mut height = 620. + self.rows.len() as f32 * 30.;
        if self.warning.is_some() {
            height += 92.;
        }
        if !scope.info.warning.is_empty() {
            height += 24.;
        }
        let max = (ctx.content_rect().size() - Vec2::splat(48.)).max(Vec2::splat(100.));
        let min = vec2(430., 320.).min(max);
        let size = self.size.unwrap_or(vec2(970., height)).clamp(min, max);
        let mut close = false;
        let modal = Modal::new(Id::new("delay"))
            .frame(Frame::window(&ctx.style_of(Theme::Dark)))
            .show(ctx, |ui| {
                ui.set_width(size.x);
                ui.set_height(size.y);
                let corner = ui.min_rect().right_bottom() + vec2(10., 10.);
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(16.), Sense::hover());
                    Icon::Trace.paint(ui.painter(), r, ICE);
                    ui.label(RichText::new("Delay & phase").strong().size(19.));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        close = ui.button("×").on_hover_text("Close (Esc)").clicked();
                        let mut reference = self.query.reference;
                        ComboBox::from_id_salt("reference")
                            .width(94.)
                            .selected_text(scope.channel_label(reference))
                            .show_ui(ui, |ui| {
                                for &ch in &scope.visible {
                                    ui.selectable_value(
                                        &mut reference,
                                        ch,
                                        scope.channel_label(ch),
                                    )
                                    .on_hover_text(&scope.info.channels[ch].name);
                                }
                            });
                        ui.label("Reference");
                        if reference != self.query.reference {
                            if self.pending.take().is_some() {
                                scope.backend.cancel();
                            }
                            self.reset(scope, reference);
                        }
                    });
                });
                let rate = scope.info.rate;
                let band = self.query.band;
                let caption = format!(
                    "A–B    {} samples    ·    {}    ·    {} to {} relative to center",
                    sample_count(n),
                    units(n as f64 / rate, "s"),
                    units((band.center - band.width / 2.) * rate, "Hz"),
                    units((band.center + band.width / 2.) * rate, "Hz")
                );
                ui.label(RichText::new(caption).monospace().color(MUTED));
                if !valid {
                    let limit = sample_count(MAX_SAMPLES);
                    ui.colored_label(
                        GOLD,
                        format!("Edit A–B to select {MIN_SAMPLES} to {limit} samples."),
                    );
                } else {
                    self.results(ui, scope);
                }
                // The modal is centered, so moving one corner by dx changes
                // the total width by 2 dx. Leave the grip outside the scroll area.
                let grip = Rect::from_min_max(corner - Vec2::splat(22.), corner);
                let handle = ui
                    .interact(grip, ui.id().with("resize"), Sense::click_and_drag())
                    .on_hover_cursor(CursorIcon::ResizeNwSe)
                    .on_hover_text("Drag to resize · Double-click to reset");
                for v in [5., 10., 15.] {
                    let end = corner - Vec2::splat(2.);
                    ui.painter().line_segment(
                        [end - vec2(v, 0.), end - vec2(0., v)],
                        Stroke::new(
                            1.5,
                            if handle.hovered() || handle.dragged() {
                                ICE
                            } else {
                                MUTED
                            },
                        ),
                    );
                }
                if handle.double_clicked() {
                    self.size = None;
                } else if handle.dragged() {
                    self.size = Some((size + handle.drag_delta() * 2.).clamp(min, max));
                }
            });
        close || modal.should_close()
    }

    fn delay_control(&mut self, ui: &mut Ui, scope: &mut Scope) {
        let n = (self.query.end - self.query.start) as usize;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 5.;
            ui.spacing_mut().button_padding.x = 8.;
            if self.mode == Mode::Tdoa {
                ui.label("Normalization");
                controls::segment(ui, &mut self.normalization, Method::Global, "Global")
                    .on_hover_text("Use the full A–B energy at every lag. A good choice for complete bursts.");
                controls::segment(ui, &mut self.normalization, Method::Overlap, "Overlap")
                    .on_hover_text("Use only the energy of the overlapping samples at each lag. Short matches can score high.");
            } else {
                ui.label("Estimator");
                controls::segment(ui, &mut self.estimator, Estimator::Correlation, "Correlation")
                    .on_hover_text("Refines the correlation peak. Start here for shared broadband noise, especially at low SNR.");
                controls::segment(ui, &mut self.estimator, Estimator::Regression, "Phase regression")
                    .on_hover_text("Fits a line to residual phase with equal weight per strong bin. Try this with clean broadband noise and a few interfering tones.");
            }
            if ui.available_size_before_wrap().x < 485. {
                ui.end_row();
            } else {
                ui.separator();
            }
            let overlap = self.active_method() == Method::Overlap;
            let max = n - if overlap { MIN_OVERLAP } else { 1 };
            let mut lag = self.draft_limit.min(max);
            ui.label("Max delay").on_hover_text(
                "Search both signs up to this delay. Click the sample count to type a value.",
            );
            ui.spacing_mut().slider_width = (ui.available_size_before_wrap().x - 335.).clamp(90., 228.);
            let slider = ui.add(
                Slider::new(&mut lag, 1..=max)
                    .logarithmic(true)
                    .show_value(false),
            );
            let suffix = if lag == 1 { " sample" } else { " samples" };
            let value = ui.add(
                DragValue::new(&mut lag)
                    .range(1..=max)
                    .suffix(suffix)
                    .update_while_editing(false),
            );
            if slider.changed() || value.changed() {
                self.draft_limit = lag;
            }
            if ui
                .small_button("Full")
                .on_hover_text("Restore the full delay search range")
                .clicked()
            {
                self.draft_limit = n - 1;
            }
            let t = lag as f64 / scope.info.rate;
            ui.label(
                RichText::new(format!(
                    "±{}  ·  ±{}",
                    axis_units(t, "s", 1. / scope.info.rate),
                    meters(t)
                ))
                .color(ICE),
            )
            .on_hover_text("Symmetric delay and equivalent one-way path difference in air");
        });
        // Avoid a new set of reads on each drag event.
        if self.draft_limit != self.limit(self.active_method())
            && !ui.input(|i| i.pointer.any_down())
        {
            self.apply_limit(scope);
            ui.ctx().request_repaint();
        }
    }

    fn apply_limit(&mut self, scope: &mut Scope) {
        let methods: &[Method] = if self.mode == Mode::Calibration {
            self.calibration_limit = self.draft_limit;
            &[Method::Calibration]
        } else {
            self.query.max_lag = self.draft_limit;
            &[Method::Global, Method::Overlap]
        };
        self.invalidate(scope, methods);
    }

    fn invalidate(&mut self, scope: &mut Scope, methods: &[Method]) {
        if self
            .pending
            .is_some_and(|(_, method)| methods.contains(&method))
        {
            self.pending = None;
            scope.backend.cancel();
        }
        let bytes = self.transfer_size(scope);
        for &method in methods {
            self.transfer[method as usize] = bytes;
            for row in &mut self.rows {
                row.results[method as usize] = None;
                if method == Method::Calibration {
                    row.calibration = None;
                }
            }
        }
        self.plot = Default::default();
    }

    fn tabs(&mut self, ui: &mut Ui) {
        let previous = self.mode;
        ui.add_space(3.);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.;
            ui.spacing_mut().button_padding.x = 4.;
            let width = ((ui.available_width() - 4.) / 3.).floor();
            let glyph = Id::new("analysis_icon");
            for (mode, icon, title, hint) in [
                (Mode::Tdoa, Icon::Trace, "TDoA", "Measure arrival time differences by cross-correlation."),
                (Mode::Calibration, Icon::Analysis, "Calibration", "Measure receiver delay, phase and gain using a common signal."),
                (Mode::Direction, Icon::Cursor, "DF / Array", "Inspect relative phase, channel correlations and spatial modes. Add array geometry for MUSIC."),
            ] {
                let active = mode == previous;
                let label = RichText::new(title).strong().size(15.).color(if active { ICE } else { PAPER });
                let button = if width >= 118. {
                    Button::new((Atom::custom(glyph, vec2(22., 16.)), label))
                } else {
                    Button::new(label)
                };
                let tab = button
                    .selected(active)
                    .frame_when_inactive(active)
                    .min_size(vec2(width, 38.))
                    .truncate()
                    .corner_radius(CornerRadius { nw: 7, ne: 7, sw: 0, se: 0 })
                    .atom_ui(ui);
                if let Some(rect) = tab.rect(glyph) {
                    icon.paint(ui.painter(), rect, if active || tab.hovered() { ICE } else { MUTED });
                }
                let bar = Rect::from_min_max(
                    tab.rect.left_bottom() - vec2(0., if active { 3. } else { 1. }),
                    tab.rect.right_bottom(),
                );
                ui.painter().rect_filled(bar, 0., if active { ICE } else { LINE });
                if tab.response.on_hover_text(hint).clicked() {
                    self.mode = mode;
                }
            }
        });
        ui.add_space(4.);
        if self.mode != previous {
            self.draft_limit = self.limit(self.active_method());
            self.plot = Default::default();
        }
    }

    fn results(&mut self, ui: &mut Ui, scope: &mut Scope) {
        self.tabs(ui);
        ScrollArea::vertical()
            .id_salt(self.mode)
            .max_height(ui.available_height().max(70.))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if let Some(centers) = &self.warning {
                    center_banner(ui, centers);
                }
                if !scope.info.warning.is_empty() {
                    ui.colored_label(GOLD, &scope.info.warning);
                }
                self.tab_contents(ui, scope);
            });
    }

    fn tab_contents(&mut self, ui: &mut Ui, scope: &mut Scope) {
        let rate = scope.info.rate;
        let previous = (self.normalization, self.focus);
        if self.mode == Mode::Direction {
            self.direction.show(ui, scope, self.query.reference);
            return;
        }
        self.delay_control(ui, scope);
        if self.mode == Mode::Calibration {
            self.calibration_controls(ui, scope);
        }
        let norm = self.active_method();
        if let Some(bytes) = self.transfer[norm as usize] {
            self.plot = Default::default();
            ui.horizontal(|ui| {
                ui.label(format!(
                    "Estimated S3 read   up to {:.1} MiB",
                    bytes as f64 / 1048576.
                ));
                if ui.button("Run analysis").clicked() {
                    self.transfer[norm as usize] = None;
                }
            });
            return;
        }
        table::show(ui, scope, &self.rows, &mut self.focus, norm, self.estimator);
        if previous != (self.normalization, self.focus) {
            self.plot = Default::default();
        }
        let row = &self.rows[self.focus];
        ui.horizontal(|ui| {
            let pair = format!(
                "{}   /   {}",
                scope.channel_label(row.channel),
                scope.channel_label(self.query.reference)
            );
            ui.label(RichText::new(pair).strong().color(ICE));
            ui.separator();
            ui.add(
                Label::new(RichText::new(&scope.info.channels[row.channel].name).color(MUTED))
                    .truncate(),
            );
        });
        match &row.results[norm as usize] {
            None => {
                ui.label("Computing cross-correlation…");
            }
            Some(Err(e)) => {
                ui.colored_label(GOLD, e);
                if ui.button("Retry").clicked() {
                    self.rows[self.focus].results[norm as usize] = None;
                }
            }
            Some(Ok(d)) => {
                if d.quality != Quality::Isolated {
                    ui.colored_label(GOLD, assessment(&d.quality).1);
                }
                let cal = row.view(norm, self.estimator);
                if let Some(view) = cal
                    && view.fit(d).is_none()
                    && d.quality != Quality::Unresolved
                {
                    ui.colored_label(GOLD, "No valid phase fit within Max delay. Check the bandwidth or widen the search.");
                }
                let n = self.query.end - self.query.start;
                // Leave room for the phase controls and explanatory line below the plots.
                let footer = if cal.is_some() { 78. } else { 64. };
                let height = (ui.available_height() - footer).max(158.);
                let plot_height = if cal.is_some() {
                    (height * 0.54).max(124.)
                } else {
                    height
                };
                self.plot
                    .show(ui, d, rate, cal, self.query.band.width, plot_height);
                if let Some(view) = cal {
                    if let Some((samples, phase)) = view.fit(d) {
                        ui.horizontal_wrapped(|ui| {
                            phase_title(ui, "PHASE RESIDUAL");
                            controls::segment(ui, &mut self.coarse, true, "Coarse")
                                .on_hover_text("After half-sample alignment. Gold shows the selected estimator’s fitted phase slope and offset.");
                            controls::segment(ui, &mut self.coarse, false, "Final")
                                .on_hover_text("After removing the selected delay and phase. Look for scatter or curvature around zero.");
                        });
                        let coarse = &view.data.coarse;
                        let (points, line) = if self.coarse {
                            (
                                &coarse.phase,
                                (
                                    phase.radians - coarse.phase.radians,
                                    samples - coarse.samples,
                                ),
                            )
                        } else {
                            (phase, (0., 0.))
                        };
                        phase_plot(
                            ui,
                            points,
                            self.query.band,
                            rate,
                            Some(line),
                            (height - plot_height - 26.).max(107.),
                        );
                        let note = if self.coarse {
                            "Gold shows the residual slope and offset predicted by the selected estimator."
                        } else {
                            "Residuals should cluster near 0°. A slope suggests remaining delay."
                        };
                        ui.colored_label(MUTED, note);
                    }
                } else if norm == Method::Overlap {
                    let count = n as f64 - d.samples.abs();
                    let support = format!(
                        "Overlap at peak   {count:.1} samples ({:.1}%)   ·   Minimum {MIN_OVERLAP} samples   ·   Short overlaps can score high by chance.",
                        100. * count / n as f64
                    );
                    ui.colored_label(if count < n as f64 * 0.1 { GOLD } else { MUTED }, support);
                } else {
                    let note = "Global uses the full selection’s energy. At large delays, less overlap can lower the peak.";
                    ui.colored_label(MUTED, note);
                }
            }
        }
    }
}

fn center_banner(ui: &mut Ui, centers: &str) {
    let title = "WARNING    Center frequencies differ or are unknown";
    let note =
        "Equal baseband offsets may cover different RF signals. Delay and phase may be invalid.";
    Frame::new()
        .fill(Color32::from_rgb(67, 36, 25))
        .stroke(Stroke::new(1.5, GOLD))
        .corner_radius(8.)
        .inner_margin(10)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new(title).strong().size(16.).color(GOLD));
            ui.label(centers);
            ui.label(note);
        });
}

fn assessment(quality: &Quality) -> (&'static str, &'static str) {
    match quality {
        Quality::Unresolved => (
            "Unresolved",
            "Too few frequencies to distinguish delay from phase. Select a wider common signal.",
        ),
        Quality::Ambiguous => (
            "Ambiguous",
            "A rival reaches at least 90% of the peak. Several delays may fit.",
        ),
        Quality::Weak => (
            "Weak",
            "Peak below 6× RMS. Independent noise can produce a similar peak.",
        ),
        Quality::AtLimit => (
            "At limit",
            "The peak is at the search boundary. Increase Max delay to check for a stronger match.",
        ),
        Quality::LimitedOverlap => (
            "Short overlap",
            "Only a short segment overlaps at the peak. Select a longer interval to check this match.",
        ),
        Quality::Isolated => (
            "Isolated peak",
            "Peak ≥ 6× RMS. No rival in the search range reaches 90% of the peak.",
        ),
    }
}

fn axes(
    ui: &mut Ui,
    height: f32,
    y_labels: &[String],
    x_label: impl Fn(f64) -> String,
    correlation: bool,
) -> (Rect, eframe::egui::Response) {
    let sense = if correlation {
        Sense::click_and_drag()
    } else {
        Sense::hover()
    };
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), sense);
    let p = ui.painter_at(r);
    p.rect_filled(r, 8., DARK);
    let plot = Rect::from_min_max(
        r.min + vec2(54., 12.),
        r.max - vec2(16., if correlation { 39. } else { 24. }),
    );
    let font = FontId::monospace(11.);
    for (i, label) in y_labels.iter().enumerate() {
        let y = lerp(plot.y_range(), i as f32 / (y_labels.len() - 1) as f32);
        p.hline(plot.x_range(), y, Stroke::new(1., LINE));
        p.text(
            pos2(plot.left() - 7., y),
            Align2::RIGHT_CENTER,
            label,
            font.clone(),
            MUTED,
        );
    }
    let cols = if plot.width() < 550. { 2 } else { 4 };
    for i in 0..=cols {
        let u = i as f64 / cols as f64;
        let x = lerp(plot.x_range(), u as f32);
        p.vline(x, plot.y_range(), Stroke::new(1., LINE));
        let align = if i == 0 {
            Align2::LEFT_TOP
        } else if i == cols {
            Align2::RIGHT_TOP
        } else {
            Align2::CENTER_TOP
        };
        p.text(
            pos2(x, plot.bottom() + 5.),
            align,
            x_label(u),
            font.clone(),
            MUTED,
        );
    }
    (plot, response)
}

fn phase_title(ui: &mut Ui, title: &str) {
    ui.label(
        RichText::new(format!("{title}   /   BASEBAND FREQUENCY"))
            .size(11.)
            .color(MUTED),
    )
    .on_hover_text("Brighter points have larger summed cross-spectrum magnitude.");
}

// A residual plot uses the displayed fit as its origin. The gold line
// represents the remaining model Δφ − 2πf Δd, with f in cycles/sample.
fn phase_plot(
    ui: &mut Ui,
    phase: &Phase,
    band: Band,
    rate: f64,
    line: Option<(f64, f64)>,
    height: f32,
) {
    if line.is_none() {
        phase_title(ui, "ZERO-LAG PHASE");
    }
    let (plot, response) = axes(
        ui,
        height,
        &["180°".into(), "0°".into(), "−180°".into()],
        |u| {
            axis_units(
                (band.center + (u - 0.5) * band.width) * rate,
                "Hz",
                band.width * rate / 4.,
            )
        },
        false,
    );
    let p = ui.painter_at(plot.expand(3.));
    let angle_y = |a: f64| plot.center().y - a.to_degrees() as f32 / 360. * plot.height();
    let gold = Stroke::new(1., GOLD);
    if let Some((offset, delay)) = line {
        let mut last: Option<Pos2> = None;
        for i in 0..=256 {
            let u = i as f64 / 256.;
            let f = band.center + (u - 0.5) * band.width;
            let a = offset - std::f64::consts::TAU * f * delay;
            let point = pos2(
                lerp(plot.x_range(), u as f32),
                angle_y(a.sin().atan2(a.cos())),
            );
            if let Some(prev) = last
                && (prev.y - point.y).abs() < plot.height() * 0.5
            {
                p.line_segment([prev, point], gold);
            }
            last = Some(point);
        }
    } else if phase.magnitude > 1e-6 {
        p.hline(plot.x_range(), angle_y(phase.radians), gold);
    }
    let mouse = response.hover_pos().filter(|m| plot.contains(*m));
    let step = plot.width() / phase.groups.len() as f32;
    for (i, &[angle, weight]) in phase.groups.iter().enumerate() {
        if weight == 0. {
            continue;
        }
        let u = (i as f64 + 0.5) / phase.groups.len() as f64;
        let x = lerp(plot.x_range(), u as f32);
        let a = if line.is_some() {
            let delta = angle as f64 - phase.radians;
            delta.sin().atan2(delta.cos())
        } else {
            angle as f64
        };
        let point = pos2(x, angle_y(a));
        p.circle_filled(point, 2., ICE.gamma_multiply(weight.sqrt().clamp(0.15, 1.)));
        if mouse.is_some_and(|m| (m.x - x).abs() < step / 2.) {
            p.circle_filled(point, 3., PAPER);
            let hz = (band.center + (u - 0.5) * band.width) * rate;
            response.clone().on_hover_text_at_pointer(format!(
                "{}   ·   {:+.2}°",
                units(hz, "Hz"),
                a.to_degrees()
            ));
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn default_search_covers_ten_km_when_the_selection_allows_it() {
        assert_eq!(default_max_lag(1e6, 5000), 34);
        assert_eq!(default_max_lag(10e6, 5000), 334);
        assert_eq!(default_max_lag(10e6, 64), 63);
        assert_eq!(default_max_lag(8000., 64), 1);
    }

    #[test]
    fn calibration_switches_estimators_on_the_same_demo_results() {
        let session = sigmund_core::recording::Demo::Uca.generate();
        let ctx = Context::default();
        let mut scope = Scope::new(session.describe(), Backend::new(&ctx, false, None).unwrap());
        let marks = [20_000., 140_000.].map(|time| Mark { time, freq: 0. });
        let mut dialog = Dialog::new(&scope, marks);
        assert_eq!(dialog.query.max_lag, 334);
        // The result can arrive after switching back to TDoA.
        for (i, (delay, degrees, gain_db)) in [
            (1.25, 32., 0.35),
            (-0.625, -48., -0.60),
            (2.5, 105., 0.80),
            (-1.75, -76., -0.25),
        ]
        .into_iter()
        .enumerate()
        {
            let query = DelayRequest {
                target: i + 1,
                max_lag: dialog.calibration_limit,
                ..dialog.query
            };
            dialog.pending = Some((i, Method::Calibration));
            dialog.receive(Some(Ok(session.analyze(Job::Calibration(query)).unwrap())));
            let row = &dialog.rows[i];
            let d = row.results[Method::Calibration as usize]
                .as_ref()
                .unwrap()
                .as_ref()
                .unwrap();
            for estimator in [Estimator::Correlation, Estimator::Regression] {
                let view = row.view(Method::Calibration, estimator).unwrap();
                let (samples, phase) = view.fit(d).unwrap();
                assert!((samples - delay).abs() < 0.001);
                assert!((phase.radians.to_degrees() - degrees).abs() < 0.02);
                assert!((view.data.gain_db - gain_db).abs() < 0.005);
            }
        }
        let mut frame = |dialog: &mut Dialog, events, label: &str| {
            let output = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(970., 720.))),
                    events,
                    ..Default::default()
                },
                |ui| dialog.results(ui, &mut scope),
            );
            let pos = output.shapes.iter().find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == label => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            });
            output.drop_without_applying_deltas();
            pos
        };
        let mut click = |dialog: &mut Dialog, label: &str| {
            let pos = frame(dialog, vec![], label).expect(label);
            for pressed in [true, false] {
                frame(
                    dialog,
                    vec![
                        Event::PointerMoved(pos),
                        Event::PointerButton {
                            pos,
                            pressed,
                            button: PointerButton::Primary,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                    label,
                );
            }
        };
        click(&mut dialog, "Calibration");
        assert_eq!(dialog.draft_limit, 32);
        assert!(dialog.estimator == Estimator::Correlation);
        click(&mut dialog, "Phase regression");
        assert!(dialog.estimator == Estimator::Regression);
        click(&mut dialog, "Establish calibration");
        click(&mut dialog, "Inspect");
        click(&mut dialog, "Inspect");
        click(&mut dialog, "Replace");
        click(&mut dialog, "Corrected IQ");
        assert!(dialog.rows.iter().all(|r| r.calibration.is_none()));
        let pair = DelayRequest {
            reference: 4,
            target: 2,
            ..dialog.query
        };
        let Job::CalibrationResidual(_, [a, b]) = dialog.direction.calibration_job(pair) else {
            panic!()
        };
        assert!((a.samples + 1.75).abs() < 0.001 && (b.samples + 0.625).abs() < 0.001);
        click(&mut dialog, "Already calibrated");
        assert!(matches!(
            dialog.direction.calibration_job(pair),
            Job::Calibration(_)
        ));
        click(&mut dialog, "Already calibrated");
        click(&mut dialog, "Corrected IQ");
        click(&mut dialog, "Original IQ");
        // Restore a result for the plot's controls.
        let query = DelayRequest {
            target: 1,
            max_lag: dialog.calibration_limit,
            ..dialog.query
        };
        dialog.pending = Some((0, Method::Calibration));
        dialog.receive(Some(Ok(session.analyze(Job::Calibration(query)).unwrap())));
        click(&mut dialog, "Coarse");
        assert!(dialog.coarse);
        click(&mut dialog, "TDoA");
        assert_eq!(dialog.draft_limit, 334);
        click(&mut dialog, "DF / Array");
        click(&mut dialog, "Apply calibration");
        direction::test_saved_profile(&ctx, &mut scope, &session);
    }

    #[test]
    fn visible_channels_and_selected_band_are_independent_of_trace_mode() {
        let info = demo_recording();
        let backend = Backend::new(&Context::default(), false, None).unwrap();
        let mut scope = Scope::new(info, backend);
        scope.visible = vec![0, 2, 3];
        scope.active = 2;
        scope.info.channels[1].captures[0].freq = None;
        let marks = [
            Mark {
                time: 9000.2,
                freq: 0.25,
            },
            Mark {
                time: 500.7,
                freq: 0.125,
            },
        ];
        scope.selection = Some(marks);
        let mut dialog = Dialog::new(&scope, marks);
        assert!(dialog.warning.is_none());
        assert_eq!(dialog.query.reference, 2);
        assert_eq!((dialog.query.start, dialog.query.end), (500, 9001));
        assert_eq!(
            dialog.query.band,
            Band {
                center: 0.1875,
                width: 0.125
            }
        );
        assert_eq!(
            dialog.rows.iter().map(|r| r.channel).collect::<Vec<_>>(),
            [0, 3]
        );
        scope.info.channels[3].captures[0].freq = None;
        assert!(
            center_warning(&scope, 500, 9001)
                .unwrap()
                .contains("Unknown")
        );
        scope.info.channels[3].captures[0].freq = Some(915000001.);
        assert!(
            center_warning(&scope, 500, 9001)
                .unwrap()
                .contains("915.000001")
        );
        dialog.pending = Some((0, Method::Global));
        dialog.normalization = Method::Overlap;
        dialog.receive(Some(Err("earlier global result".into())));
        assert!(dialog.rows[0].results[Method::Global as usize].is_some());
        assert!(dialog.rows[0].results[Method::Overlap as usize].is_none());
        dialog.mode = Mode::Direction;
        assert!(dialog.active_method() == Method::Global);
        dialog.mode = Mode::Calibration;
        assert!(dialog.active_method() == Method::Calibration);
        assert_eq!(dialog.limit(dialog.active_method()), 32);
        dialog.draft_limit = 12;
        dialog.apply_limit(&mut scope);
        assert_eq!(dialog.calibration_limit, 12);
        assert!(dialog.rows[0].results[Method::Global as usize].is_some());
        dialog.mode = Mode::Tdoa;
        assert!(dialog.active_method() == Method::Overlap);
        scope.info.s3 = true;
        dialog.query.end = MAX_SAMPLES;
        dialog.reset(&scope, 0);
        assert!(dialog.transfer.iter().all(Option::is_some));
        assert_eq!(dialog.rows[0].channel, 2);
    }
}
