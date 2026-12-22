//! Shared pointer navigation for the spectrogram and its two rulers.
use super::*;
use eframe::egui::{Response, os::OperatingSystem};

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Surface {
    #[default]
    Plot,
    Time,
    Frequency,
    Overview,
}

impl Surface {
    fn hint(self, os: OperatingSystem) -> String {
        let (alt, cmd) = match os {
            OperatingSystem::Mac | OperatingSystem::IOS => ("Option", "Cmd"),
            _ => ("Alt", "Ctrl"),
        };
        let pan = format!("Right-drag or {cmd}+drag to pan");
        match self {
            Self::Plot => format!(
                "Scroll to zoom time  ·  {alt}+scroll for frequency  ·  {pan}  ·  Drag to select"
            ),
            Self::Time => format!("Scroll to zoom time  ·  {pan} time  ·  Drag to select time"),
            Self::Frequency => {
                format!("Scroll to zoom frequency  ·  {pan} frequency  ·  Drag to select a band")
            }
            Self::Overview => "Click or drag to jump through the recording".into(),
        }
    }

    pub(super) fn status(self, ui: &mut Ui) {
        let width = ui.available_width();
        if width < 40. {
            return;
        }
        let os = ui.ctx().os();
        let text = if width < 300. {
            match self {
                Self::Plot => "Plot controls",
                Self::Time => "Time ruler controls",
                Self::Frequency => "Frequency ruler controls",
                Self::Overview => "Overview controls",
            }
            .to_owned()
        } else {
            self.hint(os)
        };
        ui.add(Label::new(RichText::new(text).color(MUTED)).truncate().show_tooltip_when_elided(false))
            .on_hover_ui(|ui| {
                ui.label(Self::Plot.hint(os));
                ui.label("On a ruler, scroll zooms that axis. The same pan gestures move along it. Drag to select.");
            });
    }
}

impl Scope {
    /// Return true when a pan owns this gesture, before any selection handling.
    pub(super) fn navigate(&mut self, response: &Response, rect: Rect, surface: Surface) -> bool {
        if response.hovered() || response.dragged() {
            self.nav_surface = surface;
        }
        // Choose once at press, even if the modifier is released before
        // the pointer crosses the drag threshold. egui captures the widget.
        if response.is_pointer_button_down_on()
            && let Some((button, modifiers)) = response.ctx.input(|i| {
                i.events.iter().find_map(|event| match event {
                    Event::PointerButton {
                        pressed: true,
                        button,
                        modifiers,
                        ..
                    } => Some((*button, *modifiers)),
                    _ => None,
                })
            })
        {
            self.drag = match button {
                PointerButton::Secondary => Drag::Pan(self.view),
                PointerButton::Primary if modifiers.command => Drag::Pan(self.view),
                _ => Drag::New,
            };
        }
        if let Drag::Pan(origin) = self.drag
            && (response.dragged() || response.is_pointer_button_down_on())
        {
            response.ctx.set_cursor_icon(CursorIcon::Grabbing);
            if let Some(delta) = response.total_drag_delta() {
                // Measure from the press so even sub-bin trackpad motion accumulates.
                if surface != Surface::Frequency {
                    self.view.start =
                        origin.start - f64::from(delta.x / rect.width()) * origin.span;
                }
                if surface != Surface::Time {
                    self.view.low = origin.low + f64::from(delta.y / rect.height()) * origin.band;
                }
                self.view.clamp(self.info.len, self.cfg.n);
            }
            return true;
        }
        if response.dragged() || response.is_pointer_button_down_on() {
            return false;
        }
        let Some(pos) = response.hover_pos() else {
            return false;
        };
        let (scroll, zoom, wheel_alt) = response.ctx.input(|i| {
            let alt = i.events.iter().rev().find_map(|event| match event {
                Event::MouseWheel { modifiers, .. } => Some(modifiers.alt),
                Event::Zoom(_) => Some(i.modifiers.alt),
                _ => None,
            });
            (i.smooth_scroll_delta, i.zoom_delta(), alt)
        });
        // Keep the smoothed tail of a wheel event on its original axis
        // even when the user releases Option/Alt immediately.
        if let Some(alt) = wheel_alt {
            self.frequency_scroll =
                surface == Surface::Frequency || (surface == Surface::Plot && alt);
        }
        if scroll == Vec2::ZERO && zoom == 1. {
            return false;
        }
        if self.frequency_scroll {
            if surface == Surface::Time {
                return false;
            }
            self.wheel += scroll.y + zoom.ln() / 0.006;
            if self.wheel.abs() < 32. {
                return false;
            }
            let factor = if self.wheel > 0. { 0.5 } else { 2. };
            self.wheel = 0.;
            let v = ((rect.bottom() - pos.y) / rect.height()).clamp(0., 1.) as f64;
            let old = self.view.band;
            self.view.band = (old * factor).clamp(HEIGHT as f64 / self.cfg.n as f64, 1.);
            self.view.low += v * (old - self.view.band);
        } else if surface != Surface::Frequency {
            let u = ((pos.x - rect.left()) / rect.width()).clamp(0., 1.) as f64;
            let factor = (-scroll.y as f64 * 0.006).exp() / zoom as f64;
            self.view.zoom(u, factor, self.info.len);
            self.view.start -= f64::from(scroll.x / rect.width()) * self.view.span;
        }
        self.view.clamp(self.info.len, self.cfg.n);
        false
    }
}

#[cfg(test)]
#[test]
fn status_names_the_platform_modifiers_and_the_hovered_axis() {
    for (os, alt, cmd) in [
        (OperatingSystem::Mac, "Option", "Cmd"),
        (OperatingSystem::Windows, "Alt", "Ctrl"),
        (OperatingSystem::Nix, "Alt", "Ctrl"),
    ] {
        let plot = Surface::Plot.hint(os);
        assert!(plot.contains(alt) && plot.contains(cmd));
        for (surface, axis) in [(Surface::Time, "time"), (Surface::Frequency, "frequency")] {
            let hint = surface.hint(os);
            assert!(hint.contains(axis) && hint.contains(cmd) && !hint.contains(alt));
        }
    }
}
