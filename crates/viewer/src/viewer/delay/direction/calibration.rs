//! One optional calibration per open recording. Measurements on corrected IQ
//! are residuals only and can never become a new receiver profile.
use super::*;

pub(super) struct Profile {
    reference: usize,
    center: f64,
    band: Band,
    offsets: Vec<Option<Offset>>,
    pub(super) label: String,
}

impl Profile {
    pub(super) fn for_selection(
        &self,
        channels: &[usize],
        center: Option<f64>,
        band: Band,
    ) -> Result<[Offset; df::MAX_CHANNELS], &'static str> {
        if Some(self.center) != center {
            return Err("Center frequency differs or is unknown.");
        }
        if (self.band.center - band.center).abs() + band.width * 0.5 > self.band.width * 0.5 + 1e-12
        {
            return Err("Selection extends beyond the calibrated band.");
        }
        let mut offsets = [Offset::default(); df::MAX_CHANNELS];
        for (i, &ch) in channels.iter().enumerate() {
            offsets[i] =
                self.offsets[ch].ok_or("Some visible channels were outside the calibration.")?;
        }
        Ok(offsets)
    }

    fn inspect(&self, ui: &mut Ui, scope: &Scope) {
        let rf = |edge: f64| axis_units(self.center + edge * scope.info.rate, "Hz", 1.);
        controls::inset().inner_margin(9).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(ICE, "SAVED RECEIVER OFFSETS");
                ui.label(&self.label);
                ui.separator();
                ui.label(format!("Center {}  ·  {} to {}", rf(0.),
                    rf(self.band.center - self.band.width / 2.), rf(self.band.center + self.band.width / 2.)));
            });
            ui.spacing_mut().interact_size.y = 18.;
            Grid::new("saved_receiver_offsets").spacing(vec2(18., 3.)).show(ui, |ui| {
                for (title, hint) in [
                    ("CHANNEL", "Physical channel at calibration time. Hidden channels keep their offsets."),
                    ("SAMPLES", "Positive means the receiver arrived later than the saved reference."),
                    ("PHASE", "Receiver phase relative to the saved reference at the recording center."),
                    ("GAIN", "RMS level relative to the saved reference over the calibrated band."),
                ] {
                    ui.colored_label(MUTED, title).on_hover_text(hint);
                }
                ui.end_row();
                for (ch, offset) in self.offsets.iter().enumerate() {
                    let Some(offset) = offset else {continue};
                    let label = scope.channel_label(ch);
                    if ch == self.reference {
                        ui.colored_label(GOLD, format!("{label} · Ref"));
                    } else {
                        ui.label(label);
                    }
                    ui.monospace(format!("{:+.5}", offset.samples));
                    ui.monospace(format!("{:+.3}°", offset.radians.to_degrees()));
                    ui.monospace(format!("{:+.3} dB", offset.gain_db));
                    ui.end_row();
                }
            });
        });
    }
}

impl Panel {
    pub(in super::super) fn calibration_job(&self, q: DelayRequest) -> Job {
        if !self.residuals {
            return Job::Calibration(q);
        }
        let offsets = self
            .selection
            .offsets
            .as_ref()
            .expect("corrected IQ requires a matching profile");
        let offset = |ch| offsets[self.channels.binary_search(&ch).expect("visible channel")];
        Job::CalibrationResidual(q, [offset(q.reference), offset(q.target)])
    }
}

impl Dialog {
    fn profile(&self, scope: &Scope) -> Result<Profile, &'static str> {
        if self.direction.residuals {
            return Err("Select Original IQ to replace the saved calibration.");
        }
        if scope.direction.external {
            return Err("This recording is marked as already calibrated.");
        }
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
            reference: q.reference,
            center,
            band: q.band,
            offsets,
            label,
        })
    }

    pub(in super::super) fn calibration_controls(&mut self, ui: &mut Ui, scope: &mut Scope) {
        let previous = self.direction.residuals;
        let mut rebuild = false;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().button_padding.x = 8.;
            if self.direction.selection.offsets.is_some() {
                ui.label("Measure");
                controls::segment(ui, &mut self.direction.residuals, false, "Original IQ")
                    .on_hover_text("Estimate receiver offsets on the recorded samples.");
                controls::segment(ui, &mut self.direction.residuals, true, "Corrected IQ")
                    .on_hover_text("Measure remaining delay, phase and gain after applying saved offsets. This leaves the saved calibration unchanged.");
                ui.separator();
            }
            let saved = scope.direction.calibration.is_some();
            if !scope.direction.external && !self.direction.residuals {
                let ready = self.profile(scope);
                let label = if saved { "Replace" } else { "Establish calibration" };
                if ui.add_enabled(ready.is_ok() && !previous, Button::new(label))
                    .on_disabled_hover_text(ready.as_ref().err().copied().unwrap_or_default())
                    .on_hover_text("Save the original IQ estimates and apply them in DF / Array. Use common injected noise. Calibrating on an emitter can erase its spatial phase.")
                    .clicked() {
                    scope.direction.calibration = ready.ok();
                    scope.direction.enabled = true;
                    rebuild = true;
                }
            }
            if self.direction.residuals {
                ui.colored_label(ICE, "Residuals");
            }
            if saved {
                if ui.selectable_label(self.direction.inspect, "Inspect").on_hover_text("Show the saved receiver offsets and their source.").clicked() {
                    self.direction.inspect = !self.direction.inspect;
                }
                if ui.button("Clear").on_hover_text("Forget saved receiver offsets for this recording.").clicked() {
                    scope.direction.calibration = None;
                    rebuild = true;
                }
            }
            ui.separator();
            if ui.checkbox(&mut scope.direction.external, "Already calibrated")
                .on_hover_text("The recorded IQ has already been calibrated externally. Bypass saved corrections for this recording and suppress the missing calibration warning.")
                .changed() {
                // Require an explicit choice before reapplying a previously bypassed profile.
                scope.direction.enabled = false;
                rebuild = true;
            }
        });
        if rebuild {
            if self.direction.pending {
                scope.backend.cancel();
            }
            self.direction = Panel::new(scope, self.query.start, self.query.end, self.query.band);
        }
        if previous != self.direction.residuals {
            self.invalidate(scope, &[Method::Calibration]);
        }
        if let Some(reason) = self.direction.incompatible {
            ui.colored_label(
                GOLD,
                format!("Incompatible calibration. {reason} Measuring original IQ."),
            );
        }
        if self.direction.inspect
            && let Some(cal) = &scope.direction.calibration
        {
            cal.inspect(ui, scope);
        }
    }
}
