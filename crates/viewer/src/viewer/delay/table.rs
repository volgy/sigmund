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
const ZERO_PHASE: &str =
    "Target minus reference in degrees at zero delay. Use synchronized channels.";
const RADIANS: &str = "Zero-lag phase in radians, wrapped to ±π.";
const MAGNITUDE: &str = "Correlation magnitude at zero lag. Low values make phase less reliable.";
const BAR: &str = "Bar length shows |r(0)| from 0 to 1. Yellow indicates a value below 0.1.";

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
const SYNCED_COLUMNS: &[(&str, &str)] = &[
    ("TARGET", TARGET),
    ("PHASE", ZERO_PHASE),
    ("RADIANS", RADIANS),
    ("|r(0)|", MAGNITUDE),
    ("ZERO-LAG CORRELATION", BAR),
];

pub(super) fn show(
    ui: &mut Ui,
    scope: &Scope,
    rows: &[Row],
    focus: &mut usize,
    norm: Method,
    synced: bool,
    estimator: Estimator,
) {
    let columns = if synced {
        SYNCED_COLUMNS
    } else if norm == Method::Calibration {
        CALIBRATION_COLUMNS
    } else {
        DELAY_COLUMNS
    };
    controls::inset().inner_margin(8).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ScrollArea::horizontal().show(ui, |ui| {
            ui.spacing_mut().interact_size.y = 23.;
            let spacing = ((ui.available_width() - 760.) / 8.).clamp(9., 38.);
            Grid::new(("pairs", synced, norm as usize))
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
                            Some(Ok(d)) if synced => synced_row(ui, &d.synced),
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

fn synced_row(ui: &mut Ui, p: &Phase) {
    if p.magnitude < 1e-6 {
        for _ in 0..2 {
            ui.monospace("—")
                .on_hover_text("Correlation is too close to zero to report phase.");
        }
    } else {
        ui.monospace(format!("{:+.2}°", p.radians.to_degrees()))
            .on_hover_text(ZERO_PHASE);
        ui.monospace(format!("{:+.4}", p.radians))
            .on_hover_text(RADIANS);
    }
    ui.monospace(format!("{:.4}", p.magnitude))
        .on_hover_text(MAGNITUDE);
    let (cell, response) =
        ui.allocate_exact_size(vec2(240., ui.spacing().interact_size.y), Sense::hover());
    response.on_hover_text(BAR);
    let r = Rect::from_center_size(cell.center(), vec2(cell.width(), 6.));
    ui.painter().rect_filled(r, 3., LINE);
    let end = pos2(r.left() + r.width() * p.magnitude as f32, r.bottom());
    ui.painter().rect_filled(
        Rect::from_min_max(r.min, end),
        3.,
        if p.magnitude < 0.1 { GOLD } else { ICE },
    );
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
        ui.monospace(format!("{samples:+.4}"))
            .on_hover_text(SAMPLES);
        ui.monospace(axis_units(samples / rate, "s", 0.0001 / rate))
            .on_hover_text(DELAY);
        ui.monospace(meters(samples / rate))
            .on_hover_text(if cal.is_some() { EQUIVALENT } else { PATH });
        ui.monospace(format!("{:+.2}°", phase.radians.to_degrees()))
            .on_hover_text(PHASE);
    } else {
        for _ in 0..4 {
            ui.monospace("—").on_hover_text(missing);
        }
    }
    if let Some(c) = cal {
        ui.monospace(format!("{:+.2} dB", c.data.gain_db))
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
