use super::{navigation::Surface, *};

const INLINE_BAND: f32 = 640.;
const INLINE_CAPTION: f32 = 930.;

fn drag_range(response: &eframe::egui::Response, value: impl Fn(Pos2) -> f64) -> Option<[f64; 2]> {
    if !response.dragged_by(PointerButton::Primary) {
        return None;
    }
    let start = value(response.ctx.input(|i| i.pointer.press_origin())?);
    let end = value(response.interact_pointer_pos()?);
    (start != end).then_some([start, end])
}

impl Scope {
    fn select_region(&mut self, times: [f64; 2], freqs: [f64; 2]) {
        self.selection = Some([0, 1].map(|i| Mark {
            time: times[i],
            freq: freqs[i],
        }));
        self.tuned = false;
    }

    fn navigator(&mut self, ui: &mut Ui) -> Option<(Rect, Rect)> {
        let (id, r) = ui.allocate_space(vec2(ui.available_width(), 42.));
        let bar = Rect::from_min_max(r.min + vec2(76., 6.), r.max - vec2(0., 26.));
        if bar.width() <= 1. {
            return None;
        }
        let (overview, ticks) = r.split_top_bottom_at_y(bar.bottom() + 4.);
        let resp = ui.interact(overview, id, Sense::click_and_drag());
        if resp.hovered() || resp.dragged() {
            self.nav_surface = Surface::Overview;
        }
        let total = self.info.len as f64;
        if let Some(pos) = resp.interact_pointer_pos() {
            self.view.start =
                ((pos.x - bar.left()) / bar.width()) as f64 * total - self.view.span / 2.;
            self.view.clamp(self.info.len, self.cfg.n);
        }
        let ruler = ui
            .interact(ticks, id.with("time"), Sense::click_and_drag())
            .on_hover_and_drag_cursor(CursorIcon::ResizeHorizontal)
            .on_hover_text(
                "Scroll to zoom time. Drag to select a time interval across the full bandwidth.",
            );
        if !self.navigate(&ruler, bar, Surface::Time)
            && let Some(times) = drag_range(&ruler, |p| {
                let u = ((p.x - bar.left()) / bar.width()).clamp(0., 1.);
                self.view.start + u as f64 * self.view.span
            })
        {
            self.select_region(times, [-0.5, 0.5]);
        }
        Some((r, bar))
    }

    fn paint_navigator(&self, ui: &Ui, r: Rect, bar: Rect) {
        let total = self.info.len as f64;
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

    fn frequency_axis(&mut self, ui: &Ui, id: Id, label: Rect, channel: usize) {
        let axis = ui
            .interact(label, id, Sense::click_and_drag())
            .on_hover_and_drag_cursor(CursorIcon::ResizeVertical)
            .on_hover_text(
                "Scroll to zoom frequency. Click to select this channel. Drag to select a band over the entire recording.",
            );
        if self.navigate(&axis, label, Surface::Frequency) {
            return;
        }
        if axis.clicked() || axis.drag_started_by(PointerButton::Primary) {
            self.active = channel;
        }
        if let Some(freqs) = drag_range(&axis, |p| {
            let v = ((label.bottom() - p.y) / label.height()).clamp(0., 1.);
            self.view.low + v as f64 * self.view.band
        }) {
            self.select_region([0., self.info.len as f64], freqs);
        }
    }

    pub(super) fn tracks(&mut self, ui: &mut Ui, gpu: &mut Spectrogram) -> Option<Tile> {
        // Resolve all input before painting so even a drag on the last track
        // updates every channel and the time ruler in the same frame.
        let navigator = self.navigator(ui);
        let count = self.visible.len();
        let h = (ui.available_height() / count as f32 - ui.spacing().item_spacing.y).max(12.);
        let mut tracks = Vec::with_capacity(count);
        for i in 0..count {
            let channel = self.visible[i];
            let (id, r) = ui.allocate_space(vec2(ui.available_width(), h));
            let (label, rect) = r.split_left_right_at_x(r.left() + 76.);
            if rect.width() <= 1. {
                continue;
            }
            self.frequency_axis(ui, id.with("frequency"), label, channel);
            let response = ui.interact(rect, id, Sense::click_and_drag());
            self.interact(&response, rect, channel);
            tracks.push((channel, r, label, rect, response));
        }
        if let Some((r, bar)) = navigator {
            self.paint_navigator(ui, r, bar);
        }
        let mut missing = None;
        let mut preview = None;
        for (channel, r, label, rect, response) in tracks {
            let active = channel == self.active;
            let p = ui.painter_at(r);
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
                    let hz = self.frequency_center().unwrap_or_default() + offset * self.info.rate;
                    let text = axis_units(hz, "Hz", self.view.band * self.info.rate / 10.);
                    let size =
                        ((label.width() - 8.) / (text.chars().count() as f32 * 0.61)).min(10.);
                    p.text(
                        pos2(label.center().x, y),
                        Align2::CENTER_CENTER,
                        text,
                        FontId::monospace(size),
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
                let frequency_only = full_time([a, b], self.info.len);
                let mut region =
                    Rect::from_two_pos(pos2(x(a.time), y(a.freq)), pos2(x(b.time), y(b.freq)));
                if frequency_only {
                    region.set_left(rect.left());
                    region.set_right(rect.right());
                }
                p.rect_filled(region, 0., GOLD.gamma_multiply(0.16));
                p.rect_stroke(region, 0., Stroke::new(1., GOLD), StrokeKind::Inside);
                for (mark, text) in [(a, "A"), (b, "B")] {
                    let (pos, align) = if frequency_only {
                        let edge = y(mark.freq);
                        let above = edge == region.top() && edge > rect.top() + 15.
                            || edge > rect.bottom() - 15.;
                        let align = if above {
                            Align2::LEFT_BOTTOM
                        } else {
                            Align2::LEFT_TOP
                        };
                        (pos2(rect.left() + 4., edge), align)
                    } else {
                        p.vline(x(mark.time), rect.y_range(), Stroke::new(1., GOLD));
                        (pos2(x(mark.time) + 4., r.top() + 5.), Align2::LEFT_TOP)
                    };
                    p.text(pos, align, text, FontId::monospace(12.), GOLD);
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
        if self.navigate(response, r, Surface::Plot) {
            return;
        }
        if response.clicked() || response.drag_started_by(PointerButton::Primary) {
            self.active = channel;
        }
        let u = ((pos.x - r.left()) / r.width()).clamp(0., 1.) as f64;
        let v = ((r.bottom() - pos.y) / r.height()).clamp(0., 1.) as f64;
        self.cursor = Mark {
            time: (self.view.start + u * self.view.span).min((self.info.len - 1) as f64),
            freq: self.view.low + v * self.view.band,
        };
        if response.dragged_by(PointerButton::Primary) {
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
                if !response.ctx.input(|i| i.modifiers.shift)
                    && let Some(ab) = self.selection
                {
                    let frequency_only = full_time(ab, self.info.len);
                    let [da, db] = ab.map(|m| {
                        if frequency_only {
                            (m.freq - first.freq).abs() * r.height() as f64 / self.view.band
                        } else {
                            (m.time - first.time).abs() * r.width() as f64 / self.view.span
                        }
                    });
                    // Keep the interior of even a narrow tuned band draggable.
                    if self.tuned
                        && (frequency_only || da.min(db) >= 6.)
                        && let Some(band) = self.band()
                        && (first.freq - band.center).abs() < band.width / 2.
                    {
                        self.drag = Drag::Tune(first.freq - band.center);
                    } else if da.min(db) < 6. {
                        self.drag = Drag::Refine(usize::from(db < da));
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
                    Drag::Refine(i) if full_time(*ab, self.info.len) => {
                        ab[i].freq = self.cursor.freq
                    }
                    Drag::Refine(i) if full_band(*ab) => ab[i].time = self.cursor.time,
                    Drag::Refine(i) => ab[i] = self.cursor,
                    Drag::New => ab[1] = self.cursor,
                    Drag::Pan(_) => unreachable!("pan handled before selection"),
                }
                if self.band().is_none() {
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

#[cfg(all(test, not(target_arch = "wasm32")))]
fn nav_frame(ctx: &Context, scope: &mut Scope, events: Vec<Event>) {
    ctx.run_ui(
        RawInput {
            events,
            ..Default::default()
        },
        |ui| {
            ui.set_width(876.);
            let _ = scope.navigator(ui);
            let (label, plot) =
                Rect::from_min_max(pos2(0., 50.), pos2(876., 250.)).split_left_right_at_x(76.);
            scope.frequency_axis(ui, Id::new("label"), label, 1);
            scope.interact(
                &ui.interact(plot, Id::new("plot"), Sense::click_and_drag()),
                plot,
                1,
            );
        },
    )
    .drop_without_applying_deltas();
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
fn axis_drags_keep_the_other_dimension_full_when_zoomed() {
    let ctx = Context::default();
    let info = sigmund_core::recording::Session::demo().describe();
    let mut scope = Scope::new(info, Backend::new(&ctx, false, None).unwrap());
    scope.view = View {
        start: 1000.,
        span: 800.,
        low: -0.25,
        band: 0.5,
    };
    let drag = |scope: &mut Scope, from: Pos2, to: Pos2| {
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        for events in [
            vec![Event::PointerMoved(from)],
            vec![button(from, true)],
            vec![Event::PointerMoved(to)],
            vec![button(to, false)],
        ] {
            nav_frame(&ctx, scope, events);
        }
    };
    // Start on the time ruler, drift into the plot, then refine B.
    drag(&mut scope, pos2(676., 33.), pos2(276., 99.));
    let ab = scope.selection.unwrap();
    assert_eq!(sample_interval(ab), (1200, 1600));
    assert_eq!([ab[0].freq, ab[1].freq], [-0.5, 0.5]);
    assert_eq!(scope.view.start, 1000.);
    assert_eq!(scope.band(), None);
    drag(&mut scope, pos2(276., 150.), pos2(176., 200.));
    let ab = scope.selection.unwrap();
    assert_eq!(sample_interval(ab), (1100, 1600));
    assert_eq!([ab[0].freq, ab[1].freq], [-0.5, 0.5]);

    // Start on the channel label and refine the upper frequency edge.
    scope.active = 0;
    drag(&mut scope, pos2(40., 200.), pos2(120., 100.));
    assert_eq!(scope.active, 1);
    assert_eq!(
        sample_interval(scope.selection.unwrap()),
        (0, scope.info.len)
    );
    assert_eq!(scope.band().unwrap().width, 0.25);
    drag(&mut scope, pos2(176., 100.), pos2(476., 150.));
    assert_eq!(
        sample_interval(scope.selection.unwrap()),
        (0, scope.info.len)
    );
    assert_eq!(scope.band().unwrap().width, 0.125);

    // The midpoint retunes even when both edges are within reach.
    drag(&mut scope, pos2(40., 152.), pos2(50., 148.));
    let narrow = scope.band().unwrap().width;
    assert!((narrow - 0.01).abs() < 1e-6);
    scope.tuned = true;
    drag(&mut scope, pos2(476., 150.), pos2(476., 100.));
    assert_eq!(scope.band().unwrap().width, narrow);
    assert_eq!(scope.band().unwrap().center, 0.125);
    drag(&mut scope, pos2(476., 98.), pos2(476., 75.));
    assert!(scope.band().unwrap().width > narrow);
    assert!(scope.band().unwrap().center > 0.125);

    // The plot still selects rectangles and the overview bar still navigates.
    scope.tuned = false;
    scope.selection = None;
    drag(&mut scope, pos2(276., 75.), pos2(676., 225.));
    assert_eq!(sample_interval(scope.selection.unwrap()), (1200, 1600));
    assert_eq!(scope.band().unwrap().width, 0.375);
    drag(&mut scope, pos2(100., 10.), pos2(476., 33.));
    assert_eq!(scope.view.start, scope.info.len as f64 / 2. - 400.);
    assert_eq!(sample_interval(scope.selection.unwrap()), (1200, 1600));
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
fn pan_locks_to_the_pressed_surface_without_editing_the_selection() {
    let ctx = Context::default();
    let mut scope = Scope::new(
        sigmund_core::recording::Session::demo().describe(),
        Backend::new(&ctx, false, None).unwrap(),
    );
    scope.select_region([1200., 1300.], [-0.1, 0.1]);
    scope.tuned = true;
    let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
    let cmd = Modifiers::MAC_CMD | Modifiers::COMMAND;
    let plot = pos2(276., 100.);
    let time = pos2(276., 33.);
    let frequency = pos2(40., 100.);
    use PointerButton::{Primary, Secondary};
    for (from, button, modifiers, expected_start, expected_low) in [
        (plot, Secondary, Modifiers::NONE, 900., -0.125),
        (plot, Primary, cmd, 900., -0.125),
        (plot, Primary, ctrl, 900., -0.125),
        (time, Primary, ctrl, 900., -0.25),
        (time, Secondary, Modifiers::NONE, 900., -0.25),
        (frequency, Primary, cmd, 1000., -0.125),
        (frequency, Secondary, Modifiers::NONE, 1000., -0.125),
    ] {
        scope.view = View {
            start: 1000.,
            span: 800.,
            low: -0.25,
            band: 0.5,
        };
        let to = from + vec2(100., 50.);
        for events in [
            vec![Event::PointerMoved(from)],
            vec![
                Event::ModifiersChanged(modifiers),
                Event::PointerButton {
                    pos: from,
                    button,
                    pressed: true,
                    modifiers,
                },
            ],
            vec![Event::PointerMoved(from + vec2(50., 25.))],
            vec![
                Event::ModifiersChanged(Modifiers::NONE),
                Event::PointerMoved(to),
            ],
            vec![Event::PointerButton {
                pos: to,
                button,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        ] {
            nav_frame(&ctx, &mut scope, events);
        }
        assert_eq!(scope.view.start, expected_start);
        assert_eq!(scope.view.low, expected_low);
        assert_eq!(scope.active, 0);
        assert!(scope.tuned);
        assert_eq!(sample_interval(scope.selection.unwrap()), (1200, 1300));
        assert_eq!(scope.band().unwrap().center, 0.);
        assert_eq!(scope.band().unwrap().width, 0.2);
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
fn wheel_zooms_around_the_pointer_on_the_requested_axis() {
    let ctx = Context::default();
    let mut scope = Scope::new(
        sigmund_core::recording::Session::demo().describe(),
        Backend::new(&ctx, false, None).unwrap(),
    );
    for (pos, modifiers, frequency) in [
        (pos2(276., 100.), Modifiers::NONE, false),
        (pos2(276., 100.), Modifiers::ALT, true),
        (pos2(276., 33.), Modifiers::NONE, false),
        (pos2(276., 33.), Modifiers::ALT, false),
        (pos2(40., 100.), Modifiers::NONE, true),
    ] {
        scope.view = View {
            start: 1000.,
            span: 800.,
            low: -0.5,
            band: 1.,
        };
        nav_frame(&ctx, &mut scope, vec![Event::PointerMoved(pos)]);
        let wheel = |phase| Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(0., 40.),
            modifiers,
            phase,
        };
        nav_frame(
            &ctx,
            &mut scope,
            vec![wheel(TouchPhase::Start), wheel(TouchPhase::Move)],
        );
        if frequency {
            assert_eq!(scope.view.band, 0.5);
            assert_eq!(scope.view.low, -0.125);
            assert_eq!((scope.view.start, scope.view.span), (1000., 800.));
        } else {
            assert!(scope.view.span < 800.);
            assert!((scope.view.start + 0.25 * scope.view.span - 1200.).abs() < 1e-6);
            assert_eq!((scope.view.low, scope.view.band), (-0.5, 1.));
        }
        nav_frame(&ctx, &mut scope, vec![wheel(TouchPhase::End)]);
    }
    assert_eq!(scope.active, 0);
    assert!(scope.selection.is_none());
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
fn wheel_smoothing_stays_on_frequency_and_horizontal_scroll_pans_time() {
    let ctx = Context::default();
    let mut scope = Scope::new(
        sigmund_core::recording::Session::demo().describe(),
        Backend::new(&ctx, false, None).unwrap(),
    );
    scope.view.start = 1000.;
    scope.view.span = 800.;
    nav_frame(
        &ctx,
        &mut scope,
        vec![Event::PointerMoved(pos2(476., 150.))],
    );
    // One mouse wheel notch spread over multiple frames, with Alt released immediately.
    nav_frame(
        &ctx,
        &mut scope,
        vec![Event::MouseWheel {
            unit: MouseWheelUnit::Line,
            delta: vec2(0., 1.),
            modifiers: Modifiers::ALT,
            phase: TouchPhase::Move,
        }],
    );
    for _ in 0..20 {
        nav_frame(&ctx, &mut scope, vec![]);
    }
    assert_eq!((scope.view.start, scope.view.span), (1000., 800.));
    assert_eq!((scope.view.low, scope.view.band), (-0.25, 0.5));

    nav_frame(
        &ctx,
        &mut scope,
        vec![Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(5., 0.),
            modifiers: Modifiers::NONE,
            phase: TouchPhase::Move,
        }],
    );
    assert!((scope.view.start - 995.).abs() < 1e-5);
    assert_eq!(scope.view.span, 800.);
    assert_eq!((scope.view.low, scope.view.band), (-0.25, 0.5));
}
