use super::*;

fn heading(ui: &mut Ui, text: &str, hint: &str) {
    ui.label(RichText::new(text).size(11.).strong().color(MUTED))
        .on_hover_text(hint);
}

pub(super) fn modes(ui: &mut Ui, m: &Modes, sources: usize, focus: &mut usize, gap: f64) {
    controls::inset().inner_margin(9).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            heading(ui, "SPATIAL MODES", "Select a row to inspect its eigenvector below. Cyan indicates assumed signal modes. Bar length spans −80 to 0 dB relative to total power.");
            ui.separator();
            ui.monospace(format!("Gap  {gap:.1} dB")).on_hover_text("Power ratio between the last signal mode and first noise mode. A large gap alone cannot verify a bearing.");
        });
        for (i, &p) in m.power.iter().enumerate() {
            let db = 10. * p.max(1e-15).log10();
            let color = if i < sources { ICE } else { MUTED };
            let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 22.), Sense::click());
            if r.clicked() {
                *focus = i;
            }
            let paint = ui.painter();
            if *focus == i || r.hovered() {
                paint.rect_filled(rect, 4., Color32::from_rgb(28, 47, 60));
            }
            let at = rect.left_center();
            let font = FontId::monospace(12.);
            paint.text(at + vec2(4., 0.), Align2::LEFT_CENTER, format!("λ{}", i + 1), font.clone(), color);
            let bar = Rect::from_min_max(at + vec2(32., -3.), rect.right_center() - vec2(161., -3.));
            paint.rect_filled(bar, 2., LINE);
            let w = bar.width() * ((db + 80.) / 80.).clamp(0., 1.) as f32;
            paint.rect_filled(Rect::from_min_size(bar.min, vec2(w, bar.height())), 2., color);
            let percent = if p * 100. < 0.001 && p > 0. { "<0.001".into() } else {format!("{:.3}", p * 100.)};
            paint.text(rect.right_center() - vec2(5., 0.), Align2::RIGHT_CENTER, format!("{percent:>7}%  {db:6.1} dB"), font, color);
            r.on_hover_text(format!("{} mode {}   ·   λ / trace = {:.7}", if i < sources { "Signal" } else { "Noise" }, i + 1, p));
        }
    });
}

fn phase(z: df::Voltage) -> String {
    if z.norm() < 1e-6 {
        return "—".into();
    }
    let angle = z.arg().to_degrees();
    if angle.abs() < 0.05 {
        "0.0°".into()
    } else {
        format!("{angle:+.1}°")
    }
}

pub(super) fn channels(ui: &mut Ui, m: &Modes, labels: &[String], reference: usize, focus: usize) {
    controls::inset().inner_margin(9).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        heading(
            ui,
            &format!("RELATIVE TO {}    /    EIGENVECTOR {}", labels[reference], focus + 1),
            "First three values compare each channel with the reference at zero lag. The last two show the selected unit eigenvector.",
        );
        let v = &m.vectors[focus];
        let anchor = (0..v.len()).max_by(|&a, &b| v[a].norm_sqr().total_cmp(&v[b].norm_sqr())).unwrap();
        ScrollArea::horizontal().id_salt("df_channels").show(ui, |ui| {
            Grid::new("df_channels_table").spacing(vec2(9., 6.)).min_col_width(38.).show(ui, |ui| {
                for (label, hint) in [
                    ("CH", "Recorded channel"),
                    ("PHASE", "Target minus reference at zero delay"),
                    ("Δ dB", "In-band level relative to reference"),
                    ("|r|", "Normalized zero-lag correlation magnitude"),
                    ("|v|", "Eigenvector component magnitude"),
                    ("arg v", "Eigenvector phase with its largest component set to zero"),
                ] {
                    heading(ui, label, hint);
                }
                ui.end_row();
                for (i, name) in labels.iter().enumerate() {
                    let r = &m.covariance;
                    let ratio = r[i][i].re / r[reference][reference].re;
                    let z = m.correlation(i, reference);
                    ui.colored_label(if reference == i { GOLD } else { PAPER }, name);
                    let cell = ui.monospace(phase(z));
                    if z.norm() >= 1e-6 {
                        cell.on_hover_text(format!("{:+.2}°   {:+.4} rad", z.arg().to_degrees(), z.arg()));
                    }
                    let gain = 10. * ratio.log10();
                    ui.monospace(if gain.abs() < 0.005 { "0.00".into() } else { format!("{gain:+.2}") });
                    let color = if z.norm() < 0.1 { GOLD } else { PAPER };
                    ui.label(RichText::new(format!("{:.3}", z.norm())).monospace().color(color))
                        .on_hover_text("Low zero-lag correlation can indicate cancellation or unrelated signals.");
                    ui.monospace(format!("{:.3}", v[i].norm()));
                    ui.monospace(phase(v[i] * v[anchor].conj() / v[anchor].norm()));
                    ui.end_row();
                }
            });
        });
        ui.colored_label(MUTED, format!("Eigenvector phase relative to {} · largest component", labels[anchor]))
            .on_hover_text("An eigenvector has arbitrary overall phase. For repeated eigenvalues the individual vectors can also rotate within their subspace.");
    });
}

pub(super) fn correlation(ui: &mut Ui, m: &Modes, labels: &[String]) {
    controls::inset().inner_margin(9).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        heading(
            ui,
            "PAIRWISE CORRELATION    /    |r(0)|",
            "Each row is a target, each column a reference. Hover for phase and magnitude.",
        );
        let n = labels.len();
        let size = (ui.available_width() - 55.).min(352.);
        let cell = size / n as f32;
        let (r, res) = ui.allocate_exact_size(vec2(size + 55., size + 30.), Sense::hover());
        let origin = r.min + vec2(51., 26.);
        let p = ui.painter();
        let font = FontId::monospace(11.);
        for (i, label) in labels.iter().enumerate() {
            let center = (i as f32 + 0.5) * cell;
            p.text(
                origin + vec2(center, -12.),
                Align2::CENTER_CENTER,
                label,
                font.clone(),
                MUTED,
            );
            p.text(
                origin + vec2(-5., center),
                Align2::RIGHT_CENTER,
                label,
                font.clone(),
                MUTED,
            );
            for (j, refname) in labels.iter().enumerate() {
                let z = m.correlation(i, j);
                let rect = Rect::from_min_size(
                    origin + vec2(j as f32, i as f32) * cell,
                    Vec2::splat(cell),
                )
                .shrink(1.);
                p.rect_filled(rect, 4., ICE.gamma_multiply(0.1 + 0.8 * z.norm() as f32));
                if cell > 34. {
                    p.text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        format!("{:.2}", z.norm()),
                        font.clone(),
                        if z.norm() > 0.6 { DARK } else { PAPER },
                    );
                }
                if res.hover_pos().is_some_and(|pos| rect.contains(pos)) {
                    res.clone().on_hover_text_at_pointer(format!(
                        "{label} / {refname}    {:.5}   {}",
                        z.norm(),
                        phase(z)
                    ));
                }
            }
        }
        ui.colored_label(MUTED, "Each row compares one channel against all columns.");
    });
}

fn unit(degrees: f64) -> Vec2 {
    let (east, north) = degrees.to_radians().sin_cos();
    vec2(east as f32, -north as f32)
}

pub(super) fn scan(ui: &mut Ui, scan: &Scan, sources: usize) {
    controls::inset().inner_margin(9).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        let top = scan.db[scan.peaks[0]];
        let ring = (top / 20.).ceil().max(1.) * 5.;
        heading(
            ui,
            "MUSIC    /    AZIMUTH",
            "Clockwise from the array’s north axis. The radius is a log pseudospectrum relative to its maximum. Peaks can include aliases and sidelobes.",
        );
        ui.horizontal_wrapped(|ui| {
            for &i in scan.peaks.iter().take(sources) {
                ui.label(RichText::new(format!("{:.1}°", scan.angle(i))).size(21.).monospace().color(ICE)).on_hover_text(format!("Local peak   {:+.2} dB relative to maximum", scan.db[i] - top));
            }
            ui.label(RichText::new(format!("Max {top:.1} dB")).color(MUTED))
                .on_hover_text("Inverse noise-subspace projection of a unit steering vector. This is not a power reading or confidence level.");
        });
        let size = ui.available_width().min(355.);
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), size), Sense::hover());
        let p = ui.painter();
        let center = rect.center();
        let r = (size * 0.5 - 25.).max(36.);
        let stroke = Stroke::new(1., LINE);
        for i in 1..=4 {
            p.circle_stroke(center, r * i as f32 / 4., stroke);
        }
        for a in (0..360).step_by(30) {
            let dir = unit(a as f64);
            p.line_segment([center, center + dir * r], stroke);
            p.text(center + dir * (r + 15.), Align2::CENTER_CENTER, format!("{a}°"), FontId::monospace(11.), MUTED);
        }
        let at = |i: usize| center + unit(scan.angle(i)) * r * (1. + (scan.db[i] - top) / (4. * ring)).clamp(0., 1.) as f32;
        // Repeat north on an open path. Closed paths use unbounded miter
        // joins in egui, which extend sharp MUSIC peaks far outside the plot.
        let path = (0..scan.db.len()).chain([0]).map(at).collect();
        p.add(Shape::line(path, Stroke::new(1.6, ICE)));
        for &i in scan.peaks.iter().take(sources) {
            p.circle_filled(at(i), 3.5, GOLD);
        }
        if let Some(mouse) = response.hover_pos() {
            let d = mouse - center;
            if d.length() <= r + 15. {
                let a = d.x.atan2(-d.y).to_degrees().rem_euclid(360.);
                let i = ((a / 360. * scan.db.len() as f32).round() as usize) % scan.db.len();
                p.line_segment([center, center + unit(scan.angle(i)) * r], Stroke::new(1., MUTED));
                p.circle_filled(at(i), 3., PAPER);
                response.on_hover_text_at_pointer(format!("{:.2}°   {:+.2} dB rel.", scan.angle(i), scan.db[i] - top));
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(MUTED,format!("{ring:.0} dB / ring"));
            if let Some(&i) = scan.peaks.get(sources) {
                let gap = top - scan.db[i];
                ui.colored_label(if gap < 3. { GOLD } else { MUTED }, format!("Next peak  {:.1}°   −{gap:.1} dB", scan.angle(i)));
            } else if scan.peaks.len() < sources {
                ui.colored_label(GOLD, "Fewer distinct peaks than sources.");
            }
        });
    });
}

pub(super) fn geometry(ui: &mut Ui, points: &[[f64; 2]], labels: &[String]) {
    ui.collapsing("Physical layout", |ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 185.), Sense::hover());
        let p = ui.painter();
        let pos: Vec<_> = points
            .iter()
            .map(|[e, n]| pos2(*e as f32, -*n as f32))
            .collect();
        let bounds = Rect::from_points(&pos);
        let scale = (rect.width() - 70.) / bounds.width().max(1e-12);
        let scale = scale.min((rect.height() - 32.) / bounds.height().max(1e-12));
        for (&xy, name) in pos.iter().zip(labels) {
            let at = rect.center() + (xy - bounds.center()) * scale;
            p.circle_filled(at, 4., ICE);
            p.text(
                at + vec2(0., -12.),
                Align2::CENTER_CENTER,
                name,
                FontId::monospace(11.),
                PAPER,
            );
        }
    });
}

pub(super) fn pair_readout(
    ui: &mut Ui,
    m: &Modes,
    labels: &[String],
    reference: usize,
    target: usize,
) {
    let z = m.correlation(target, reference);
    ui.horizontal_wrapped(|ui| {
        ui.colored_label(ICE, format!("{} / {}", labels[target], labels[reference]));
        if z.norm() < 1e-6 {
            ui.monospace("—")
                .on_hover_text("Correlation is too close to zero to report phase.");
        } else {
            ui.monospace(format!(
                "{:+.2}°   {:+.4} rad",
                z.arg().to_degrees(),
                z.arg()
            ))
            .on_hover_text("Target phase minus reference phase at zero delay.");
        }
        ui.monospace(format!("|r(0)| {:.4}", z.norm()))
            .on_hover_text("Magnitude of normalized zero-lag correlation over the selected band.");
    });
}

pub(super) fn phasors(ui: &mut Ui, m: &Modes, labels: &[String], reference: usize, target: usize) {
    controls::inset().inner_margin(9).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        heading(ui, "PHASORS    /    ZERO LAG", "Positive phase runs counterclockwise from the reference. Length shows correlation magnitude.");
        pair_readout(ui, m, labels, reference, target);
        let size = ui.available_width().min(355.);
        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), size), Sense::hover());
        let p = ui.painter_at(rect);
        let origin = rect.center();
        let radius = (size * 0.5 - 30.).max(20.);
        let grid = Stroke::new(1., LINE);
        for scale in [0.25, 0.5, 0.75, 1.] {
            p.circle_stroke(origin, radius * scale, grid);
        }
        for (i, label) in ["0°", "+90°", "180°", "−90°"].into_iter().enumerate() {
            let dir = Vec2::angled(-std::f32::consts::FRAC_PI_2 * i as f32);
            let point = origin + dir * radius;
            p.line_segment([origin, point], grid);
            p.text(point + dir * 17., Align2::CENTER_CENTER, label, FontId::monospace(11.), MUTED);
        }
        p.arrow(origin, vec2(radius, 0.), Stroke::new(1.5, GOLD));
        let mut tips = Vec::new();
        for i in (0..labels.len()).filter(|&i| i != reference && i != target).chain([target]) {
            let z = m.correlation(i, reference);
            let tip = origin + vec2(z.re as f32, -z.im as f32) * radius;
            let color = if i == target { ICE } else { MUTED };
            p.line_segment([origin, tip], Stroke::new(if i == target { 2.5 } else { 1.3 }, color));
            p.circle_filled(tip, 3.5, color);
            if response.hover_pos().is_some_and(|pos| pos.distance(tip) < 10.) {
                tips.push(format!("{}    {}    |r| {:.4}", labels[i], phase(z), z.norm()));
            }
        }
        if !tips.is_empty() {
            response.on_hover_text_at_pointer(tips.join("\n"));
        }
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(GOLD, format!("{} reference", labels[reference]));
            ui.colored_label(ICE, format!("{} target", labels[target]));
            ui.colored_label(MUTED, "Outer ring |r| = 1");
        });
    });
}
