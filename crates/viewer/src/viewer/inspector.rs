use super::*;
use controls::heading;

impl Scope {
    pub(super) fn inspector(&mut self, ui: &mut Ui) {
        ui.spacing_mut().interact_size.y = 19.;
        ui.spacing_mut().item_spacing.y = 4.;
        ui.spacing_mut().slider_width = (ui.available_width() - 110.).max(85.);
        heading(ui, Icon::Spectrum, "SPECTRUM");
        ui.spacing_mut().button_padding = vec2(8., 4.);
        ui.horizontal(|ui| {
            ui.add_sized([70., 22.], Label::new("FFT size").halign(Align::LEFT));
            ComboBox::from_id_salt("fft")
                .width(ui.available_width())
                .selected_text(self.cfg.n.to_string())
                .show_ui(ui, |ui| {
                    for n in [256, 512, 1024, 2048, 4096, 8192] {
                        ui.selectable_value(&mut self.cfg.n, n, n.to_string());
                    }
                });
        });
        ui.horizontal(|ui| {
            ui.add_sized([70., 22.], Label::new("Window").halign(Align::LEFT));
            ComboBox::from_id_salt("window")
                .width(ui.available_width())
                .selected_text(WINDOWS[self.cfg.window])
                .show_ui(ui, |ui| {
                    for (n, label) in WINDOWS.iter().enumerate() {
                        ui.selectable_value(&mut self.cfg.window, n, *label);
                    }
                });
        });
        ui.horizontal(|ui| {
            ui.add_sized([70., 22.], Label::new("Overlap").halign(Align::LEFT));
            ui.spacing_mut().item_spacing.x = 2.;
            for (o, label) in [(1, "0%"), (2, "50%"), (4, "75%")] {
                controls::segment(ui, &mut self.cfg.overlap, o, label);
            }
        });
        readout(
            ui,
            "Bin width",
            units(self.info.rate / self.cfg.n as f64, "Hz"),
        );
        heading(ui, Icon::Display, "DISPLAY   /   dBFS");
        ui.scope(|ui| {
            ui.visuals_mut().selection.bg_fill = Color32::from_rgb(48, 145, 166);
            ui.visuals_mut().widgets.inactive.fg_stroke = Stroke::new(1.7, ICE);
            ui.add(
                Slider::new(&mut self.ceiling, -70.0..=10.)
                    .integer()
                    .text("Top"),
            );
            ui.add(
                Slider::new(&mut self.floor, -160.0..=-71.)
                    .integer()
                    .text("Floor"),
            );
        });
        heading(ui, Icon::Cursor, "CURSOR");
        let channel = &self.info.channels[self.active];
        let t = self.cursor.time as u64;
        let freq = channel
            .captures
            .iter()
            .rev()
            .find(|c| c.start <= t)
            .and_then(|c| c.freq);
        let offset = self.cursor.freq * self.info.rate;
        let probe = self.probe();
        let level = self
            .trace
            .as_ref()
            .filter(|tr| tr.probe == probe && t < channel.len)
            .map(|tr| {
                let bin = (((self.cursor.freq + 0.5) * tr.spectrum.len() as f64).round() as usize)
                    .min(tr.spectrum.len() - 1);
                format!("{:.2} dBFS", tr.spectrum[bin])
            })
            .unwrap_or_else(|| "…".into());
        controls::inset()
            .inner_margin(Margin::symmetric(10, 7))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                readout(
                    ui,
                    "Sample",
                    if t < channel.len {
                        (channel.offset + t).to_string()
                    } else {
                        "—".into()
                    },
                );
                readout(ui, "Time", units(self.cursor.time / self.info.rate, "s"));
                readout(
                    ui,
                    if freq.is_some() {
                        "Frequency"
                    } else {
                        "Offset"
                    },
                    units(freq.unwrap_or(0.) + offset, "Hz"),
                );
                readout(
                    ui,
                    "Level",
                    if t < channel.len {
                        level.clone()
                    } else {
                        "—".into()
                    },
                );
                let peak = self
                    .trace
                    .as_ref()
                    .filter(|tr| tr.probe == probe && t < channel.len)
                    .and_then(|tr| {
                        tr.spectrum
                            .iter()
                            .enumerate()
                            .max_by(|a, b| a.1.total_cmp(b.1))
                    });
                let (frequency, power) = peak.map_or_else(
                    || ("…".into(), "…".into()),
                    |(i, db)| {
                        let hz = (i as f64 / probe.cfg.n as f64 - 0.5) * self.info.rate;
                        (units(hz, "Hz"), format!("{db:.2} dBFS"))
                    },
                );
                readout(ui, "Peak offset", frequency);
                readout(ui, "Peak level", power);
            });
        if let Some([a, b]) = self.selection {
            heading(ui, Icon::Focus, "SELECTION");
            let (start, end) = sample_interval([a, b]);
            readout(
                ui,
                "Duration",
                units((end - start) as f64 / self.info.rate, "s"),
            );
            readout(
                ui,
                "Bandwidth",
                units((a.freq - b.freq).abs() * self.info.rate, "Hz"),
            );
            if ui.button("Clear selection").clicked() {
                self.selection = None;
                self.tuned = false;
            }
        }
        if ui
            .add_enabled_ui(t < channel.len && level != "…", |ui| {
                action(ui, Icon::Copy, "Copy readings", false)
            })
            .inner
            .clicked()
        {
            ui.ctx().copy_text(format!(
                "Channel {}\nTime {:.9} s\nOffset {:.3} Hz\nLevel {level}",
                self.active + 1,
                self.cursor.time / self.info.rate,
                offset
            ));
        }
        heading(ui, Icon::Channels, "CHANNELS");
        for index in 0..self.info.channels.len() {
            ui.horizontal(|ui| {
                let mut checked = self.visible.contains(&index);
                if ui.checkbox(&mut checked, "").changed() {
                    if checked {
                        self.select(index);
                    } else if self.visible.len() > 1 {
                        self.visible.retain(|&ch| ch != index);
                        if self.active == index {
                            self.active = self.visible[0];
                        }
                    }
                }
                let ch = &self.info.channels[index];
                if ui
                    .add(Button::selectable(index == self.active, &ch.name).truncate())
                    .on_hover_text(format!("{}\n{}", ch.name, ch.datatype))
                    .clicked()
                {
                    self.select(index);
                }
            });
        }
    }
}

fn readout(ui: &mut Ui, key: &str, value: String) {
    ui.horizontal(|ui| {
        ui.colored_label(MUTED, key);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.monospace(value);
        });
    });
}
