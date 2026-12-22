//! Read-only pair comparisons. Only one pair is in flight at a time.
mod table;
mod xcorr;
use super::*;
use sigmund_core::delay::{
    Delay, DelayRequest, MAX_SAMPLES, MIN_OVERLAP, MIN_SAMPLES, Phase, Quality,
};

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Tdoa,
    Calibration,
    Synced,
}

#[derive(Clone, Copy, PartialEq)]
enum Normalization {
    Global,
    Overlap,
}

// Free-space approximation for propagation in air.
const SPEED_OF_LIGHT_M_S: f64 = 299_792_458.;
const DEFAULT_PATH_M: f64 = 10_000.;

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
    results: [Option<Result<Delay, String>>; 2],
}

pub(super) struct Dialog {
    query: DelayRequest,
    rows: Vec<Row>,
    pending: Option<(usize, Normalization)>,
    focus: usize,
    warning: Option<String>,
    transfer: [Option<u64>; 2],
    normalization: Normalization,
    mode: Mode,
    size: Option<Vec2>,
    draft_limit: usize,
    plot: xcorr::Plot,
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
            transfer: [None; 2],
            normalization: Normalization::Global,
            mode: Mode::Tdoa,
            size: None,
            draft_limit: max_lag,
            plot: Default::default(),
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
                results: [None, None],
            })
            .collect();
        self.focus = 0;
        self.plot = Default::default();
        let info = &scope.info;
        let frames = self.query.end - self.query.start;
        let bytes = self
            .rows
            .iter()
            .map(|r| {
                let a = &info.channels[reference];
                let b = &info.channels[r.channel];
                // Different inputs can share a basename. Count both until we
                // can prove the lanes share an interleaved frame.
                let stride = a.frame_size + b.frame_size;
                frames.saturating_mul(stride as u64)
            })
            .fold(0u64, u64::saturating_add);
        self.transfer = [(info.s3 && bytes > 64 * 1024 * 1024).then_some(bytes); 2];
    }

    fn active_normalization(&self) -> Normalization {
        if self.mode == Mode::Tdoa {
            self.normalization
        } else {
            Normalization::Global
        }
    }

    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }

    pub fn request(&mut self, backend: &mut Backend, key: &str) {
        let norm = self.active_normalization();
        if self.query.max_lag != self.draft_limit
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
        self.query.target = row.channel;
        match backend.request(Request::Analyze {
            key: key.into(),
            job: match norm {
                Normalization::Global => Job::Delay(self.query),
                Normalization::Overlap => Job::DelayOverlap(self.query),
            },
        }) {
            Ok(()) => self.pending = Some((i, norm)),
            Err(e) => row.results[norm as usize] = Some(Err(e)),
        }
    }

    pub fn receive(&mut self, reply: Option<sigmund_core::analysis::Response>) {
        let Some((i, norm)) = self.pending.take() else {
            return;
        };
        let margin = if norm == Normalization::Overlap {
            MIN_OVERLAP
        } else {
            1
        };
        let radius = self
            .query
            .max_lag
            .min((self.query.end - self.query.start) as usize - margin);
        self.rows[i].results[norm as usize] = reply.map(|r| match r {
            Ok(Reply::Delay(d))
                if d.samples.is_finite()
                    && d.aligned.magnitude.is_finite()
                    && d.samples.abs() <= radius as f64
                    && d.curve.len() == 4 * radius + 1
                    && !d.aligned.groups.is_empty()
                    && !d.synced.groups.is_empty() =>
            {
                Ok(d)
            }
            Ok(_) => Err("Invalid delay response".into()),
            Err(e) => Err(e),
        });
    }

    pub fn show(&mut self, ctx: &Context, scope: &mut Scope) -> bool {
        let n = self.query.end - self.query.start;
        let valid = (MIN_SAMPLES..=MAX_SAMPLES).contains(&n);
        let mut height = 602. + self.rows.len() as f32 * 30.;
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
                    let height = ui.available_height().max(70.);
                    ScrollArea::vertical().max_height(height).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        if let Some(centers) = &self.warning {
                            center_banner(ui, centers);
                        }
                        if !scope.info.warning.is_empty() {
                            ui.colored_label(GOLD, &scope.info.warning);
                        }
                        self.results(ui, scope);
                    });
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
                controls::segment(ui, &mut self.normalization, Normalization::Global, "Global")
                    .on_hover_text("Use the full A–B energy at every lag. A good choice for complete bursts.");
                controls::segment(ui, &mut self.normalization, Normalization::Overlap, "Overlap")
                    .on_hover_text("Use only the energy of the overlapping samples at each lag. Short matches can score high.");
                if ui.available_size_before_wrap().x < 485. {
                    ui.end_row();
                } else {
                    ui.separator();
                }
            }
            let overlap = self.active_normalization() == Normalization::Overlap;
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
        if self.draft_limit != self.query.max_lag && !ui.input(|i| i.pointer.any_down()) {
            if self.pending.take().is_some() {
                scope.backend.cancel();
            }
            self.query.max_lag = self.draft_limit;
            let focus = self.focus;
            self.reset(scope, self.query.reference);
            self.focus = focus;
            ui.ctx().request_repaint();
        }
    }

    fn results(&mut self, ui: &mut Ui, scope: &mut Scope) {
        let rate = scope.info.rate;
        let previous = (self.mode, self.normalization, self.focus);
        ui.horizontal_wrapped(|ui| {
            controls::segment(ui, &mut self.mode, Mode::Tdoa, "TDoA");
            controls::segment(ui, &mut self.mode, Mode::Calibration, "Calibration");
            controls::segment(ui, &mut self.mode, Mode::Synced, "Synced phase")
                .on_hover_text("Measure phase at zero lag on already synchronized channels.");
        });
        if self.mode != Mode::Synced {
            self.delay_control(ui, scope);
        }
        let norm = self.active_normalization();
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
        let synced = self.mode == Mode::Synced;
        table::show(ui, scope, &self.rows, &mut self.focus, norm, synced);
        if previous != (self.mode, self.normalization, self.focus) {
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
            Some(Ok(d)) if synced => {
                if d.synced.magnitude < 0.1 {
                    ui.colored_label(GOLD, "Low zero-lag correlation. Phase may be unstable or cancel across the band.");
                }
                let height = (ui.available_height() - 58.).max(210.);
                if ui.available_width() > 575. {
                    ui.horizontal_top(|ui| {
                        phasors(ui, &self.rows, self.focus);
                        ui.vertical(|ui| {
                            phase_plot(ui, &d.synced, self.query.band, rate, false, height)
                        });
                    });
                } else {
                    phase_plot(ui, &d.synced, self.query.band, rate, false, height);
                }
                let note = "Residual delay adds a phase slope. A single tone cannot verify synchronization.";
                ui.colored_label(MUTED, note);
            }
            Some(Ok(d)) => {
                if d.quality != Quality::Isolated {
                    ui.colored_label(GOLD, assessment(&d.quality).1);
                }
                let zoom = self.mode == Mode::Calibration;
                let n = self.query.end - self.query.start;
                let height = (ui.available_height() - 64.).max(158.);
                let plot_height = if zoom {
                    (height * 0.54).max(124.)
                } else {
                    height
                };
                self.plot
                    .show(ui, d, rate, zoom, self.query.band.width, plot_height);
                if zoom {
                    phase_plot(
                        ui,
                        &d.aligned,
                        self.query.band,
                        rate,
                        true,
                        (height - plot_height - 20.).max(107.),
                    );
                    let note =
                        "Residuals should cluster near 0°. A slope suggests remaining delay.";
                    ui.colored_label(MUTED, note);
                } else if norm == Normalization::Overlap {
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

fn phasors(ui: &mut Ui, rows: &[Row], focus: usize) {
    let (r, response) = ui.allocate_exact_size(Vec2::splat(270.), Sense::hover());
    response.on_hover_text("Length shows correlation magnitude. The reference points right. Positive angles run counterclockwise.");
    let p = ui.painter_at(r);
    p.rect_filled(r, 8., DARK);
    let origin = r.center();
    let radius = 98.;
    let grid = Stroke::new(1., LINE);
    for scale in [0.5, 1.] {
        p.circle_stroke(origin, radius * scale, grid);
    }
    for (i, label) in ["0°", "+90°", "180°", "−90°"].into_iter().enumerate() {
        let dir = Vec2::angled(-std::f32::consts::FRAC_PI_2 * i as f32);
        let point = origin + dir * radius;
        p.line_segment([origin, point], grid);
        p.text(
            point + dir * 19.,
            Align2::CENTER_CENTER,
            label,
            FontId::monospace(11.),
            MUTED,
        );
    }
    p.arrow(origin, vec2(radius, 0.), Stroke::new(1.5, GOLD));
    for i in (0..rows.len()).filter(|&i| i != focus).chain([focus]) {
        if let Some(Ok(d)) = &rows[i].results[Normalization::Global as usize] {
            let tip = origin
                + Vec2::angled(-d.synced.radians as f32) * (d.synced.magnitude as f32 * radius);
            let color = if i == focus { ICE } else { MUTED };
            p.line_segment(
                [origin, tip],
                Stroke::new(if i == focus { 2.5 } else { 1. }, color),
            );
            p.circle_filled(tip, 3.5, color);
        }
    }
}

fn phase_plot(ui: &mut Ui, phase: &Phase, band: Band, rate: f64, residual: bool, height: f32) {
    let title = if residual {
        "PHASE RESIDUAL"
    } else {
        "ZERO-LAG PHASE"
    };
    ui.label(
        RichText::new(format!("{title}   /   BASEBAND FREQUENCY"))
            .size(11.)
            .color(MUTED),
    )
    .on_hover_text("Brighter points have larger summed cross-spectrum magnitude.");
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
    let baseline = if residual { 0. } else { phase.radians };
    if phase.magnitude > 1e-6 {
        p.hline(plot.x_range(), angle_y(baseline), Stroke::new(1., GOLD));
    }
    let mouse = response.hover_pos().filter(|m| plot.contains(*m));
    let step = plot.width() / phase.groups.len() as f32;
    for (i, &[angle, weight]) in phase.groups.iter().enumerate() {
        if weight == 0. {
            continue;
        }
        let u = (i as f64 + 0.5) / phase.groups.len() as f64;
        let x = lerp(plot.x_range(), u as f32);
        let a = if residual {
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
    fn visible_channels_and_selected_band_are_independent_of_trace_mode() {
        let info = sigmund_core::recording::Session::demo().describe();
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
        dialog.pending = Some((0, Normalization::Global));
        dialog.normalization = Normalization::Overlap;
        dialog.receive(Some(Err("earlier global result".into())));
        assert!(dialog.rows[0].results[Normalization::Global as usize].is_some());
        assert!(dialog.rows[0].results[Normalization::Overlap as usize].is_none());
        for mode in [Mode::Calibration, Mode::Synced] {
            dialog.mode = mode;
            assert!(dialog.active_normalization() == Normalization::Global);
        }
        dialog.mode = Mode::Tdoa;
        assert!(dialog.active_normalization() == Normalization::Overlap);
        scope.info.s3 = true;
        dialog.query.end = MAX_SAMPLES;
        dialog.reset(&scope, 0);
        assert!(dialog.transfer.iter().all(Option::is_some));
        assert_eq!(dialog.rows[0].channel, 2);
    }
}
