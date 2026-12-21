use super::*;

pub(super) const MODE: usize = 5;

// The filter mixes the selected center to DC without changing the FFT bin spacing.
struct FrequencyAxis {
    center_hz: f64,
    span_hz: f64,
    bins: usize,
    span_bins: f64,
}

impl FrequencyAxis {
    fn new(center: f64, rate: f64, bins: usize, band: Option<Band>) -> Self {
        let band = band.unwrap_or(Band {
            center: 0.,
            width: 1.,
        });
        Self {
            center_hz: center + band.center * rate,
            span_hz: band.width * rate,
            bins,
            span_bins: band.width * bins as f64,
        }
    }

    fn hz(&self, fraction: f64) -> f64 {
        self.center_hz + (fraction - 0.5) * self.span_hz
    }

    fn fraction(&self, bin: usize) -> f64 {
        0.5 + (bin as f64 - (self.bins / 2) as f64) / self.span_bins
    }

    fn visible(&self) -> std::ops::Range<usize> {
        let dc = self.bins / 2;
        let radius = (self.span_bins / 2.).floor() as usize;
        dc - radius..(dc + radius + 1).min(self.bins)
    }
}

pub(super) struct Estimate {
    query: PsdRequest,
    next: u64,
    windows: u64,
    sum: Vec<f64>,
    db: Vec<f32>,
}

impl Estimate {
    fn new(query: PsdRequest) -> Self {
        Self {
            query,
            next: query.start,
            windows: 0,
            sum: vec![0.; query.cfg.n],
            db: vec![0.; query.cfg.n],
        }
    }

    fn pending(&self) -> Option<PsdRequest> {
        (self.next < self.query.end).then_some(PsdRequest {
            start: self.next,
            ..self.query
        })
    }

    pub(super) fn add(&mut self, batch: PsdBatch) {
        // A drag or a change of FFT settings can supersede an in-flight batch.
        if self.pending() != Some(batch.request) {
            return;
        }
        self.next = batch.next;
        self.windows += batch.windows as u64;
        for ((acc, db), power) in self.sum.iter_mut().zip(&mut self.db).zip(batch.sum) {
            *acc += power;
            *db = (10. * (*acc / self.windows as f64).max(1e-24).log10()) as f32;
        }
    }
}

impl Scope {
    fn psd_query(&self) -> Option<PsdRequest> {
        let channel = &self.info.channels[self.active];
        let n = self.cfg.n as u64;
        let (start, end) = if let Some(selection) = self.selection {
            let (start, end) = sample_interval(selection);
            let end = end.min(channel.len);
            if end <= start {
                return None;
            }
            (start, end)
        } else {
            let t = self.cursor.time as u64;
            if t >= channel.len {
                return None;
            }
            let index = channel
                .captures
                .partition_point(|c| c.start <= t)
                .saturating_sub(1);
            let left = channel.captures[index].start;
            let right = channel
                .captures
                .get(index + 1)
                .map_or(channel.len, |c| c.start);
            // Center nine Welch windows on the cursor, shifting inward at capture edges.
            let span = (n + 8 * (n / self.cfg.overlap as u64)).min(right - left);
            let start = t.saturating_sub(span / 2).clamp(left, right - span);
            (start, start + span)
        };
        Some(PsdRequest {
            channel: self.active,
            cfg: self.cfg,
            band: self.probe().band,
            start,
            end,
        })
    }

    fn large_transfer(&self, query: PsdRequest) -> Option<u64> {
        let bytes = (query.end - query.start)
            .saturating_mul(self.info.channels[query.channel].frame_size as u64);
        (self.info.s3 && self.selection.is_some() && bytes > 64 * 1024 * 1024).then_some(bytes)
    }

    pub(super) fn transfer_controls(&mut self, ui: &mut Ui) -> bool {
        let Some(query) = self.psd_query() else {
            self.approved = None;
            return false;
        };
        if self.approved != Some(query) {
            self.approved = None;
        }
        let Some(bytes) = self.large_transfer(query) else {
            return false;
        };
        if self.approved.is_none() {
            ui.horizontal(|ui| {
                ui.label(format!(
                    "Estimated S3 read · {:.1} MiB",
                    bytes as f64 / 1048576.
                ));
                if ui.button("Run analysis").clicked() {
                    self.approved = Some(query);
                }
            });
            return true;
        }
        if self
            .psd
            .as_ref()
            .is_none_or(|p| p.query != query || p.pending().is_some())
            && ui.button("Cancel analysis").clicked()
        {
            self.approved = None;
            self.backend.cancel();
            self.psd = None;
            return true;
        }
        false
    }

    pub(super) fn pending_psd(&mut self) -> Option<PsdRequest> {
        if !self.drawer || self.mode != MODE {
            return None;
        }
        let query = self.psd_query()?;
        if self.large_transfer(query).is_some() && self.approved != Some(query) {
            return None;
        }
        if self.psd.as_ref().is_none_or(|p| p.query != query) {
            self.psd = Some(Estimate::new(query));
        }
        self.psd.as_ref()?.pending()
    }

    fn psd_center(&self, query: PsdRequest) -> Option<f64> {
        let caps = &self.info.channels[query.channel].captures;
        let i = caps
            .partition_point(|c| c.start <= query.start)
            .saturating_sub(1);
        let center = caps[i].freq?;
        caps[i + 1..]
            .iter()
            .take_while(|c| c.start < query.end)
            .all(|c| c.freq == Some(center))
            .then_some(center)
    }

    pub(super) fn psd_plot(&self, ui: &Ui, rect: Rect, response: eframe::egui::Response) {
        let painter = ui.painter_at(rect);
        let font = FontId::monospace(11.);
        let Some(query) = self.psd_query() else {
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                "No samples in this interval",
                font,
                MUTED,
            );
            return;
        };
        let Some(estimate) = self
            .psd
            .as_ref()
            .filter(|e| e.query == query && e.windows > 0)
        else {
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                "Computing PSD…",
                font,
                MUTED,
            );
            return;
        };
        let plot = Rect::from_min_max(rect.min + vec2(48., 10.), rect.max - vec2(12., 22.));
        if !plot.is_positive() {
            return;
        }
        let db = &estimate.db;
        let axis = FrequencyAxis::new(
            self.psd_center(query).unwrap_or(0.),
            self.info.rate,
            db.len(),
            query.band,
        );
        let peak = db[axis.visible()]
            .iter()
            .copied()
            .fold(f32::NEG_INFINITY, f32::max);
        let top = ((peak + 5.) / 10.).ceil() * 10.;
        let bottom = top - 100.;
        let pos = |i: usize| {
            pos2(
                plot.left() + plot.width() * axis.fraction(i) as f32,
                plot.bottom() - ((db[i] - bottom) / 100.).clamp(0., 1.) * plot.height(),
            )
        };
        let rows = if plot.height() >= 115. {
            5
        } else if plot.height() >= 48. {
            2
        } else {
            1
        };
        for j in 0..=rows {
            let u = j as f32 / rows as f32;
            let y = plot.top() + plot.height() * u;
            painter.hline(plot.x_range(), y, Stroke::new(1., LINE));
            painter.text(
                pos2(plot.left() - 7., y),
                Align2::RIGHT_CENTER,
                format!("{:.0}", top - u * 100.),
                font.clone(),
                MUTED,
            );
        }
        let cols = if plot.width() >= 540. { 4 } else { 2 };
        for j in 0..=cols {
            let u = j as f32 / cols as f32;
            let x = plot.left() + u * plot.width();
            painter.vline(x, plot.y_range(), Stroke::new(1., LINE));
            let align = if j == 0 {
                Align2::LEFT_TOP
            } else if j == cols {
                Align2::RIGHT_TOP
            } else {
                Align2::CENTER_TOP
            };
            painter.text(
                pos2(x, plot.bottom() + 5.),
                align,
                axis_units(axis.hz(u as f64), "Hz", axis.span_hz / cols as f64),
                font.clone(),
                MUTED,
            );
        }
        // Keep the strongest bin in each horizontal pixel, including narrow tones.
        let mut peaks: Vec<usize> =
            Vec::with_capacity(axis.visible().len().min(plot.width() as usize + 1));
        let column = |i| (axis.fraction(i) * plot.width() as f64).floor() as usize;
        for i in axis.visible() {
            if let Some(last) = peaks.last_mut()
                && column(*last) == column(i)
            {
                if db[i] > db[*last] {
                    *last = i;
                }
            } else {
                peaks.push(i);
            }
        }
        if let [single] = peaks.as_slice() {
            painter.circle_filled(pos(*single), 3., ICE);
            painter.text(
                plot.left_top() + vec2(5., 3.),
                Align2::LEFT_TOP,
                "1 bin in band",
                font.clone(),
                MUTED,
            );
        } else {
            painter.add(Shape::line(
                peaks.iter().copied().map(pos).collect(),
                Stroke::new(1.4, ICE),
            ));
        }
        if let Some(mouse) = response.on_hover_cursor(CursorIcon::Crosshair).hover_pos()
            && plot.contains(mouse)
        {
            let i = peaks
                .iter()
                .copied()
                .min_by(|&a, &b| {
                    (pos(a).x - mouse.x)
                        .abs()
                        .total_cmp(&(pos(b).x - mouse.x).abs())
                })
                .unwrap();
            let point = pos(i);
            painter.vline(point.x, plot.y_range(), Stroke::new(1., GOLD));
            painter.circle_filled(point, 3., GOLD);
            let label = format!("{:.2} Hz   {:.2} dBFS/Hz", axis.hz(axis.fraction(i)), db[i]);
            let text = painter.layout_no_wrap(label, font, GOLD);
            let label_x = if point.x <= plot.center().x {
                point.x + 12.
            } else {
                point.x - text.size().x - 12.
            };
            let origin = pos2(
                label_x.clamp(
                    rect.left() + 6.,
                    (rect.right() - text.size().x - 6.).max(rect.left() + 6.),
                ),
                plot.top() + 1.,
            );
            painter.rect_filled(
                Rect::from_min_size(origin, text.size()).expand(4.),
                4.,
                DARK,
            );
            painter.galley(origin, text, GOLD);
        }
    }

    pub(super) fn psd_caption(&self, ui: &mut Ui) {
        let (long, short) = if self.selection.is_some() {
            ("Averaging over A–B", "A–B avg")
        } else {
            ("Cursor average", "Cursor")
        };
        let mut caption = String::new();
        if let Some(query) = self.psd_query() {
            let duration = (query.end - query.start) as f64 / self.info.rate;
            caption.push_str(&format!(" · {}", units(duration, "s")));
            if let Some(e) = &self.psd
                && e.query == query
                && e.windows > 0
            {
                if e.next < query.end {
                    let percent =
                        100. * (e.next - query.start) as f64 / (query.end - query.start) as f64;
                    caption.push_str(&format!(" · {:.0}%", percent.floor()));
                } else {
                    let plural = if e.windows == 1 { "" } else { "s" };
                    caption.push_str(&format!(" · {} FFT{plural}", e.windows));
                }
            }
            if self.psd_center(query).is_none() {
                caption.push_str(" · Δf");
            }
        }
        caption.push_str(" · dBFS/Hz");
        let layout = |prefix| {
            ui.painter()
                .layout_no_wrap(format!("{prefix}{caption}"), FontId::monospace(11.), MUTED)
        };
        let mut text = layout(long);
        if text.size().x > ui.available_width() {
            text = layout(short);
        }
        ui.add(Label::new(text).truncate());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_preserves_rf_bin_spacing_and_crops_to_exact_band_edges() {
        let full = FrequencyAxis::new(915e6, 1e6, 2048, None);
        assert_eq!(full.visible(), 0..2048);
        assert_eq!(full.hz(0.), 914.5e6);
        assert_eq!(full.hz(1.), 915.5e6);
        let zoom = FrequencyAxis::new(
            915e6,
            1e6,
            2048,
            Some(Band {
                center: -0.125,
                width: 0.2,
            }),
        );
        assert_eq!(zoom.hz(0.), 914.775e6);
        assert_eq!(zoom.hz(1.), 914.975e6);
        assert_eq!(zoom.visible(), 820..1229);
        for i in zoom.visible() {
            assert!((0.0..=1.0).contains(&zoom.fraction(i)));
            assert_eq!(zoom.hz(zoom.fraction(i)), full.hz(full.fraction(i - 256)));
        }
    }

    #[test]
    fn sub_bin_selection_shows_the_tuned_center_only() {
        let zoom = FrequencyAxis::new(
            0.,
            1e6,
            256,
            Some(Band {
                center: 0.25,
                width: 0.0001,
            }),
        );
        assert_eq!(zoom.visible(), 128..129);
        assert_eq!(zoom.hz(zoom.fraction(128)), 250_000.);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn large_s3_psd_requires_approval_for_the_exact_selection() {
        let mut info = sigmund_core::recording::Session::demo().describe();
        info.s3 = true;
        info.channels[0].frame_size = 32;
        info.channels[0].len = 10_000_000;
        let backend = Backend::new(&Context::default(), false, None).unwrap();
        let mut scope = Scope::new(info, backend);
        scope.mode = MODE;
        scope.selection = Some([
            Mark::default(),
            Mark {
                time: 3_000_000.,
                freq: 0.,
            },
        ]);
        assert!(scope.pending_psd().is_none());
        scope.approved = scope.psd_query();
        assert!(scope.pending_psd().is_some());
        scope.selection.as_mut().unwrap()[1].time += 1.;
        assert!(scope.pending_psd().is_none());
        scope.selection = None;
        assert!(scope.pending_psd().is_some());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn switching_bands_does_not_change_the_averaging_interval() {
        let info = sigmund_core::recording::Session::demo().describe();
        let backend = Backend::new(&Context::default(), false, None).unwrap();
        let mut scope = Scope::new(info, backend);
        let cursor = scope.psd_query().unwrap();
        scope.selection = Some([
            Mark {
                time: 79999.6,
                freq: 0.25,
            },
            Mark {
                time: 2000.8,
                freq: 0.125,
            },
        ]);
        let full = scope.psd_query().unwrap();
        assert_eq!((full.start, full.end, full.band), (2000, 80000, None));
        scope.tuned = true;
        scope.cursor.time = 120000.;
        let selected = scope.psd_query().unwrap();
        assert_eq!(
            selected.band,
            Some(Band {
                center: 0.1875,
                width: 0.125
            })
        );
        assert_eq!(
            PsdRequest {
                band: None,
                ..selected
            },
            full
        );
        scope.selection = None;
        let moved = scope.psd_query().unwrap();
        assert_eq!(moved.band, None);
        assert_eq!(moved.end - moved.start, cursor.end - cursor.start);
        assert_eq!((moved.start + moved.end) / 2, 120000);
    }
}
