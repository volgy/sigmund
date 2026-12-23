//! Pair results. Headers and values share the same interpretation.
use super::*;

const TARGET: &str = "Channel compared with the reference. Select it to inspect the plots.";
const SAMPLES: &str = "Lag in samples. A positive value means the target arrives later.";
const DELAY: &str = "Target arrival time minus reference arrival time, including clock offsets.";
const PATH: &str = "One-way path difference in air. Positive means a longer target path.";
const PHASE: &str = "Target minus reference at baseband DC after removing the fitted delay.";
const PEAK: &str = "Highest |r| in range. Values near 1 indicate a close match.";
const EQUIVALENT: &str = "Equivalent distance in air. Receiver delays also contribute.";
const GAIN: &str =
    "Target RMS relative to reference in the selected band. Positive dB means stronger.";
const MATCH: &str = "Correlation magnitude at the estimated delay. A dominant tone can bias it.";
const NO_FIT: &str = "Phase fit unavailable. Check the bandwidth and Max delay.";
const RIVAL: &str = "Strongest match outside ±1/bandwidth of the peak. Compare their heights.";
const CONTRAST: &str = "Peak ÷ RMS over all valid lags. A higher ratio means more contrast.";
const ASSESSMENT: &str = "Reliability checks. Even an isolated peak can be a reflection.";
const DELAY_COLUMNS: &[(&str, &str)] = &[
    ("TARGET", TARGET),
    ("SAMPLES", SAMPLES),
    ("DELAY", DELAY),
    ("Δ PATH", PATH),
    ("PHASE", PHASE),
    ("PEAK", PEAK),
    ("RIVAL", RIVAL),
    ("PEAK / RMS", CONTRAST),
    ("ASSESSMENT", ASSESSMENT),
];
const CALIBRATION_COLUMNS: &[(&str, &str)] = &[
    ("TARGET", TARGET),
    ("SAMPLES", SAMPLES),
    ("DELAY", DELAY),
    ("Δ PATH", EQUIVALENT),
    ("PHASE", PHASE),
    ("Δ GAIN", GAIN),
    ("|r(d)|", MATCH),
    ("PEAK / RMS", CONTRAST),
    (
        "ASSESSMENT",
        "Checks the correlation peak. An isolated peak alone cannot validate calibration.",
    ),
];
pub(super) fn show(
    ui: &mut Ui,
    scope: &Scope,
    rows: &[Row],
    focus: &mut usize,
    norm: Method,
    estimator: Estimator,
) {
    let columns = if norm == Method::Calibration {
        CALIBRATION_COLUMNS
    } else {
        DELAY_COLUMNS
    };
    controls::inset().inner_margin(8).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ScrollArea::horizontal().show(ui, |ui| {
            ui.spacing_mut().interact_size.y = 23.;
            let spacing = ((ui.available_width() - 760.) / 8.).clamp(9., 38.);
            Grid::new(("pairs", norm as usize))
                .spacing(vec2(spacing, 3.))
                .min_col_width(62.)
                .show(ui, |ui| {
                    for &(heading, hint) in columns {
                        ui.label(RichText::new(heading).size(11.).color(MUTED).strong())
                            .on_hover_text(hint);
                    }
                    ui.end_row();
                    for (i, row) in rows.iter().enumerate() {
                        let ch = row.channel;
                        ui.selectable_value(focus, i, scope.channel_label(ch))
                            .on_hover_text(format!("{}\n{TARGET}", scope.info.channels[ch].name));
                        match &row.results[norm as usize] {
                            Some(Ok(d)) => {
                                delay_row(ui, d, scope.info.rate, row.view(norm, estimator));
                            }
                            Some(Err(e)) => {
                                ui.colored_label(GOLD, "Unavailable").on_hover_text(e);
                            }
                            None => {
                                ui.spinner().on_hover_text("Waiting for this channel pair.");
                            }
                        }
                        ui.end_row();
                    }
                });
        });
    });
}

// Avoid hiding small residuals behind a signed zero in the calibration table.
fn reading(value: f64, digits: usize, unit: &str, calibration: bool) -> String {
    let digits = if calibration && value.abs() < 0.5 * 10f64.powi(-(digits as i32)) {
        digits + 2
    } else {
        digits
    };
    format!("{value:+.digits$}{unit}")
}

fn delay_row(ui: &mut Ui, d: &Delay, rate: f64, cal: Option<CalibrationView>) {
    let (label, reason) = assessment(&d.quality);
    let fit = match cal {
        _ if d.quality == Quality::Unresolved => None,
        Some(c) => c.fit(d),
        _ => Some((d.samples, &d.aligned)),
    };
    let missing = if d.quality == Quality::Unresolved {
        reason
    } else {
        NO_FIT
    };
    if let Some((samples, phase)) = fit {
        ui.monospace(reading(samples, 4, "", cal.is_some()))
            .on_hover_text(SAMPLES);
        ui.monospace(axis_units(samples / rate, "s", 0.0001 / rate))
            .on_hover_text(DELAY);
        ui.monospace(meters(samples / rate))
            .on_hover_text(if cal.is_some() { EQUIVALENT } else { PATH });
        ui.monospace(reading(phase.radians.to_degrees(), 2, "°", cal.is_some()))
            .on_hover_text(PHASE);
    } else {
        for _ in 0..4 {
            ui.monospace("—").on_hover_text(missing);
        }
    }
    if let Some(c) = cal {
        ui.monospace(reading(c.data.gain_db, 2, " dB", true))
            .on_hover_text(GAIN);
        if let Some((_, phase)) = fit {
            ui.monospace(format!("{:.4}", phase.magnitude))
                .on_hover_text(MATCH);
        } else {
            ui.monospace("—").on_hover_text(missing);
        }
    } else {
        ui.monospace(format!("{:.3}", d.aligned.magnitude))
            .on_hover_text(PEAK);
        if let Some([lag, value]) = d.rival {
            let time = lag_label(lag as f64, rate, 0.1);
            ui.monospace(format!("{value:.3}"))
                .on_hover_text(format!("{lag:+.1} samples   ·   {time}\n{RIVAL}"));
        } else {
            ui.monospace("—")
                .on_hover_text("No lag in range is more than 1/bandwidth from the peak.");
        }
    }
    ui.monospace(format!("{:.1}×", d.peak_to_rms))
        .on_hover_text(format!("{CONTRAST}\nPeak   {:.5}", d.aligned.magnitude));
    if fit.is_none() && d.quality != Quality::Unresolved {
        ui.colored_label(GOLD, "No fit").on_hover_text(NO_FIT);
        return;
    }
    let color = if d.quality == Quality::Isolated {
        ICE
    } else {
        GOLD
    };
    ui.colored_label(color, label).on_hover_text(reason);
}
