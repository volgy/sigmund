use super::*;

#[derive(Clone, Copy, PartialEq)]
enum Metric {
    Amplitude,
    Phase,
    Similarity,
}

pub(super) struct Plot {
    metric: Metric,
    port: usize,
    reference: usize,
    bearing: usize,
}

impl Default for Plot {
    fn default() -> Self {
        Self {
            metric: Metric::Phase,
            port: 1,
            reference: 0,
            bearing: 0,
        }
    }
}

fn similarity(a: &[Voltage], b: &[Voltage], slots: &[usize]) -> f64 {
    let mut cross = Voltage::default();
    let (mut aa, mut bb) = (0., 0.);
    for &i in slots {
        cross += a[i].conj() * b[i];
        aa += a[i].norm_sqr();
        bb += b[i].norm_sqr();
    }
    cross.norm() / aa.sqrt() / bb.sqrt()
}

impl Plot {
    pub(super) fn show(&mut self, ui: &mut Ui, p: &Pattern, plane: usize, slots: &[usize]) {
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            for (metric, label, hint) in [
                (Metric::Amplitude,"Amplitude","Voltage relative to this element’s maximum across azimuth."),
                (Metric::Phase,"Phase","Phase of the first element relative to the second. Nulls have undefined phase."),
                (Metric::Similarity,"Similarity","Normalized steering vector overlap on mapped channels. A second peak near 1 indicates a possible ambiguity.")
            ] {
                controls::segment(ui, &mut self.metric, metric, label).on_hover_text(hint);
            }
            match self.metric {
                Metric::Amplitude | Metric::Phase => {
                    ComboBox::from_id_salt("port").width(68.).show_index(ui, &mut self.port, p.names.len(), |i| &p.names[i]);
                    if self.metric == Metric::Phase {
                        ui.label("relative to");
                        ComboBox::from_id_salt("relative").width(68.).show_index(ui, &mut self.reference, p.names.len(), |i| &p.names[i]);
                    }
                }
                Metric::Similarity => {
                    ui.label("Test bearing");
                    ComboBox::from_id_salt("test_angle").width(95.).show_index(ui, &mut self.bearing, p.bearings.len(), |i| format!("{}°", p.bearings[i].0));
                }
            }
        });
        if self.metric == Metric::Similarity
            && slots
                .iter()
                .enumerate()
                .any(|(j, &i)| i >= p.names.len() || slots[..j].contains(&i))
        {
            ui.colored_label(GOLD, "Map distinct elements to inspect similarity.");
            return;
        }
        let peak = if self.metric == Metric::Amplitude {
            (0..p.bearings.len())
                .map(|i| p.row(plane, i)[self.port].norm())
                .fold(0., f64::max)
        } else {
            1.
        };
        let (lo, hi, unit) = match self.metric {
            Metric::Amplitude => (-60., 0., " dB"),
            Metric::Phase => (-180., 180., "°"),
            Metric::Similarity => (0., 1., ""),
        };
        let value = |i| {
            let row = p.row(plane, i);
            let z = row[self.port];
            match self.metric {
                Metric::Amplitude => 20. * (z.norm() / peak).log10(),
                Metric::Phase => {
                    let product = z * row[self.reference].conj();
                    if product.norm_sqr() == 0. {
                        f64::NAN
                    } else {
                        product.arg().to_degrees()
                    }
                }
                Metric::Similarity => similarity(p.row(plane, self.bearing), row, slots),
            }
        };
        let (bounds, resp) =
            ui.allocate_exact_size(vec2(ui.available_width(), 130.), Sense::hover());
        let painter = ui.painter_at(bounds);
        let rect = Rect::from_min_max(bounds.min + vec2(56., 9.), bounds.max - vec2(16., 21.));
        if rect.width() < 20. {
            return;
        }
        painter.rect_filled(rect, 3., DARK);
        let x = |a: f64| rect.left() + rect.width() * (a / 360.) as f32;
        let y =
            |v: f64| rect.bottom() - rect.height() * ((v.clamp(lo, hi) - lo) / (hi - lo)) as f32;
        for v in [lo, (lo + hi) / 2., hi] {
            painter.hline(rect.x_range(), y(v), Stroke::new(1., LINE));
            painter.text(
                pos2(rect.left() - 5., y(v)),
                Align2::RIGHT_CENTER,
                format!("{v}{unit}"),
                FontId::monospace(10.),
                MUTED,
            );
        }
        for a in [0., 90., 180., 270., 360.] {
            painter.vline(x(a), rect.y_range(), Stroke::new(1., LINE));
            painter.text(
                pos2(x(a), rect.bottom() + 4.),
                Align2::CENTER_TOP,
                format!("{a}°"),
                FontId::monospace(10.),
                MUTED,
            );
        }
        let mut line = Vec::new();
        let mut previous = 0.;
        for (i, &(angle, _)) in p.bearings.iter().enumerate() {
            let v = value(i);
            if v.is_nan() || (self.metric == Metric::Phase && (v - previous).abs() > 180.) {
                painter.add(Shape::line(
                    std::mem::take(&mut line),
                    Stroke::new(1.5, ICE),
                ));
            }
            if !v.is_nan() {
                let pt = pos2(x(angle), y(v));
                line.push(pt);
                if p.bearings.len() < 100 {
                    painter.circle_filled(pt, 2., ICE);
                }
            }
            previous = v;
        }
        painter.add(Shape::line(line, Stroke::new(1.5, ICE)));
        if let Some(cursor) = resp.hover_pos().filter(|pos| rect.contains(*pos)) {
            let angle = 360. * f64::from((cursor.x - rect.left()) / rect.width());
            let i = p
                .bearings
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| (a.0 - angle).abs().total_cmp(&(b.0 - angle).abs()))
                .unwrap()
                .0;
            let a = p.bearings[i].0;
            painter.vline(x(a), rect.y_range(), Stroke::new(1., GOLD));
            let v = value(i);
            let label = if v.is_nan() {
                "undefined".into()
            } else {
                format!("{v:.3}{unit}")
            };
            resp.on_hover_text_at_pointer(format!("{a:.2}°   {label}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn similarity_uses_mapped_ports_and_ignores_common_complex_scale() {
        let a = [Voltage::ONE, Voltage::I, Voltage::ONE];
        let b = [2. * Voltage::I, -2. * Voltage::ONE, -2. * Voltage::I];
        assert!((similarity(&a, &b, &[1, 0]) - 1.).abs() < 1e-12);
        assert_eq!(similarity(&a, &b, &[0, 2]), 0.);
    }
}
