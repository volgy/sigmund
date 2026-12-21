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
        let cap = channel.capture(t);
        let freq = cap.and_then(|c| c.freq);
        let offset = self.cursor.freq * self.info.rate;
        let probe = self.probe();
        let level = self
            .trace
            .as_ref()
            .filter(|tr| tr.probe == probe && cap.is_some())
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
                    if let Some(c) = cap {
                        (channel.offset + c.frame(t)).to_string()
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
                    if cap.is_some() {
                        level.clone()
                    } else {
                        "—".into()
                    },
                );
                let peak = self
                    .trace
                    .as_ref()
                    .filter(|tr| tr.probe == probe && cap.is_some())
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
            .add_enabled_ui(cap.is_some() && level != "…", |ui| {
                action(ui, Icon::Copy, "Copy readings", false)
            })
            .inner
            .clicked()
        {
            let name = if self.info.is_demo() {
                channel.name.clone()
            } else {
                format!("Channel {}", self.active + 1)
            };
            ui.ctx().copy_text(format!(
                "{name}\nTime {:.9} s\nOffset {:.3} Hz\nLevel {level}",
                self.cursor.time / self.info.rate,
                offset
            ));
        }
        heading(ui, Icon::Channels, "CHANNELS");
        let mut first = 0;
        for group in 0..self.groups.len() {
            let (path, count) = &self.groups[group];
            let count = *count;
            let collection = path.ends_with(".sigmf-collection");
            let removable = self.groups.len() > 1;
            if count > 1 && !path.is_empty() {
                let name = std::path::Path::new(path)
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy();
                ui.add_space(2.);
                ui.horizontal(|ui| {
                    let kind = if collection { "SET · " } else { "" };
                    ui.label(
                        RichText::new(format!("{kind}{count} CH"))
                            .monospace()
                            .size(10.5)
                            .color(MUTED),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if removable
                            && ui
                                .small_button("×")
                                .on_hover_text(format!(
                                    "Remove {name} and all {count} channels from the view"
                                ))
                                .clicked()
                        {
                            self.remove = Some(group);
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.add(
                                Label::new(RichText::new(name.as_ref()).strong().color(PAPER))
                                    .truncate(),
                            )
                            .on_hover_text(path);
                        });
                    });
                });
                let body = Frame::new()
                    .inner_margin(Margin::symmetric(12, 0))
                    .show(ui, |ui| {
                        for index in first..first + count {
                            self.channel_row(ui, index, None, !collection);
                        }
                    });
                let rect = body.response.rect;
                ui.painter().vline(
                    rect.left() + 4.,
                    rect.y_range(),
                    Stroke::new(1.5, Color32::from_rgb(42, 94, 108)),
                );
            } else {
                for index in first..first + count {
                    self.channel_row(ui, index, removable.then_some(group), false);
                }
            }
            first += count;
        }
    }

    fn channel_row(&mut self, ui: &mut Ui, index: usize, remove: Option<usize>, numbered: bool) {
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
            let label = if numbered {
                self.channel_label(index)
            } else {
                ch.name.clone()
            };
            let name = |ui: &mut Ui| {
                ui.add(Button::selectable(index == self.active, label).truncate())
                    .on_hover_text(format!("{}\n{}", ch.name, ch.datatype))
            };
            let selected = if let Some(group) = remove {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .small_button("×")
                        .on_hover_text("Remove recording from view")
                        .clicked()
                    {
                        self.remove = Some(group);
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), name)
                        .inner
                })
                .inner
            } else {
                name(ui)
            };
            if selected.clicked() {
                self.select(index);
            }
        });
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
