use super::*;

const INLINE_BAND: f32 = 640.;
const INLINE_CAPTION: f32 = 930.;

impl Scope {
    pub(super) fn navigator(&mut self, ui: &mut Ui) {
        let (r, resp) =
            ui.allocate_exact_size(vec2(ui.available_width(), 42.), Sense::click_and_drag());
        let bar = Rect::from_min_max(r.min + vec2(76., 6.), r.max - vec2(0., 26.));
        let total = self.info.len as f64;
        if let Some(pos) = resp.interact_pointer_pos() {
            self.view.start =
                ((pos.x - bar.left()) / bar.width()) as f64 * total - self.view.span / 2.;
            self.view.clamp(self.info.len, self.cfg.n);
        }
        let p = ui.painter();
        p.rect_filled(bar, 5., LINE);
        let x = |t: f64| bar.left() + (t / total) as f32 * bar.width();
        let region = Rect::from_min_max(
            pos2(x(self.view.start), bar.top()),
            pos2(
                x(self.view.start + self.view.span).max(x(self.view.start) + 2.),
                bar.bottom(),
            ),
        );
        p.rect_filled(region, 5., Color32::from_rgb(29, 83, 102));
        p.rect_stroke(
            region,
            5.,
            Stroke::new(1., Color32::from_rgb(56, 136, 155)),
            StrokeKind::Inside,
        );
        if region.width() > 18. {
            for x in [region.left() + 6., region.right() - 6.] {
                p.vline(x, bar.top() + 2. ..=bar.bottom() - 2., Stroke::new(2., ICE));
            }
        }
        p.vline(x(self.cursor.time), bar.y_range(), Stroke::new(2., GOLD));
        p.text(
            pos2(r.left(), r.bottom() - 9.),
            Align2::LEFT_CENTER,
            "TIME",
            FontId::monospace(11.),
            MUTED,
        );
        let divisions = (bar.width() as usize / 110).clamp(1, 5);
        for i in 0..=divisions {
            let u = i as f64 / divisions as f64;
            let t = self.view.start + u * self.view.span;
            let align = match i {
                0 => Align2::LEFT_CENTER,
                i if i == divisions => Align2::RIGHT_CENTER,
                _ => Align2::CENTER_CENTER,
            };
            p.text(
                pos2(bar.left() + bar.width() * u as f32, r.bottom() - 9.),
                align,
                units(t / self.info.rate, "s"),
                FontId::monospace(11.),
                MUTED,
            );
        }
    }

    pub(super) fn step(&self, width: f32) -> u64 {
        let desired = self.view.span / (width.max(128.) as f64);
        (desired.ceil() as u64)
            .max(1)
            .next_power_of_two()
            .min(self.info.len)
    }

    pub(super) fn tracks(
        &mut self,
        ui: &mut Ui,
        gpu: &mut Spectrogram,
        height: f32,
    ) -> Option<Tile> {
        let count = self.visible.len();
        let h = (height / count as f32 - ui.spacing().item_spacing.y).max(12.);
        let mut missing = None;
        let mut preview = None;
        for channel in self.visible.clone() {
            let (r, response) =
                ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click_and_drag());
            let rect = Rect::from_min_max(r.min + vec2(76., 0.), r.max);
            if rect.width() <= 1. {
                continue;
            }
            self.interact(&response, rect, channel);
            let active = channel == self.active;
            let p = ui.painter_at(r);
            let label = Rect::from_min_max(r.min, pos2(rect.left(), r.bottom()));
            p.rect_filled(
                label,
                CornerRadius {
                    nw: 9,
                    sw: 9,
                    ne: 0,
                    se: 0,
                },
                if active {
                    Color32::from_rgb(48, 42, 32)
                } else {
                    PANEL
                },
            );
            if active {
                let accent = Rect::from_center_size(
                    pos2(r.left() + 2., r.center().y),
                    vec2(3., (h * 0.68).min(44.)),
                );
                p.rect_filled(accent, 2., GOLD);
            }
            p.text(
                label.center(),
                Align2::CENTER_CENTER,
                self.channel_label(channel),
                FontId::monospace(13.),
                if active { GOLD } else { PAPER },
            );
            if h > 68. {
                for (y, offset) in [
                    (r.top() + 12., self.view.low + self.view.band),
                    (r.bottom() - 12., self.view.low),
                ] {
                    p.text(
                        pos2(label.center().x, y),
                        Align2::CENTER_CENTER,
                        units(offset * self.info.rate, "Hz"),
                        FontId::monospace(10.),
                        MUTED,
                    );
                }
            }
            let p = ui.painter_at(rect);
            let background = Color32::from_rgb(6, 12, 20);
            p.rect_filled(rect, 0., background);
            let view = self.view;
            let x =
                |time: f64| rect.left() + ((time - view.start) / view.span) as f32 * rect.width();
            let y =
                |freq: f64| rect.bottom() - ((freq - view.low) / view.band) as f32 * rect.height();
            let step = self.step(rect.width());
            let span = step.saturating_mul(WIDTH as u64);
            let bins = (view.band * self.cfg.n as f64).round() as usize;
            let first_bin = ((view.low + 0.5) * self.cfg.n as f64).round() as usize;
            let mut start = view.start as u64 / span * span;
            let track = &self.info.channels[channel];
            let end = (view.start + view.span).min(track.captures.last().unwrap().end as f64);
            let visible = track.coverage(view.start as u64, end.ceil() as u64);
            // One coarse tile covers the whole visible interval. Draw it behind
            // precise tiles, prioritizing a first look at every visible channel.
            let coarse = self.step(WIDTH as f32);
            if self.info.s3
                && step > 8 * (self.cfg.n / self.cfg.overlap) as u64
                && coarse > step
                && visible.is_some()
            {
                let tile = Tile {
                    channel,
                    start: view.start as u64,
                    step: coarse,
                    cfg: self.cfg,
                    first_bin,
                    bins,
                };
                let area = Rect::from_min_max(rect.min, pos2(x(end), rect.bottom()));
                let fraction = ((end - view.start) / (coarse as f64 * WIDTH as f64)) as f32;
                if !gpu.paint(
                    &p,
                    tile,
                    area,
                    [0., fraction, self.floor, self.ceiling - self.floor],
                ) && (active || preview.is_none())
                {
                    preview = Some(tile);
                }
            }
            while (start as f64) < end {
                let next = start.saturating_add(span);
                let lo = view.start.max(start as f64);
                let hi = end.min(next as f64);
                if track.coverage(lo as u64, hi.ceil() as u64).is_none() {
                    start = next;
                    continue;
                }
                let tile = Tile {
                    channel,
                    start,
                    step,
                    cfg: self.cfg,
                    first_bin,
                    bins,
                };
                let area = Rect::from_min_max(pos2(x(lo), r.top()), pos2(x(hi), r.bottom()));
                let params = [
                    ((lo - start as f64) / span as f64) as f32,
                    ((hi - lo) / span as f64) as f32,
                    self.floor,
                    self.ceiling - self.floor,
                ];
                if !gpu.paint(&p, tile, area, params) && missing.is_none() {
                    missing = Some(tile);
                }
                start = next;
            }
            // Mask partial pixels at the start and at gaps, even on coarse previews.
            let mut previous = view.start;
            let first = track
                .captures
                .partition_point(|c| c.end as f64 <= view.start);
            for cap in &track.captures[first..] {
                let right = (cap.start as f64).min(end);
                if right > previous {
                    p.rect_filled(
                        Rect::from_x_y_ranges(x(previous)..=x(right), rect.y_range()),
                        0.,
                        background,
                    );
                }
                previous = cap.end as f64;
                if previous >= end {
                    break;
                }
            }
            for i in 1..5 {
                p.vline(
                    rect.left() + rect.width() * i as f32 / 5.,
                    rect.y_range(),
                    Stroke::new(1., Color32::from_white_alpha(25)),
                );
            }
            p.hline(
                rect.x_range(),
                y(0.),
                Stroke::new(1., Color32::from_white_alpha(45)),
            );
            for cap in &track.captures[first.max(1)..] {
                if cap.start as f64 >= end {
                    break;
                }
                if (cap.start as f64) >= view.start {
                    p.vline(x(cap.start as f64), rect.y_range(), Stroke::new(1.5, GOLD));
                }
            }
            p.vline(
                x(self.cursor.time),
                rect.y_range(),
                Stroke::new(1., Color32::from_white_alpha(170)),
            );
            if active {
                p.hline(
                    rect.x_range(),
                    y(self.cursor.freq),
                    Stroke::new(1., Color32::from_white_alpha(140)),
                );
            }
            self.annotations
                .paint(&response, &p, rect, view, &self.info, channel);
            if self.tuned
                && let Some(band) = self.band()
            {
                let top = y(band.center + band.width / 2.);
                let bottom = y(band.center - band.width / 2.);
                let region = Rect::from_min_max(pos2(rect.left(), top), pos2(rect.right(), bottom));
                p.rect_filled(region, 0., GOLD.gamma_multiply(0.12));
                p.rect_stroke(region, 0., Stroke::new(1., GOLD), StrokeKind::Inside);
            }
            if let Some([a, b]) = self.selection {
                let region =
                    Rect::from_two_pos(pos2(x(a.time), y(a.freq)), pos2(x(b.time), y(b.freq)));
                p.rect_filled(region, 0., GOLD.gamma_multiply(0.16));
                p.rect_stroke(region, 0., Stroke::new(1., GOLD), StrokeKind::Inside);
                for (mark, text) in [(a, "A"), (b, "B")] {
                    p.vline(x(mark.time), rect.y_range(), Stroke::new(1., GOLD));
                    p.text(
                        pos2(x(mark.time) + 4., r.top() + 5.),
                        Align2::LEFT_TOP,
                        text,
                        FontId::monospace(12.),
                        GOLD,
                    );
                }
            }
        }
        preview.or(missing)
    }

    fn interact(&mut self, response: &eframe::egui::Response, r: Rect, channel: usize) {
        let Some(pos) = response
            .interact_pointer_pos()
            .or_else(|| response.hover_pos())
        else {
            return;
        };
        if response.clicked() || response.drag_started() {
            self.active = channel;
        }
        if pos.x < r.left() && !response.dragged() {
            return;
        }
        let u = ((pos.x - r.left()) / r.width()).clamp(0., 1.) as f64;
        let v = ((r.bottom() - pos.y) / r.height()).clamp(0., 1.) as f64;
        let (scroll, zoom, modifiers) = response
            .ctx
            .input(|i| (i.smooth_scroll_delta, i.zoom_delta(), i.modifiers));
        if response.hovered() {
            if modifiers.alt {
                self.wheel += scroll.y;
                if self.wheel.abs() < 32. {
                    return;
                }
                let direction = self.wheel;
                self.wheel = 0.;
                let old = self.view.band;
                let factor = if direction > 0. { 0.5 } else { 2. };
                self.view.band = (old * factor).clamp(HEIGHT as f64 / self.cfg.n as f64, 1.);
                self.view.low += v * (old - self.view.band);
                self.view.low = (self.view.low * self.cfg.n as f64).round() / self.cfg.n as f64;
            } else {
                let factor = (-scroll.y as f64 * 0.006).exp() / zoom as f64;
                self.view.zoom(u, factor, self.info.len);
                self.view.start -= scroll.x as f64 / r.width() as f64 * self.view.span;
            }
        }
        if response.dragged_by(PointerButton::Secondary)
            || (modifiers.command && response.dragged())
        {
            self.view.start -= response.drag_delta().x as f64 / r.width() as f64 * self.view.span;
        }
        self.view.clamp(self.info.len, self.cfg.n);
        self.cursor = Mark {
            time: (self.view.start + u * self.view.span).min((self.info.len - 1) as f64),
            freq: self.view.low + v * self.view.band,
        };
        if response.dragged_by(PointerButton::Primary) && !modifiers.command {
            if response.drag_started() {
                let origin = response
                    .ctx
                    .input(|i| i.pointer.press_origin())
                    .unwrap_or(pos);
                let first = Mark {
                    time: self.view.start
                        + ((origin.x - r.left()) / r.width()).clamp(0., 1.) as f64 * self.view.span,
                    freq: self.view.low
                        + ((r.bottom() - origin.y) / r.height()).clamp(0., 1.) as f64
                            * self.view.band,
                };
                self.drag = Drag::New;
                if !modifiers.shift
                    && let Some(ab) = self.selection
                {
                    if let Some(i) = ab.iter().position(|m| {
                        (m.time - first.time).abs() * r.width() as f64 / self.view.span < 6.
                    }) {
                        self.drag = Drag::Refine(i);
                    } else if self.tuned
                        && let Some(band) = self.band()
                        && (first.freq - band.center).abs() <= band.width / 2.
                    {
                        self.drag = Drag::Tune(first.freq - band.center);
                    }
                }
                if matches!(self.drag, Drag::New) {
                    self.selection = Some([first, self.cursor]);
                    self.tuned = false;
                }
            }
            if let Some(ab) = &mut self.selection {
                match self.drag {
                    Drag::Tune(offset) => {
                        let center = (ab[0].freq + ab[1].freq) / 2.;
                        let radius = (ab[0].freq - ab[1].freq).abs() / 2.;
                        let delta =
                            (self.cursor.freq - offset).clamp(radius - 0.5, 0.5 - radius) - center;
                        for mark in ab.iter_mut() {
                            mark.freq += delta;
                        }
                    }
                    Drag::Refine(i) => ab[i] = self.cursor,
                    Drag::New => ab[1] = self.cursor,
                }
                if ab[0].freq == ab[1].freq {
                    self.tuned = false;
                }
            }
        }
    }

    pub(super) fn trace_min_height(&self, width: f32) -> f32 {
        let mut height = 98.;
        if width < INLINE_BAND {
            height += 38.;
        }
        if self.mode == psd::MODE {
            height += 50.;
            if width < INLINE_CAPTION {
                height += 22.;
            }
        }
        height
    }

    fn band_switch(&mut self, ui: &mut Ui) {
        let available = self.band().is_some();
        controls::inset().show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.;
            controls::segment(ui, &mut self.tuned, false, "Full band")
                .on_hover_text("Use the full recording bandwidth (T)");
            ui.add_enabled_ui(available, |ui| {
                controls::segment(ui, &mut self.tuned, true, "Selected band")
                    .on_disabled_hover_text(
                        "Drag across frequencies in the spectrogram to select a band.",
                    )
                    .on_hover_text(
                        "Filter the trace and zoom the PSD to the selected frequencies (T)",
                    );
            });
        });
    }

    pub(super) fn waveform(&mut self, ui: &mut Ui) {
        let width = ui.available_width();
        ui.spacing_mut().button_padding = vec2(9., 4.);
        ui.spacing_mut().interact_size.y = 22.;
        // Center the title against the entire framed switch, including its padding and border.
        let header_height = ui.spacing().interact_size.y + controls::inset().total_margin().sum().y;
        ui.allocate_ui_with_layout(
            vec2(width, header_height),
            Layout::left_to_right(Align::Center),
            |ui| {
                let title = if width < 455. { "" } else { "   /   TRACE" };
                ui.label(
                    RichText::new(format!("{}{title}", self.channel_label(self.active)))
                        .color(GOLD)
                        .monospace(),
                );
                controls::inset().show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 2.;
                    for (i, name) in [
                        (0, "I/Q"),
                        (2, "Amplitude"),
                        (3, "Phase"),
                        (4, "Frequency"),
                        (psd::MODE, "PSD"),
                    ] {
                        controls::segment(ui, &mut self.mode, i, name);
                    }
                });
                if width >= INLINE_BAND {
                    self.band_switch(ui);
                }
                if self.mode == psd::MODE && width >= INLINE_CAPTION {
                    self.psd_caption(ui);
                }
            },
        );
        if width < INLINE_BAND {
            ui.horizontal(|ui| self.band_switch(ui));
        }
        if self.mode == psd::MODE && width < INLINE_CAPTION {
            self.psd_caption(ui);
        }
        if self.mode == psd::MODE && self.transfer_controls(ui) {
            return;
        }
        let (r, response) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
        let p = ui.painter_at(r);
        p.rect_filled(r, 9., PANEL);
        p.rect_stroke(r, 9., Stroke::new(1., LINE), StrokeKind::Inside);
        if self.mode == psd::MODE {
            self.psd_plot(ui, r, response);
            return;
        }
        for i in 1..10 {
            p.vline(
                r.left() + r.width() * i as f32 / 10.,
                r.y_range(),
                Stroke::new(1., LINE),
            );
        }
        p.hline(
            r.x_range(),
            r.center().y,
            Stroke::new(1., MUTED.gamma_multiply(0.5)),
        );
        if let Some(t) = &self.trace
            && t.probe == self.probe()
            && self.info.channels[self.active]
                .capture(t.probe.time as u64)
                .is_some()
        {
            let line = |mode: usize, c| {
                let values = &t.traces[mode];
                let points = values
                    .iter()
                    .enumerate()
                    .map(|(i, &v)| {
                        pos2(
                            r.left() + r.width() * i as f32 / (values.len().max(2) - 1) as f32,
                            r.bottom() - v * r.height(),
                        )
                    })
                    .collect();
                p.add(Shape::line(points, Stroke::new(1., c)));
            };
            if self.mode == 0 {
                line(1, GOLD.gamma_multiply(0.85));
            }
            line(self.mode, ICE);
        }
    }
}
