//! Zero-lag complex correlation. Rows are targets, columns are references.
use super::*;
use df::Voltage;

// Clockwise around a roughly constant-lightness OKLCH circle in 45° steps.
// Endpoints share a color so phase wrapping has no visual seam.
const PHASE: [Color32; 8] = [
    Color32::from_rgb(254, 140, 150), // ±180°
    Color32::from_rgb(234, 138, 227),
    Color32::from_rgb(171, 167, 254), // −90°
    Color32::from_rgb(88, 189, 254),
    Color32::from_rgb(54, 202, 202), // 0°
    Color32::from_rgb(90, 206, 122),
    Color32::from_rgb(193, 183, 53), // +90°
    Color32::from_rgb(251, 151, 54),
];

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Display {
    Complex,
    Magnitude,
    Phase,
}

impl Display {
    fn color(self, z: Voltage) -> Color32 {
        let magnitude = z.norm();
        let strength = magnitude.min(1.) as f32;
        if self == Self::Magnitude {
            return PANEL.lerp_to_gamma(ICE, strength);
        }
        if magnitude < 1e-6 {
            return PANEL;
        }
        let step = (z.arg().to_degrees() + 180.) / 45.;
        let i = step as usize % PHASE.len();
        let hue = PHASE[i].lerp_to_gamma(PHASE[(i + 1) % PHASE.len()], step.fract() as f32);
        match self {
            Self::Complex => PANEL.lerp_to_gamma(hue, strength),
            _ => hue,
        }
    }

    fn cell_labels(self, p: &Painter, rect: Rect, z: Voltage, ink: Color32) {
        let width = rect.width();
        let text = |dy, value: String| {
            p.text(
                rect.center() + vec2(0., dy),
                Align2::CENTER_CENTER,
                value,
                FontId::monospace(11.),
                ink,
            );
        };
        let offset = if self == Self::Complex { 7. } else { 0. };
        let magnitude = z.norm();
        if self != Self::Magnitude {
            let angle = if width >= 52. || magnitude < 1e-6 {
                plots::phase(z)
            } else {
                format!("{}°", z.arg().to_degrees().round() as i32)
            };
            text(-offset, angle);
        }
        if self != Self::Phase {
            // Preserve the small departures from unity in the narrowband demo.
            let digits = if width >= 60. && magnitude >= 0.99995 {
                6
            } else if width >= 52. {
                4
            } else {
                2
            };
            text(offset, format!("{magnitude:.digits$}"));
        }
    }

    pub(super) fn show(&mut self, ui: &mut Ui, m: &Modes, labels: &[String]) {
        controls::inset().inner_margin(9).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().button_padding = vec2(6., 3.);
                ui.label(RichText::new("ZERO-LAG CORRELATION").size(11.).strong().color(MUTED))
                    .on_hover_text("Each row is a target, each column a reference. Hover for more precision.");
                for (mode, label, hint) in [
                    (Self::Complex, "Complex", "Hue shows phase. Brighter cells have stronger correlation."),
                    (Self::Magnitude, "Magnitude", "Normalized correlation magnitude, from zero to one."),
                    (Self::Phase, "Phase", "Row phase minus column phase, independent of magnitude. Weak pairs can have unstable phase."),
                ] {
                    controls::segment(ui, self, mode, label).on_hover_text(hint);
                }
            });
            self.grid(ui, m, labels);
        });
    }

    fn grid(self, ui: &mut Ui, m: &Modes, labels: &[String]) {
        let size = (ui.available_width() - 60.).clamp(1., 352.);
        let cell = size / labels.len() as f32;
        let (r, res) =
            ui.allocate_exact_size(vec2(ui.available_width(), size + 28.), Sense::hover());
        let origin = pos2(r.center().x - size * 0.5 + 15., r.top() + 24.);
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
                origin + vec2(-6., center),
                Align2::RIGHT_CENTER,
                label,
                font.clone(),
                MUTED,
            );
            for (j, reference) in labels.iter().enumerate() {
                let z = m.correlation(i, j);
                let rect = Rect::from_min_size(
                    origin + vec2(j as f32, i as f32) * cell,
                    Vec2::splat(cell),
                )
                .shrink(1.);
                let color = self.color(z);
                p.rect_filled(rect, 4., color);
                if cell >= 34. {
                    let ink = if color.intensity() > 0.47 {
                        DARK
                    } else {
                        PAPER
                    };
                    self.cell_labels(p, rect, z, ink);
                }
                if res.hover_pos().is_some_and(|pos| rect.contains(pos)) {
                    p.rect_stroke(rect, 4., Stroke::new(1.5, PAPER), StrokeKind::Inside);
                    res.clone().on_hover_ui_at_pointer(|ui| {
                        ui.strong(format!("{label} relative to {reference}"));
                        ui.monospace(format!(
                            "|r|  {:.7}    Phase  {}",
                            z.norm(),
                            plots::phase(z)
                        ));
                        ui.monospace(format!("Re  {:+.6}    Im  {:+.6}", z.re, z.im));
                        if z.norm() < 0.1 {
                            ui.colored_label(GOLD, "Weak correlation. Phase may be unstable.");
                        }
                    });
                }
            }
        }
        self.legend(ui, origin.x, size);
    }

    fn legend(self, ui: &mut Ui, left: f32, width: f32) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.), Sense::hover());
        let p = ui.painter();
        let mut ramp = epaint::Mesh::default();
        let steps = if self == Self::Magnitude {
            1
        } else {
            PHASE.len()
        };
        for i in 0..=steps {
            let x = left + width * i as f32 / steps as f32;
            let color = match self {
                Self::Magnitude if i == 0 => PANEL,
                Self::Magnitude => ICE,
                _ => PHASE[i % PHASE.len()],
            };
            ramp.colored_vertex(pos2(x, r.top()), color);
            ramp.colored_vertex(pos2(x, r.top() + 8.), color);
            if i > 0 {
                let k = (2 * i) as u32;
                ramp.add_triangle(k - 2, k - 1, k);
                ramp.add_triangle(k, k - 1, k + 1);
            }
        }
        p.add(ramp);
        let ticks = if self == Self::Magnitude {
            ["0", "0.25", "0.5", "0.75", "1"]
        } else {
            ["−180°", "−90°", "0°", "+90°", "+180°"]
        };
        for (i, text) in ticks.iter().enumerate() {
            let pos = pos2(left + width * i as f32 / 4., r.top() + 18.);
            p.text(
                pos,
                Align2::CENTER_CENTER,
                text,
                FontId::monospace(11.),
                MUTED,
            );
        }
        ui.colored_label(
            MUTED,
            match self {
                Self::Complex => "Hue shows row − column phase. Brightness shows |r|.",
                Self::Phase => "Row − column phase. Hover to check magnitude.",
                Self::Magnitude => "Correlation magnitude |r|, independent of phase.",
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phase_wraps_and_only_complex_combines_phase_and_strength() {
        let weak = Voltage::I * 0.25;
        assert_eq!(
            Display::Phase.color(Voltage::new(-1., -0.)),
            Display::Phase.color(Voltage::new(-1., 0.))
        );
        assert_eq!(Display::Phase.color(Voltage::I), PHASE[6]);
        assert_eq!(Display::Phase.color(weak), Display::Phase.color(Voltage::I));
        assert_ne!(
            Display::Complex.color(weak),
            Display::Complex.color(weak.conj())
        );
        assert_eq!(
            Display::Magnitude.color(weak),
            Display::Magnitude.color(weak.conj())
        );
        assert!(
            Display::Complex.color(weak).intensity()
                < Display::Complex.color(Voltage::I).intensity()
        );
        assert_eq!(Display::Phase.color(Voltage::ZERO), PANEL);
        assert_eq!(Display::Complex.color(Voltage::ZERO), PANEL);
    }
}
