//! Geometry and saved receiver corrections live for one recording. A panel
//! owns the matrices for one selection and reuses them as the user explores.
mod geometry;
mod matrix;
mod plots;
use super::*;
use geometry::Geometry;
use sigmund_core::df::{self, Array, Modes, Offset, Scan, Selection};

#[derive(Clone, Copy, PartialEq)]
enum View {
    Music,
    Phasors,
    Phase,
    Correlation,
}

impl View {
    fn selector(&mut self, ui: &mut Ui) {
        for (view, label, hint) in [
            (
                Self::Music,
                "MUSIC",
                "Scan horizontal bearings using the array geometry.",
            ),
            (
                Self::Phasors,
                "Phasors",
                "Compare zero-lag phase and correlation against the reference.",
            ),
            (
                Self::Phase,
                "Phase vs. frequency",
                "Check for residual delay or frequency-dependent phase.",
            ),
            (
                Self::Correlation,
                "Correlation matrix",
                "Inspect all channel pairs at zero lag.",
            ),
        ] {
            controls::segment(ui, self, view, label).on_hover_text(hint);
        }
    }
}

pub(crate) struct Setup {
    view: View,
    matrix: matrix::Display,
    geometry: Geometry,
    calibration: Option<Profile>,
    enabled: bool,
    sources: usize,
}

struct Profile {
    center: f64,
    band: Band,
    offsets: Vec<Option<Offset>>,
    label: String,
}

impl Setup {
    pub(crate) fn new(info: &Recording) -> Self {
        let geometry = Geometry::new(info);
        Self {
            view: if geometry.specified() {
                View::Music
            } else {
                View::Correlation
            },
            geometry,
            matrix: matrix::Display::Complex,
            calibration: None,
            enabled: true,
            sources: 1,
        }
    }
}

impl Dialog {
    fn profile(&self, scope: &Scope) -> Result<Profile, &'static str> {
        let q = self.query;
        if self.warning.is_some() {
            return Err("Calibration needs one known center frequency across all channels.");
        }
        let center = selection::channel_center(&scope.info.channels[q.reference], q.start, q.end)?;
        let mut offsets = vec![None; scope.info.channels.len()];
        offsets[q.reference] = Some(Offset::default());
        for row in &self.rows {
            let d = row.results[Method::Calibration as usize]
                .as_ref()
                .and_then(|r| r.as_ref().ok())
                .ok_or("Wait for all calibration measurements.")?;
            if d.quality != Quality::Isolated {
                return Err(
                    "Use broadband calibration noise with an isolated peak for every target.",
                );
            }
            let view = row
                .view(Method::Calibration, self.estimator)
                .ok_or("Missing receiver calibration.")?;
            let (samples, phase) = view
                .fit(d)
                .ok_or("The estimator must resolve every target.")?;
            offsets[row.channel] = Some(Offset {
                samples,
                radians: phase.radians as f32,
                gain_db: view.data.gain_db as f32,
            });
        }
        let label = format!(
            "{} · {}–{} · {}",
            scope.channel_label(q.reference),
            units(q.start as f64 / scope.info.rate, "s"),
            units(q.end as f64 / scope.info.rate, "s"),
            if self.estimator == Estimator::Correlation {
                "Correlation"
            } else {
                "Regression"
            }
        );
        Ok(Profile {
            center,
            band: q.band,
            offsets,
            label,
        })
    }

    pub(super) fn calibration_controls(&mut self, ui: &mut Ui, scope: &mut Scope) {
        let ready = self.profile(scope);
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            let label = if scope.direction.calibration.is_some() { "Replace DF calibration" } else { "Use for DF" };
            if ui
                .add_enabled(ready.is_ok(), Button::new(label))
                .on_disabled_hover_text(ready.as_ref().err().copied().unwrap_or_default())
                .on_hover_text("Save receiver offsets for all DF / Array plots on this recording. Use a common injection. Calibrating on an emitter can erase its spatial phase.")
                .clicked()
            {
                scope.direction.calibration = ready.ok();
                scope.direction.enabled = true;
                changed = true;
            }
            if let Some(cal) = &scope.direction.calibration {
                ui.colored_label(ICE, format!("Saved for DF   {}", cal.label));
                if ui.small_button("Clear").clicked() {
                    scope.direction.calibration = None;
                    changed = true;
                }
            }
        });
        if changed {
            if self.direction.pending {
                scope.backend.cancel();
            }
            self.direction = Panel::new(scope, self.query.start, self.query.end, self.query.band);
        }
    }
}

struct Results {
    raw: Modes,
    corrected: Option<Modes>,
}

struct BearingPlot {
    scan: Scan,
    points: Option<Vec<[f64; 2]>>,
}

pub(super) struct Panel {
    channels: Vec<usize>,
    selection: Selection,
    center: Option<f64>,
    transfer: Option<u64>,
    pub(super) pending: bool,
    results: Option<Result<Results, String>>,
    focus: usize,
    target: usize,
    scan: Option<Result<BearingPlot, String>>,
    show_setup: bool,
}

impl Panel {
    pub(super) fn new(scope: &Scope, start: u64, end: u64, band: Band) -> Self {
        let mut channels = scope.visible.clone();
        channels.sort_unstable();
        let mask = channels.iter().fold(0u64, |mask, &ch| mask | (1u64 << ch));
        let center = selection::channel_center(&scope.info.channels[channels[0]], start, end)
            .ok()
            .filter(|&hz| {
                channels.iter().all(|&i| {
                    selection::channel_center(&scope.info.channels[i], start, end) == Ok(hz)
                })
            });
        let offsets = scope.direction.calibration.as_ref().and_then(|profile| {
            if Some(profile.center) != center
                || (profile.band.center - band.center).abs() + band.width * 0.5
                    > profile.band.width * 0.5 + 1e-12
            {
                return None;
            }
            let mut a = [Offset::default(); df::MAX_CHANNELS];
            for (i, &ch) in channels.iter().enumerate() {
                a[i] = profile.offsets[ch]?;
            }
            Some(a)
        });
        let bytes = channels
            .iter()
            .map(|&i| scope.info.channels[i].frame_size as u64)
            .sum::<u64>()
            .saturating_mul(end - start);
        Self {
            channels,
            selection: Selection {
                start,
                end,
                band,
                mask,
                offsets,
            },
            center,
            transfer: (scope.info.s3 && bytes > 64 * 1024 * 1024).then_some(bytes),
            pending: false,
            results: None,
            focus: 0,
            target: 0,
            scan: None,
            show_setup: false,
        }
    }

    pub(super) fn request(&mut self, backend: &mut Backend, key: &str) {
        if self.results.is_some() || self.pending || self.transfer.is_some() {
            return;
        }
        match backend.request(Request::Analyze {
            key: key.into(),
            job: Job::Direction(self.selection),
        }) {
            Ok(()) => self.pending = true,
            Err(e) => self.results = Some(Err(e)),
        }
    }

    pub(super) fn receive(&mut self, reply: Option<sigmund_core::analysis::Response>) {
        self.pending = false;
        let n = self.channels.len();
        self.results = reply.map(|r| {
            let Reply::Direction(m) = r? else {
                return Err("Invalid DF response".into());
            };
            if m.corrected.is_some() != self.selection.offsets.is_some() {
                return Err("Missing DF calibration data".into());
            }
            let raw = m.raw.modes(n).map_err(|e| e.to_string())?;
            let corrected = m
                .corrected
                .map(|c| c.modes(n))
                .transpose()
                .map_err(|e| e.to_string())?;
            Ok(Results { raw, corrected })
        });
        self.scan = None;
    }

    pub(super) fn show(&mut self, ui: &mut Ui, scope: &mut Scope, reference: usize) {
        let labels: Vec<_> = self
            .channels
            .iter()
            .map(|&ch| scope.channel_label(ch))
            .collect();
        let reference = self
            .channels
            .iter()
            .position(|&ch| ch == reference)
            .unwrap();
        let n = labels.len();
        let rate = scope.info.rate;
        let band = self.selection.band;
        let hz = self
            .center
            .map(|c| c + band.center * rate)
            .filter(|&hz| hz > 0.);
        let config = &mut scope.direction;
        config.sources = config.sources.clamp(1, n - 1);
        let mut changed = false;
        if self.target == reference {
            self.target = usize::from(reference == 0);
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 5.;
            ui.spacing_mut().button_padding.x = 8.;
            config.view.selector(ui);
            ui.separator();
            if let Some(cal) = &config.calibration
                && self.selection.offsets.is_some()
            {
                changed |= ui.checkbox(&mut config.enabled, "Calibrated").on_hover_text(format!("Remove measured receiver delay, phase and gain in all four array plots.\n{}", cal.label)).changed();
            } else {
                ui.colored_label(MUTED, "Original IQ").on_hover_text("Measure common noise in Calibration and choose Use for DF.");
            }
            if let Some(hz) = hz {
                ui.colored_label(ICE, axis_units(hz, "Hz", 1.));
            }
        });
        let music = config.view == View::Music;
        let pair = matches!(config.view, View::Phasors | View::Phase);
        if music {
            ui.horizontal_wrapped(|ui| {
                changed |= config.geometry.selector(ui, &mut self.show_setup);
                ui.separator();
                let hint = "Number of independent signal modes. Look for a drop in eigenvalues after this many modes. Reserve at least one noise mode.";
                ui.label("Sources").on_hover_text(hint);
                changed |= ui.add(DragValue::new(&mut config.sources).range(1..=n - 1)).on_hover_text(hint).changed();
            });
            if self.show_setup {
                changed |= config.geometry.edit(ui, &labels, &self.channels, hz);
            }
        } else if pair {
            ui.horizontal_wrapped(|ui| {
                ui.label("Target");
                for (i, name) in labels.iter().enumerate() {
                    if i != reference {
                        ui.selectable_value(&mut self.target, i, name);
                    }
                }
                ui.colored_label(MUTED, format!("relative to {}", labels[reference]));
            });
        }
        if changed {
            self.scan = None;
        }
        if config.calibration.is_some() && self.selection.offsets.is_none() {
            ui.colored_label(GOLD, "Stored calibration does not cover these channels, tuning or band. Showing original IQ.");
        } else if music && (self.selection.offsets.is_none() || !config.enabled) {
            ui.colored_label(GOLD, "No receiver correction applied. Use phase-coherent, calibrated channels for bearings.");
        }
        if let Some(bytes) = self.transfer {
            ui.horizontal(|ui| {
                ui.label(format!(
                    "Estimated S3 read   up to {:.1} MiB",
                    bytes as f64 / 1048576.
                ));
                if ui.button("Run analysis").clicked() {
                    self.transfer = None;
                }
            });
            return;
        }
        let m = match &self.results {
            None => {
                ui.spinner();
                return;
            }
            Some(Err(e)) => {
                ui.colored_label(GOLD, e);
                if ui.button("Retry").clicked() {
                    self.results = None;
                }
                return;
            }
            Some(Ok(r)) if config.enabled => r.corrected.as_ref().unwrap_or(&r.raw),
            Some(Ok(r)) => &r.raw,
        };
        let sources = config.sources;
        let k = sources - 1;
        let gap = 10. * (m.power[k].max(1e-15) / m.power[sources].max(1e-15)).log10();
        if music && gap < 3. {
            ui.colored_label(GOLD, "Small eigenvalue gap at the chosen source count. The signal subspace may be unstable.");
        }
        if band.width * ((self.selection.end - self.selection.start) as f64) < n as f64 {
            ui.colored_label(GOLD, "Small time-bandwidth product. Select a longer interval to stabilize the spatial modes.");
        }
        if music && self.scan.is_none() {
            self.scan = config.geometry.response(&self.channels, hz).map(|array| {
                let array = array?;
                let scan = m
                    .music(&array, hz.ok_or("Unknown RF center")?, sources)
                    .map_err(|e| e.to_string())?;
                let points = match array {
                    Array::Positions(p) => Some(p),
                    Array::Responses(_) => None,
                };
                Ok(BearingPlot { scan, points })
            });
        }
        let layout = match self.scan.as_ref().filter(|_| music) {
            Some(Ok(view)) => {
                if let (Some(points), Some(frequency)) = (&view.points, hz) {
                    geometry::warnings(ui, points, frequency, band.width * rate);
                }
                Some(view)
            }
            Some(Err(e)) => {
                ui.colored_label(GOLD, e);
                None
            }
            None => {
                if music {
                    ui.colored_label(
                        MUTED,
                        "Choose an array geometry to scan azimuth. Showing channel correlations.",
                    );
                }
                None
            }
        };
        let target = self.target;
        if pair && m.correlation(target, reference).norm() < 0.1 {
            ui.colored_label(
                GOLD,
                "Low zero-lag correlation. Phase may be unstable or cancel across the band.",
            );
        }
        let diagnostics = |ui: &mut Ui, focus: &mut usize| {
            plots::modes(ui, m, sources, focus, gap);
            plots::channels(ui, m, &labels, reference, *focus);
        };
        let mut plot = |ui: &mut Ui| match (config.view, layout) {
            (View::Music, Some(view)) => {
                plots::scan(ui, &view.scan, sources);
                if let Some(points) = &view.points {
                    plots::geometry(ui, points, &labels);
                }
            }
            (View::Phasors, _) => plots::phasors(ui, m, &labels, reference, target),
            (View::Phase, _) => {
                let phase = m.phase(target, reference).expect("distinct visible pair");
                controls::inset().inner_margin(9).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    plots::pair_readout(ui, m, &labels, reference, target);
                    phase_plot(ui, &phase, band, rate, None, 340.);
                    ui.colored_label(MUTED, "A residual delay produces a phase slope. A single tone cannot verify synchronization.");
                });
            }
            (View::Correlation | View::Music, _) => config.matrix.show(ui, m, &labels),
        };
        if ui.available_width() > 745. {
            ui.columns(2, |cols| {
                plot(&mut cols[0]);
                diagnostics(&mut cols[1], &mut self.focus);
            });
        } else {
            plot(ui);
            diagnostics(ui, &mut self.focus);
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
pub(super) fn test_saved_profile(
    ctx: &Context,
    scope: &mut Scope,
    session: &sigmund_core::recording::Session,
) {
    let marks = [
        Mark {
            time: 710_000.,
            freq: 0.071,
        },
        Mark {
            time: 770_000.,
            freq: 0.089,
        },
    ];
    scope.selection = Some(marks);
    let mut dialog = Dialog::new(scope, marks);
    dialog.mode = Mode::Direction;
    scope.direction.sources = 2;
    let q = dialog.direction.selection;
    assert!(q.offsets.is_some());
    dialog.direction.pending = true;
    dialog.receive(Some(Ok(session.analyze(Job::Direction(q)).unwrap())));
    controls::theme(ctx);
    for size in [vec2(970., 720.), vec2(455., 1200.)] {
        let output = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                ..Default::default()
            },
            |ui| dialog.results(ui, scope),
        );
        for label in ["145.0°", "270.0°", "SPATIAL MODES", "λ5"] {
            assert!(
                output
                    .shapes
                    .iter()
                    .any(|s| matches!(&s.shape,Shape::Text(t) if t.galley.text()==label)),
                "{label}"
            );
        }
        // Also catch long stroke joins at very sharp peaks.
        for prim in ctx.tessellate(output.shapes.clone(), 1.) {
            if let eframe::egui::epaint::Primitive::Mesh(mesh) = prim.primitive {
                assert!(
                    mesh.vertices
                        .iter()
                        .filter(|v| v.color == ICE)
                        .all(|v| v.pos.x >= -2. && v.pos.x <= size.x + 2.)
                );
            }
        }
        output.drop_without_applying_deltas();
    }
    for (view, heading) in [
        (View::Phasors, "PHASORS    /    ZERO LAG"),
        (View::Phase, "ZERO-LAG PHASE   /   BASEBAND FREQUENCY"),
        (View::Correlation, "ZERO-LAG CORRELATION"),
    ] {
        scope.direction.view = view;
        for enabled in [false, true] {
            scope.direction.enabled = enabled;
            let output = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(970., 720.))),
                    ..Default::default()
                },
                |ui| dialog.results(ui, scope),
            );
            assert!(
                output
                    .shapes
                    .iter()
                    .any(|s| matches!(&s.shape,Shape::Text(t) if t.galley.text()==heading))
            );
            output.drop_without_applying_deltas();
        }
    }
    scope.visible = vec![4, 0, 2];
    let subset = Panel::new(scope, q.start, q.end, q.band);
    assert_eq!(subset.selection.mask, 0b10101);
    assert_eq!(subset.selection.offsets.unwrap()[2], q.offsets.unwrap()[4]);
    scope.info.channels[2].captures[0].freq = None;
    let unknown = Panel::new(scope, q.start, q.end, q.band);
    assert!(unknown.center.is_none() && unknown.selection.offsets.is_none());
}
