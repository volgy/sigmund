//! Plan view. Only the coordinate table and dragging change the custom positions.
//! Keep all physical coordinates in f64 until projecting their local differences.
use super::*;

type Point = [f64; 2];

#[derive(Clone, Copy)]
struct Scale {
    center: Point,
    meters_per_point: f64,
}

impl Scale {
    fn fit(points: &[Point], rect: Rect) -> Self {
        let mut lo = points[0];
        let mut hi = points[0];
        for p in points {
            for i in 0..2 {
                lo[i] = lo[i].min(p[i]);
                hi[i] = hi[i].max(p[i]);
            }
        }
        let span = (hi[0] - lo[0]) / f64::from(rect.width()).max(1.);
        let span = span.max((hi[1] - lo[1]) / f64::from(rect.height()).max(1.));
        Self {
            center: [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5],
            meters_per_point: if span == 0. {
                0.002
            } else {
                (span * 1.12).max(1e-12)
            },
        }
    }

    fn project(&self, rect: Rect, [e, n]: Point) -> Pos2 {
        rect.center()
            + vec2(
                ((e - self.center[0]) / self.meters_per_point) as f32,
                ((self.center[1] - n) / self.meters_per_point) as f32,
            )
    }

    fn division(&self) -> f64 {
        let target = self.meters_per_point * 32.;
        let decade = 10f64.powf(target.log10().floor());
        [1., 2., 5., 10.]
            .into_iter()
            .map(|m| m * decade)
            .find(|&v| v >= target)
            .unwrap()
    }

    fn moved(&self, rect: Rect, original: Point, delta: Vec2, snap: bool) -> Point {
        let start = self.project(rect, original);
        let offset = rect.clamp(start + delta) - start;
        let mut point = [
            original[0] + f64::from(offset.x) * self.meters_per_point,
            original[1] - f64::from(offset.y) * self.meters_per_point,
        ];
        for x in &mut point {
            if snap {
                let step = self.division() / 5.;
                *x = (*x / step).round() * step;
            }
            *x = x.clamp(-1e6, 1e6);
        }
        point
    }

    fn grid(&self, painter: &Painter, rect: Rect, snap: bool) {
        let div = self.division();
        let minor = if snap { 5 } else { 1 };
        let step = div / f64::from(minor);
        let px = (step / self.meters_per_point) as f32;
        // Work outward from the closest major grid line, even far from the origin.
        for (axis, extent) in [(0, rect.width()), (1, rect.height())] {
            let index = (self.center[axis] / div).round();
            let offset = ((index * div - self.center[axis]) / self.meters_per_point) as f32;
            let limit = (0.5 * extent / px).ceil() as i32 + minor;
            for i in -limit..=limit {
                let d = offset + i as f32 * px;
                if d.abs() > extent * 0.5 {
                    continue;
                }
                let color = if index * f64::from(minor) + f64::from(i) == 0. {
                    Color32::from_rgb(69, 93, 109)
                } else if i % minor == 0 {
                    LINE
                } else {
                    PANEL
                };
                let stroke = Stroke::new(1., color);
                if axis == 0 {
                    painter.vline(rect.center().x + d, rect.y_range(), stroke);
                } else {
                    painter.hline(rect.x_range(), rect.center().y - d, stroke);
                }
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Editor {
    selected: usize,
    snap: bool,
    view: Option<Scale>,
    undo: Option<(usize, Point)>,
    pub(super) initialized: bool,
}

impl Editor {
    pub(super) fn table(
        &mut self,
        ui: &mut Ui,
        labels: &[String],
        channels: &[usize],
        xy: &mut [Point],
    ) -> bool {
        let mut changed = false;
        if !channels.contains(&self.selected) {
            self.selected = channels[0];
        }
        Grid::new("coordinates")
            .spacing(vec2(9., 4.))
            .show(ui, |ui| {
                for title in ["Channel", "East (m)", "North (m)"] {
                    ui.colored_label(MUTED, title);
                }
                ui.end_row();
                for (&ch, name) in channels.iter().zip(labels) {
                    ui.selectable_value(&mut self.selected, ch, name)
                        .on_hover_text("Select an element to bring it to the front for dragging.");
                    for x in &mut xy[ch] {
                        let r = ui.add_sized(
                            [96., 22.],
                            DragValue::new(x)
                                .speed(0.001)
                                .range(-1e6..=1e6)
                                .max_decimals(8)
                                .update_while_editing(false),
                        );
                        if r.changed() {
                            self.selected = ch;
                            self.view = None;
                            self.undo = None;
                            changed = true;
                        }
                    }
                    ui.end_row();
                }
            });
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.snap, "Snap").on_hover_text(
                "Snap dragged positions to the fine grid. Numeric entries remain exact.",
            );
            if ui
                .small_button("Fit")
                .on_hover_text("Fit all visible elements to the plot.")
                .clicked()
            {
                self.view = None;
            }
            if ui
                .small_button("Zoom out")
                .on_hover_text("Double the visible span without changing the array.")
                .clicked()
                && let Some(v) = &mut self.view
            {
                v.meters_per_point = (v.meters_per_point * 2.).min(1e5);
            }
            if ui
                .add_enabled(
                    self.undo.is_some_and(|(ch, _)| channels.contains(&ch)),
                    Button::new("Undo move").small(),
                )
                .on_hover_text("Restore the coordinates before the last drag.")
                .clicked()
                && let Some((ch, p)) = self.undo.take()
            {
                xy[ch] = p;
                self.selected = ch;
                self.view = None;
                changed = true;
            }
        });
        if channels
            .iter()
            .enumerate()
            .any(|(i, &ch)| channels[..i].iter().any(|&j| xy[j] == xy[ch]))
        {
            ui.colored_label(MUTED, "Select a channel, then drag it out of the stack.");
        }
        changed
    }
}

impl Geometry {
    pub(super) fn layout_plot(
        &mut self,
        ui: &mut Ui,
        labels: &[String],
        channels: &[usize],
    ) -> bool {
        let editable = self.kind == Kind::Custom;
        let snap = editable && self.layout.snap;
        let mut points: Vec<_> = channels.iter().map(|&ch| self.position(ch)).collect();
        let (rect, _) = ui.allocate_exact_size(
            vec2(ui.available_width(), if editable { 222. } else { 180. }),
            Sense::hover(),
        );
        let painter = ui.painter_at(rect);
        let plot = Rect::from_min_max(rect.min + vec2(0., 22.), rect.max);
        let area = plot.shrink2(vec2(26., 20.));
        if area.width() < 10. {
            return false;
        }
        let scale = if self.kind == Kind::Circular {
            let r = self.radius;
            Scale::fit(&[[-r, -r], [r, r]], area)
        } else if editable {
            let view = self.layout.view.filter(|v| {
                points
                    .iter()
                    .all(|&p| plot.shrink(8.).contains(v.project(area, p)))
            });
            let v = view.unwrap_or_else(|| Scale::fit(&points, area));
            self.layout.view = Some(v);
            v
        } else {
            Scale::fit(&points, area)
        };
        painter.text(
            rect.left_top() + vec2(0., 3.),
            Align2::LEFT_TOP,
            if editable && rect.width() >= 335. {
                "PHYSICAL LAYOUT    /    DRAG TO EDIT"
            } else {
                "PHYSICAL LAYOUT"
            },
            FontId::proportional(11.),
            MUTED,
        );
        let step = scale.division();
        let legend = if snap {
            format!("{} snap", units(step / 5., "m"))
        } else {
            format!("{} / div", units(step, "m"))
        };
        painter.text(
            rect.right_top() + vec2(0., 3.),
            Align2::RIGHT_TOP,
            format!("N ↑   E →    {legend}"),
            FontId::monospace(11.),
            MUTED,
        );
        painter.rect_filled(plot, 4., DARK);
        scale.grid(&painter, plot, snap);
        if self.kind == Kind::Circular {
            painter.circle_stroke(
                plot.center(),
                (self.radius / scale.meters_per_point) as f32,
                Stroke::new(1., MUTED),
            );
            for slot in 0..self.count {
                painter.circle_filled(scale.project(area, self.element(slot)), 2.5, MUTED);
            }
        }
        let mut changed = false;
        let mut order: Vec<_> = (0..points.len()).collect();
        // Register the selected handle last so coincident elements can be separated.
        order.sort_by_key(|&i| editable && channels[i] == self.layout.selected);
        let mut highlighted = None;
        for &i in &order {
            let ch = channels[i];
            let pos = scale.project(area, points[i]);
            let sense = if editable {
                Sense::click_and_drag()
            } else {
                Sense::hover()
            };
            let handle = ui.interact(
                Rect::from_center_size(pos, Vec2::splat(21.)),
                ui.id().with(("antenna", ch)),
                sense,
            );
            if handle.hovered() || handle.dragged() {
                highlighted = Some(i);
            }
            if !editable {
                handle.on_hover_text(format!(
                    "{}   E {}   N {}",
                    labels[i],
                    units(points[i][0], "m"),
                    units(points[i][1], "m")
                ));
            } else {
                if handle.clicked() || handle.drag_started_by(PointerButton::Primary) {
                    self.layout.selected = ch;
                }
                if handle.drag_started_by(PointerButton::Primary) {
                    self.layout.undo = Some((ch, points[i]));
                }
                if handle.dragged_by(PointerButton::Primary)
                    && let Some((_, start)) = self.layout.undo.filter(|&(id, _)| id == ch)
                    && let Some(delta) = handle.total_drag_delta()
                {
                    points[i] = scale.moved(area, start, delta, snap);
                    if self.xy[ch] != points[i] {
                        self.xy[ch] = points[i];
                        changed = true;
                        ui.ctx().request_repaint();
                    }
                }
                handle.on_hover_cursor(CursorIcon::Grab);
            }
        }
        let mut used = Vec::new();
        for (j, &i) in order.iter().enumerate().rev() {
            if order[j + 1..].iter().any(|&k| points[k] == points[i]) {
                continue;
            }
            let pos = scale.project(area, points[i]);
            let active =
                highlighted == Some(i) || (editable && channels[i] == self.layout.selected);
            let color = if active { GOLD } else { ICE };
            if active {
                painter.circle_stroke(pos, 8., Stroke::new(1., color));
            }
            painter.circle_filled(pos, 4., color);
            let count = points.iter().filter(|&&p| p == points[i]).count();
            let name = if count > 1 {
                format!("{} +{}", labels[i], count - 1)
            } else {
                labels[i].clone()
            };
            let galley = painter.layout_no_wrap(name, FontId::monospace(11.), color);
            for offset in [vec2(0., -16.), vec2(0., 16.), vec2(29., 0.), vec2(-29., 0.)] {
                let label = Rect::from_center_size(pos + offset, galley.size());
                if plot.contains_rect(label)
                    && !used.iter().any(|r| label.intersects(*r))
                    && !points
                        .iter()
                        .any(|&p| label.expand(6.).contains(scale.project(area, p)))
                {
                    painter.rect_filled(label.expand(1.), 2., DARK);
                    painter.galley(label.min, galley, color);
                    used.push(label.expand(2.));
                    break;
                }
            }
        }
        changed
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
fn drag_selected_coincident_channel_on_a_fixed_grid() {
    let ctx = Context::default();
    let mut g = Geometry::new(&demo_recording());
    g.kind = Kind::Custom;
    g.layout.selected = 2;
    g.layout.snap = true;
    let labels = ["CH0".into(), "CH2".into(), "CH4".into()];
    let frame = |g: &mut Geometry, events| {
        let mut handle = Id::NULL;
        let mut dirty = false;
        let output = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(500., 400.))),
                events,
                ..Default::default()
            },
            |ui| {
                handle = ui.id().with(("antenna", 2usize));
                dirty = g.layout_plot(ui, &labels, &[0, 2, 4]);
            },
        );
        output.drop_without_applying_deltas();
        (ctx.read_response(handle).unwrap().rect.center(), dirty)
    };
    let button = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    let (start, _) = frame(&mut g, vec![]);
    let end = start + vec2(38., -22.);
    frame(&mut g, vec![Event::PointerMoved(start)]);
    frame(&mut g, vec![button(start, true)]);
    assert!(frame(&mut g, vec![Event::PointerMoved(start + vec2(19., -9.))]).1);
    assert!(frame(&mut g, vec![Event::PointerMoved(end)]).1);
    frame(&mut g, vec![button(end, false)]);
    assert_eq!(g.xy[2], [0.08, 0.04]);
    assert_eq!(g.xy[0], [0., 0.]);
    assert_eq!(g.xy[4], [0., 0.]);
    assert_eq!(g.layout.undo, Some((2, [0., 0.])));
}
