use super::*;
use df::Voltage;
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
            Self::Model => "Steering model",
        }
    }
}

struct Pattern {
    low: f64,
    high: f64,
    rows: Vec<Vec<Voltage>>,
}

impl Pattern {
    fn parse(text: &str) -> Result<Self, String> {
        let mut doc: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let low = doc["min_hz"].as_f64().ok_or("Expected min_hz")?;
        let high = doc["max_hz"].as_f64().ok_or("Expected max_hz")?;
        if low <= 0. || high < low {
            return Err("Invalid RF frequency range".into());
        }
        let raw: Vec<Vec<[f64; 2]>> =
            serde_json::from_value(doc["responses"].take()).map_err(|e| e.to_string())?;
        if !(3..=36000).contains(&raw.len()) {
            return Err("Provide 3–36000 evenly spaced azimuths.".into());
        }
        let n = raw[0].len();
        if !(2..=64).contains(&n)
            || raw
                .iter()
                .any(|r| r.len() != n || r.iter().all(|v| *v == [0., 0.]))
        {
            return Err(
                "Each direction needs the same 2–64 element voltages and nonzero energy.".into(),
            );
        }
        let rows = raw
            .into_iter()
            .map(|r| r.into_iter().map(|[re, im]| Voltage::new(re, im)).collect())
            .collect();
        Ok(Self { low, high, rows })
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
    text: String,
    model: Option<Pattern>,
    error: Option<String>,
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
            text: String::new(),
            model: None,
            error: None,
        }
    }

    pub(super) fn specified(&self) -> bool {
        self.kind != Kind::Unspecified
    }

    pub(super) fn selector(&mut self, ui: &mut Ui, open: &mut bool) -> bool {
        let prev = self.kind;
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
                    ui.selectable_value(&mut self.kind, k, k.label());
                }
            });
        if prev != self.kind {
            *open = self.kind != Kind::Unspecified;
        }
        if self.kind != Kind::Unspecified && ui.selectable_label(*open, "Setup").clicked() {
            *open = !*open;
        }
        prev != self.kind
    }

    fn position(&self, ch: usize) -> [f64; 2] {
        let slot = self.slots[ch] as f64;
        let sign = if self.reverse { -1. } else { 1. };
        let (angle, r) = match self.kind {
            Kind::Circular => (
                self.angle + sign * slot * 360. / self.count as f64,
                self.radius,
            ),
            Kind::Linear => (self.angle, sign * slot * self.spacing),
            _ => return self.xy[ch],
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
            if self.kind == Kind::Custom {
                ui.label("Horizontal coordinates in meters relative to a common origin");
                Grid::new("coordinates").show(ui, |ui| {
                    for t in ["Channel", "East (m)", "North (m)"] {
                        ui.colored_label(MUTED, t);
                    }
                    ui.end_row();
                    for (&ch, name) in channels.iter().zip(labels) {
                        ui.label(name);
                        for x in &mut self.xy[ch] {
                            dirty |= ui.add(DragValue::new(x).speed(0.001).range(-1e6..=1e6).max_decimals(8)).changed();
                        }
                        ui.end_row();
                    }
                });
                return;
            }
            if self.kind == Kind::Model {
                ui.label("Paste steering voltages as JSON. Rows start at north and advance clockwise in equal steps over one turn.");
                ScrollArea::vertical().id_salt("model_input").max_height(94.).show(ui, |ui| {
                    ui.add(
                        TextEdit::multiline(&mut self.text)
                            .desired_width(f32::INFINITY)
                            .desired_rows(3)
                            .code_editor()
                            .hint_text(r#"{"min_hz":900000000,"max_hz":930000000,"responses":[[[1,0],[0,1]], …]}"#),
                    );
                });
                ui.horizontal_wrapped(|ui| {
                    if ui.add_enabled(!self.text.trim().is_empty(), Button::new("Load model")).clicked() {
                        match Pattern::parse(&self.text) {
                            Ok(model) => {
                                self.model = Some(model);
                                self.text.clear();
                                self.error = None;
                                dirty = true;
                            }
                            Err(e) => {
                                self.model = None;
                                self.error = Some(e);
                                dirty = true;
                            }
                        }
                    }
                    if let Some(model) = &self.model {
                        ui.colored_label(ICE, format!("Loaded   {} bearings · {} elements · {}–{}", model.rows.len(), model.rows[0].len(), units(model.low, "Hz"), units(model.high, "Hz")));
                    }
                });
                if let Some(err) = &self.error {
                    ui.colored_label(GOLD, err);
                }
            } else {
                let circular = self.kind == Kind::Circular;
                ui.horizontal_wrapped(|ui| {
                    if circular {
                        ui.label("Elements").on_hover_text("Count physical elements, including hidden channels.");
                        dirty |= ui.add(DragValue::new(&mut self.count).range(2..=64)).changed();
                    }
                    let (title, length) = if circular { ("Radius", &mut self.radius) } else { ("Spacing", &mut self.spacing) };
                    ui.label(title);
                    dirty |= ui.add(DragValue::new(length).range(1e-6..=1e6).speed(0.001).max_decimals(8).suffix(" m")).changed();
                    if let Some(f) = hz {
                        let mut wavelengths = *length * f / df::LIGHT_SPEED;
                        if ui
                            .add(DragValue::new(&mut wavelengths).range(1e-6..=1e6).speed(0.001).max_decimals(6).suffix(" λ"))
                            .on_hover_text("Converted to meters at this selection’s RF center. Physical dimensions stay fixed when retuning.")
                            .changed()
                        {
                            *length = wavelengths * df::LIGHT_SPEED / f;
                            dirty = true;
                        }
                    }
                    ui.label(if circular { "Element 1" } else { "Axis" }).on_hover_text("Clockwise from north. Without a known heading the scan is relative to the array.");
                    dirty |= ui.add(DragValue::new(&mut self.angle).range(-360.0..=360.).suffix("°")).changed();
                    dirty |= ui.checkbox(&mut self.reverse, if circular { "Counterclockwise" } else { "Reverse axis" }).changed();
                });
            }
            ui.horizontal_wrapped(|ui| {
                ui.label("Element mapping").on_hover_text("Assign each recorded channel to its one-based physical element number.");
                for (&ch, name) in channels.iter().zip(labels) {
                    ui.label(name);
                    let mut slot = self.slots[ch] + 1;
                    if ui.add(DragValue::new(&mut slot).range(1..=64)).changed() {
                        self.slots[ch] = slot - 1;
                        dirty = true;
                    }
                }
                if ui.small_button("Reset order").clicked() {
                    for (i, s) in self.slots.iter_mut().enumerate() {
                        *s = i;
                    }
                    dirty = true;
                }
            });
        });
        dirty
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
                if used & (1u64 << slot) != 0 {
                    return Err("Assign a different element to each channel.".into());
                }
                used |= 1u64 << slot;
            }
        }
        if self.kind == Kind::Model {
            let model = self
                .model
                .as_ref()
                .ok_or("Load a steering model in Setup.")?;
            if !(model.low..=model.high).contains(&hz) {
                return Err("Selected RF center is outside the model range.".into());
            }
            if channels
                .iter()
                .any(|&ch| self.slots[ch] >= model.rows[0].len())
            {
                return Err("Check element mapping against the loaded model.".into());
            }
            return Ok(Array::Responses(
                model
                    .rows
                    .iter()
                    .map(|r| channels.iter().map(|&ch| r[self.slots[ch]]).collect())
                    .collect(),
            ));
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
        g.xy = (0..5).map(|i| g.position(i)).collect();
        g.kind = Kind::Custom;
        assert_eq!(g.build(subset, hz).unwrap(), uca);
        assert!(g.build(subset, None).is_err());
        g.xy[4] = g.xy[0];
        assert!(g.build(subset, hz).is_err());
        g.kind = Kind::Linear;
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

    #[test]
    fn steering_model_follows_mapping_and_rf_range() {
        let mut g = Geometry::new(&demo_recording());
        g.kind = Kind::Model;
        let text = r#"{"min_hz":900000000,"max_hz":930000000,"responses":[
            [[1,0],[1,0]],[[1,0],[0,1]],[[1,0],[1,0]],[[1,0],[0,-1]]
        ]}"#;
        g.model = Some(Pattern::parse(text).unwrap());
        assert!(g.build(&[0, 2], Some(915e6)).is_err());
        g.slots[0] = 1;
        g.slots[2] = 0;
        assert!(g.build(&[0, 2], Some(890e6)).is_err());
        let Array::Responses(rows) = g.build(&[0, 2], Some(915e6)).unwrap() else {
            panic!()
        };
        assert_eq!(rows[1], [Voltage::I, Voltage::ONE]);
        assert!(Pattern::parse(&text.replace("[0,1]", "[0,1],[1,0]")).is_err());
        assert!(Pattern::parse("{}").is_err());
    }
}
