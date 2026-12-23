mod layout;
use super::*;
use manifold::Manifold;
use sigmund_core::recording::Demo;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Unspecified,
    Circular,
    Linear,
    Custom,
    Model,
}
impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::Unspecified => "Unspecified",
            Self::Circular => "Circular · UCA",
            Self::Linear => "Linear · ULA",
            Self::Custom => "Custom positions",
            Self::Model => "Custom manifold",
        }
    }
}

pub(super) struct Geometry {
    kind: Kind,
    count: usize,
    radius: f64,
    spacing: f64,
    angle: f64,
    reverse: bool,
    // Physical element numbers, independent of visibility and reference.
    slots: Vec<usize>,
    xy: Vec<[f64; 2]>,
    layout: layout::Editor,
    model: Manifold,
}

impl Geometry {
    pub(super) fn new(info: &Recording) -> Self {
        let demo = info.is_demo() && info.name == Demo::Uca.name();
        let count = info.channels.len();
        Self {
            kind: if demo {
                Kind::Circular
            } else {
                Kind::Unspecified
            },
            count,
            radius: if demo {
                0.4 * df::LIGHT_SPEED / 915e6
            } else {
                0.1
            },
            spacing: 0.1,
            angle: 0.,
            reverse: false,
            slots: (0..count).collect(),
            xy: vec![[0., 0.]; count],
            layout: layout::Editor::default(),
            model: Manifold::default(),
        }
    }

    #[cfg(test)]
    pub(super) fn demo_model(&mut self) {
        self.kind = Kind::Model;
        self.model.demo();
    }

    pub(super) fn specified(&self) -> bool {
        self.kind != Kind::Unspecified
    }

    pub(super) fn selector(&mut self, ui: &mut Ui, open: &mut bool) -> bool {
        let mut next = self.kind;
        ui.label("Array");
        ComboBox::from_id_salt("layout")
            .width(146.)
            .selected_text(self.kind.label())
            .show_ui(ui, |ui| {
                for k in [
                    Kind::Unspecified,
                    Kind::Circular,
                    Kind::Linear,
                    Kind::Custom,
                    Kind::Model,
                ] {
                    ui.selectable_value(&mut next, k, k.label());
                }
            });
        let switched = next != self.kind;
        if switched {
            self.switch(next);
            *open = self.kind != Kind::Unspecified;
        }
        if self.kind != Kind::Unspecified && ui.selectable_label(*open, "Setup").clicked() {
            *open = !*open;
        }
        let changed = self.kind == Kind::Model && self.model.toolbar(ui, open);
        changed || switched
    }

    fn switch(&mut self, next: Kind) {
        // Seed a new custom layout from a parametric one exactly once. Preserve
        // the physical channel assignments, including channels currently hidden.
        if next == Kind::Custom && !self.layout.initialized {
            if matches!(self.kind, Kind::Circular | Kind::Linear) {
                self.xy = (0..self.xy.len()).map(|ch| self.position(ch)).collect();
            }
            self.layout.initialized = true;
        }
        self.kind = next;
    }

    pub(super) fn status(&self, ui: &mut Ui, hz: Option<f64>) {
        if self.kind == Kind::Model {
            self.model.status(ui, hz);
        }
    }

    fn position(&self, ch: usize) -> [f64; 2] {
        if self.kind == Kind::Custom {
            return self.xy[ch];
        }
        self.element(self.slots[ch])
    }

    fn element(&self, slot: usize) -> [f64; 2] {
        let slot = slot as f64;
        let sign = if self.reverse { -1. } else { 1. };
        let (angle, r) = match self.kind {
            Kind::Circular => (
                self.angle + sign * slot * 360. / self.count as f64,
                self.radius,
            ),
            Kind::Linear => (self.angle, sign * slot * self.spacing),
            _ => unreachable!("Only parametric arrays have numbered positions"),
        };
        let (e, n) = angle.to_radians().sin_cos();
        [e * r, n * r]
    }

    pub(super) fn edit(
        &mut self,
        ui: &mut Ui,
        labels: &[String],
        channels: &[usize],
        hz: Option<f64>,
    ) -> bool {
        let mut dirty = false;
        controls::inset().inner_margin(9).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            if self.kind == Kind::Model {
                dirty |= self.model.edit(ui);
                if self.model.loaded() {
                    dirty |= self.mapping(ui, labels, channels);
                    self.model.inspect(ui, hz, &self.mapped(channels));
                }
            } else if ui.available_width() >= 665. {
                ui.columns(2, |cols| {
                    dirty |= self.parameters(&mut cols[0], labels, channels, hz);
                    dirty |= self.layout_plot(&mut cols[1], labels, channels);
                });
            } else {
                dirty |= self.parameters(ui, labels, channels, hz);
                ui.separator();
                dirty |= self.layout_plot(ui, labels, channels);
            }
        });
        dirty
    }

    fn parameters(
        &mut self,
        ui: &mut Ui,
        labels: &[String],
        channels: &[usize],
        hz: Option<f64>,
    ) -> bool {
        if self.kind == Kind::Custom {
            return self.layout.table(ui, labels, channels, &mut self.xy);
        }
        let mut dirty = false;
        let circular = self.kind == Kind::Circular;
        ui.horizontal_wrapped(|ui| {
            if circular {
                ui.label("Elements").on_hover_text("Count physical elements, including hidden channels.");
                dirty |= ui.add(DragValue::new(&mut self.count).range(2..=64)).changed();
            }
            let (title, length) = if circular {
                ("Radius", &mut self.radius)
            } else {
                ("Spacing", &mut self.spacing)
            };
            ui.label(title);
            dirty |= ui.add(DragValue::new(length).range(1e-6..=1e6).speed(0.001).max_decimals(8).suffix(" m")).changed();
            if let Some(f) = hz {
                let mut wavelengths = *length * f / df::LIGHT_SPEED;
                if ui.add(DragValue::new(&mut wavelengths).range(1e-6..=1e6).speed(0.001).max_decimals(6).suffix(" λ"))
                    .on_hover_text("Converted to meters at this selection’s RF center. Physical dimensions stay fixed when retuning.")
                    .changed()
                {
                    *length = wavelengths * df::LIGHT_SPEED / f;
                    dirty = true;
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(if circular { "Element 1" } else { "Axis" }).on_hover_text("Clockwise from north. Without a known heading the scan is relative to the array.");
            dirty |= ui.add(DragValue::new(&mut self.angle).range(-360.0..=360.).suffix("°")).changed();
            dirty |= ui.checkbox(&mut self.reverse, if circular { "Counterclockwise" } else { "Reverse axis" }).changed();
        });
        ui.separator();
        dirty | self.mapping(ui, labels, channels)
    }

    fn mapping(&mut self, ui: &mut Ui, labels: &[String], channels: &[usize]) -> bool {
        let mut dirty = false;
        ui.horizontal_wrapped(|ui| {
            ui.label("Element mapping").on_hover_text(
                "Assign each recorded channel to its one-based physical element number.",
            );
            if ui.small_button("Reset order").clicked() {
                for (i, s) in self.slots.iter_mut().enumerate() {
                    *s = i;
                }
                dirty = true;
            }
        });
        ui.horizontal_wrapped(|ui| {
            for (&ch, name) in channels.iter().zip(labels) {
                let width = if self.kind == Kind::Model { 110. } else { 82. };
                if ui.available_size_before_wrap().x < width {
                    ui.end_row();
                }
                ui.label(name);
                if self.kind == Kind::Model {
                    dirty |= self.model.map(ui, ch, &mut self.slots[ch]);
                    continue;
                }
                let mut slot = self.slots[ch] + 1;
                if ui.add(DragValue::new(&mut slot).range(1..=64)).changed() {
                    self.slots[ch] = slot - 1;
                    dirty = true;
                }
            }
        });

        dirty
    }

    fn mapped(&self, channels: &[usize]) -> Vec<usize> {
        channels.iter().map(|&ch| self.slots[ch]).collect()
    }

    pub(super) fn response(
        &self,
        channels: &[usize],
        hz: Option<f64>,
    ) -> Option<Result<Array, String>> {
        if self.kind == Kind::Unspecified {
            return None;
        }
        Some(self.build(channels, hz))
    }

    fn build(&self, channels: &[usize], hz: Option<f64>) -> Result<Array, String> {
        let hz = hz.ok_or("MUSIC needs matching known centers and a positive RF frequency.")?;
        if self.kind != Kind::Custom {
            let mut used = 0u64;
            for &ch in channels {
                let slot = self.slots[ch];
                if self.kind == Kind::Circular && slot >= self.count {
                    return Err("Element number exceeds the physical array size.".into());
                }
                if slot >= 64 {
                    return Err("Element numbers must be in 1–64.".into());
                }
                if used & (1u64 << slot) != 0 {
                    return Err("Assign a different element to each channel.".into());
                }
                used |= 1u64 << slot;
            }
        }
        if self.kind == Kind::Model {
            return self.model.build(&self.mapped(channels), hz);
        }
        let points: Vec<_> = channels.iter().map(|&ch| self.position(ch)).collect();
        if points
            .iter()
            .enumerate()
            .any(|(i, p)| points[..i].contains(p))
        {
            return Err("Set distinct coordinates for the visible antennas.".into());
        }
        Ok(Array::Positions(points))
    }
}

pub(super) fn warnings(ui: &mut Ui, points: &[[f64; 2]], hz: f64, width: f64) {
    let mut diameter: f64 = 0.;
    let mut widest_gap: f64 = 0.;
    for (i, [x, y]) in points.iter().enumerate() {
        let mut nearest = f64::INFINITY;
        for (j, [a, b]) in points.iter().enumerate() {
            if i == j {
                continue;
            }
            let dist = (x - a).hypot(y - b);
            diameter = diameter.max(dist);
            nearest = nearest.min(dist);
        }
        widest_gap = widest_gap.max(nearest);
    }
    let [x, y] = points[0];
    let [a, b] = points[1];
    if points
        .iter()
        .all(|[p, q]| ((p - x) * (b - y) - (q - y) * (a - x)).abs() < 1e-9 * diameter * diameter)
    {
        ui.colored_label(
            GOLD,
            "Linear aperture. Mirror bearings across the array axis are indistinguishable.",
        );
    }
    if widest_gap * hz > df::LIGHT_SPEED * 0.5 {
        ui.colored_label(GOLD, "An element is more than half a wavelength from its nearest neighbor. Check for spatial aliases.");
    }
    if width * diameter / df::LIGHT_SPEED > 0.1 {
        ui.colored_label(
            GOLD,
            "Phase can vary significantly across this band. Select a narrower signal.",
        );
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn layouts_keep_physical_elements_and_validate_frequency() {
        let mut g = Geometry::new(&demo_recording());
        let hz = Some(915e6);
        let subset = &[0, 2, 4];
        let uca = g.build(subset, hz).unwrap();
        assert!(g.kind == Kind::Circular);
        assert!(g.position(0)[1] > 0. && g.position(1)[0] > 0.);
        g.reverse = true;
        assert!(g.position(1)[0] < 0.);
        g.reverse = false;
        g.switch(Kind::Custom);
        assert_eq!(g.build(subset, hz).unwrap(), uca);
        assert!(g.build(subset, None).is_err());
        g.xy[4] = g.xy[0];
        assert!(g.build(subset, hz).is_err());
        g.switch(Kind::Circular);
        g.switch(Kind::Custom);
        assert_eq!(g.xy[4], g.xy[0]);
        g.switch(Kind::Linear);
        g.spacing = 0.125;
        assert_eq!(
            g.build(subset, hz).unwrap(),
            Array::Positions(vec![[0., 0.], [0., 0.25], [0., 0.5]])
        );
        g.slots[2] = 0;
        assert!(g.build(subset, hz).is_err());
        g.kind = Kind::Unspecified;
        assert!(g.response(subset, hz).is_none());
    }
}
