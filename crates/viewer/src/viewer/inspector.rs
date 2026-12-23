use super::*;
use controls::heading;

impl Scope {
    fn cursor_readout(&self, ui: &mut Ui) {
        let channel = &self.info.channels[self.active];
        let t = self.cursor.time as u64;
        let cap = channel.capture(t);
        let origin = self.frequency_center();
        let center = origin.or_else(|| cap.and_then(|c| c.freq).filter(|hz| hz.is_finite()));
        let rate = self.info.rate;
        let pending = if cap.is_some() { "…" } else { "—" };
        let frequency = |ui: &mut Ui, relative: &str, absolute: &str, offset: Option<f64>| {
            let value = |base: f64| match offset {
                Some(hz) => axis_units(base + hz, "Hz", rate / self.cfg.n as f64),
                None => pending.into(),
            };
            if origin.is_none() {
                readout(ui, relative, value(0.));
            }
            if let Some(hz) = center {
                readout(ui, absolute, value(hz));
            }
        };
        readout(
            ui,
            "Sample",
            cap.map_or_else(|| "—".into(), |c| sample_count(channel.offset + c.frame(t))),
        );
        readout(ui, "Time", units(self.cursor.time / rate, "s"));
        frequency(ui, "Offset", "Frequency", Some(self.cursor.freq * rate));

        let probe = self.probe();
        let bins = self
            .trace
            .as_ref()
            .filter(|tr| cap.is_some() && tr.probe == probe)
            .map(|tr| tr.spectrum.as_slice())
            .unwrap_or_default();
        if let Some((peak, peak_level)) = bins.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))
        {
            let bin = ((self.cursor.freq + 0.5) * bins.len() as f64).round() as usize;
            let offset = (peak as f64 / bins.len() as f64 - 0.5) * rate;
            readout(
                ui,
                "Level",
                format!("{:.2} dBFS", bins[bin.min(bins.len() - 1)]),
            );
            frequency(ui, "Peak offset", "Peak frequency", Some(offset));
            readout(ui, "Peak level", format!("{peak_level:.2} dBFS"));
        } else {
            readout(ui, "Level", pending.into());
            frequency(ui, "Peak offset", "Peak frequency", None);
            readout(ui, "Peak level", pending.into());
        }
    }

    fn copy_selection(&mut self, ui: &mut Ui, marks: [Mark; 2]) {
        let now = ui.input(|i| i.time);
        ui.add_space(4.);
        ui.vertical_centered_justified(|ui| {
            ui.spacing_mut().interact_size.y = 30.;
            let button = if now < self.copied_until {
                action(ui, Icon::Loaded, "Copied", true)
            } else {
                action(ui, Icon::Copy, "Copy selection", false)
            };
            if button
                .on_hover_text("Copy time and frequency bounds for all loaded channels")
                .clicked()
            {
                ui.ctx()
                    .copy_text(selection::clipboard_text(&self.info, marks));
                self.copied_until = now + 1.5;
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(1500));
            }
        });
    }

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
                .selected_text(sample_count(self.cfg.n as u64))
                .show_ui(ui, |ui| {
                    for n in [256, 512, 1024, 2048, 4096, 8192] {
                        ui.selectable_value(&mut self.cfg.n, n, sample_count(n as u64));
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
        let card = controls::inset().inner_margin(Margin::symmetric(10, 7));
        card.show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            self.cursor_readout(ui);
        });
        if let Some([a, b]) = self.selection {
            controls::heading_with_actions(ui, Icon::Focus, "SELECTION", |ui| {
                ui.spacing_mut().button_padding = vec2(6., 2.);
                ui.spacing_mut().item_spacing.x = 2.;
                if ui
                    .add(Button::new("Clear").frame_when_inactive(false))
                    .on_hover_text("Clear selection (Esc)")
                    .clicked()
                {
                    self.selection = None;
                    self.tuned = false;
                }
                let edit = if ui.available_width() >= 100. {
                    "Edit bounds…"
                } else {
                    "Edit…"
                };
                if ui
                    .add(Button::new(RichText::new(edit).color(ICE)).frame_when_inactive(false))
                    .on_hover_text("Edit time and frequency bounds")
                    .clicked()
                {
                    self.selection_editor = Some(selection::Editor::new(
                        [a, b],
                        &self.info,
                        self.frequency_center(),
                    ));
                }
            });
            card.show(ui, |ui| {
                ui.set_min_width(ui.available_width());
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
            });
            ui.vertical_centered_justified(|ui| {
                ui.spacing_mut().interact_size.y = 30.;
                ui.add_enabled_ui(self.visible.len() >= 2, |ui| {
                    if action(ui, Icon::Trace, "Delay & phase…", false)
                        .on_hover_text("Compare visible channels with TDoA, calibration, array phase and MUSIC direction finding")
                        .on_disabled_hover_text("Show at least two channels")
                        .clicked()
                    {
                        self.delay = Some(delay::Dialog::new(self, [a, b]));
                    }
                });
            });
            self.copy_selection(ui, [a, b]);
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
