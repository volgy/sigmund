//! Horizontal navigation over a completed correlation, in sample coordinates.
use super::*;

#[derive(Clone, Copy)]
struct View {
    left: f64,
    span: f64,
}

impl View {
    fn centered(center: f64, span: f64, limit: f64) -> Self {
        let span = span.clamp(2., 2. * limit);
        Self {
            left: (center - span * 0.5).clamp(-limit, limit - span),
            span,
        }
    }

    fn lag(self, u: f64) -> f64 {
        self.left + self.span * u
    }

    fn zoom(self, u: f64, factor: f64, limit: f64) -> Self {
        let span = (self.span * factor).clamp(2., 2. * limit);
        Self::centered(self.lag(u) + (0.5 - u) * span, span, limit)
    }
}

#[derive(Default)]
pub(super) struct Plot {
    view: Option<View>,
    range: (usize, usize, usize),
    points: Vec<[f64; 2]>,
}

impl Plot {
    // Preserve narrow arrivals in the overview. At high zoom each bucket
    // contains just one half-sample. Reuse the envelope between interactions.
    fn envelope(&mut self, curve: &[[u8; 2]], view: View, limit: f64, width: f32) {
        let start = ((view.left + limit) * 2.).floor() as usize;
        let end = (((view.lag(1.) + limit) * 2.).ceil() as usize + 1).min(curve.len());
        let step = (end - start).div_ceil(width.ceil().max(1.) as usize);
        if self.range == (start, end, step) {
            return;
        }
        self.range = (start, end, step);
        self.points.clear();
        for (i, chunk) in curve[start..end].chunks(step).enumerate() {
            let (j, &v) = chunk.iter().enumerate().max_by_key(|(_, v)| **v).unwrap();
            let lag = (start + i * step + j) as f64 * 0.5 - limit;
            self.points
                .push([lag, u16::from_be_bytes(v) as f64 / u16::MAX as f64]);
        }
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        d: &Delay,
        rate: f64,
        calibration: Option<CalibrationView>,
        bandwidth: f64,
        height: f32,
    ) {
        let limit = (d.curve.len() - 1) as f64 / 4.;
        let full = View::centered(0., 2. * limit, limit);
        let peak = View::centered(d.samples, 24. / bandwidth, limit);
        let mut view = self
            .view
            .unwrap_or(if calibration.is_some() { peak } else { full });
        let best = [d.samples, d.aligned.magnitude];
        let marker = match calibration {
            None => Some(best),
            Some(c) => c.fit(d).map(|(lag, phase)| [lag, phase.magnitude]),
        };
        ui.horizontal(|ui| {
            ui.label(RichText::new("XCORR   /   |r|").size(11.).color(MUTED))
                .on_hover_text("Gold marks the estimated delay. A ring marks the rival peak.\nScroll to zoom, drag to pan, double-click to fit.");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .button("Fit")
                    .on_hover_text("Show all searched delays")
                    .clicked()
                {
                    view = full;
                }
                if ui
                    .button("Peak")
                    .on_hover_text("Zoom to the strongest peak")
                    .clicked()
                {
                    view = peak;
                }
                let u = (d.samples - view.left) / view.span;
                if ui.button("+").on_hover_text("Zoom in").clicked() {
                    view = view.zoom(if (0.0..=1.).contains(&u) { u } else { 0.5 }, 0.5, limit);
                }
                if ui.button("−").on_hover_text("Zoom out").clicked() {
                    view = view.zoom(0.5, 2., limit);
                }
            });
        });
        let top = (d.aligned.magnitude * 1.08).max(0.001);
        let labels = [1., 0.75, 0.5, 0.25, 0.].map(|v| format!("{:.3}", top * v));
        let (plot, response) = axes(
            ui,
            height,
            &labels,
            |u| {
                let t = view.lag(u) / rate;
                format!(
                    "{}\n{}",
                    axis_units(t, "s", view.span / (4. * rate)),
                    meters(t)
                )
            },
            true,
        );
        self.envelope(&d.curve, view, limit, plot.width());
        let p = ui.painter_at(plot.expand(3.));
        let pos = |[lag, value]: [f64; 2]| {
            pos2(
                plot.left() + ((lag - view.left) / view.span) as f32 * plot.width(),
                plot.bottom() - (value / top) as f32 * plot.height(),
            )
        };
        let mut line: Vec<_> = self.points.iter().copied().map(pos).collect();
        if plot.contains(pos(best)) {
            let tip = pos(best);
            let i = self.points.partition_point(|v| v[0] < best[0]);
            line.insert(i, tip);
        }
        if let Some(point) = marker.filter(|&point| point != best && plot.contains(pos(point))) {
            let tip = pos(point);
            let i = line.partition_point(|v| v.x < tip.x);
            line.insert(i, tip);
        }
        p.add(Shape::line(line, Stroke::new(1.25, ICE)));
        if let Some(tip) = marker.map(pos).filter(|&tip| plot.contains(tip)) {
            p.vline(tip.x, plot.y_range(), Stroke::new(1., GOLD));
            p.circle_filled(tip, 3.5, GOLD);
        }
        if let Some(rival) = d.rival {
            let point = pos(rival.map(f64::from));
            if plot.contains(point) {
                p.circle_stroke(point, 4., Stroke::new(1.5, Color32::WHITE));
            }
        }

        self.view = Some(view);
        let cursor = if response.dragged() {
            CursorIcon::Grabbing
        } else {
            CursorIcon::Grab
        };
        let response = response.on_hover_cursor(cursor);
        if response.double_clicked() {
            self.view = Some(full);
        } else if response.dragged() {
            let dx = (response.drag_delta().x / plot.width()) as f64;
            self.view = Some(View::centered(view.lag(0.5 - dx), view.span, limit));
        } else if let Some(m) = response.hover_pos().filter(|m| plot.contains(*m)) {
            let u = ((m.x - plot.left()) / plot.width()) as f64;
            let (scroll, zoom) =
                ui.input_mut(|i| (std::mem::take(&mut i.smooth_scroll_delta), i.zoom_delta()));
            if scroll != Vec2::ZERO || zoom != 1. {
                let factor = (-scroll.y as f64 * 0.006).exp() / zoom as f64;
                let next = view.zoom(u, factor, limit);
                self.view = Some(View::centered(
                    next.lag(0.5 - (scroll.x / plot.width()) as f64),
                    next.span,
                    limit,
                ));
            } else {
                let i = self.points.partition_point(|v| v[0] < view.lag(u));
                let [lag, value] = if let Some(point) = marker
                    .filter(|&point| (pos(point).x - m.x).abs() <= 4. && plot.contains(pos(point)))
                {
                    point
                } else {
                    *self.points[i.saturating_sub(1)..(i + 1).min(self.points.len())]
                        .iter()
                        .min_by(|a, b| {
                            (pos(**a).x - m.x)
                                .abs()
                                .total_cmp(&(pos(**b).x - m.x).abs())
                        })
                        .unwrap()
                };
                let tip = pos([lag, value]);
                p.vline(tip.x, plot.y_range(), Stroke::new(1., MUTED));
                p.circle_filled(tip, 3., Color32::WHITE);
                response.on_hover_text_at_pointer(format!(
                    "{lag:+.4} samples   ·   {}\n|r|   {value:.5}",
                    lag_label(lag, rate, 0.0001)
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_preserves_anchor_and_clamps_edges() {
        let full = View::centered(0., 200., 100.);
        let part = full.zoom(0.75, 0.1, 100.);
        assert_eq!(part.lag(0.75), full.lag(0.75));
        assert_eq!(part.zoom(0.1, 100., 100.).left, -100.);
        assert_eq!(View::centered(100., 20., 100.).lag(1.), 100.);
        assert_eq!(View::centered(-100., 20., 100.).lag(0.), -100.);
    }

    #[test]
    fn overview_preserves_peaks_and_zoom_recovers_half_samples() {
        let mut plot = Plot::default();
        let mut curve = [[0; 2]; 401];
        curve[39] = u16::MAX.to_be_bytes();
        plot.envelope(&curve, View::centered(0., 200., 100.), 100., 20.);
        assert!(plot.points.contains(&[-80.5, 1.]));
        plot.envelope(&curve, View::centered(-80., 4., 100.), 100., 20.);
        assert_eq!(plot.points.len(), 9);
        assert_eq!(plot.points[3], [-80.5, 1.]);
        assert_eq!(meters(-1e-6), "-300 m");
        assert_eq!(meters(-1e-10), "0 m");
    }
}
