//! SigMF regions share the track's coordinates and pointer response.
use super::*;
use sigmund_core::recording::Segment;

pub(super) struct Overlays {
    pub enabled: bool,
    tracks: Vec<TrackAnnotations>,
    pending: u64,
    error: Option<String>,
}

impl Default for Overlays {
    fn default() -> Self {
        Self {
            enabled: true,
            tracks: vec![],
            pending: 0,
            error: None,
        }
    }
}

impl Overlays {
    pub fn button(&mut self, ui: &mut Ui) {
        let button = ui.toggle_value(&mut self.enabled, "Annotations");
        if let Some(error) = &self.error {
            button.on_hover_text(format!("{error}\nTurn annotations off and on to retry"));
            if !self.enabled {
                self.error = None;
            } else {
                ui.colored_label(GOLD, "!").on_hover_text(error);
            }
        } else {
            button.on_hover_text("Show or hide annotations on all tracks");
        }
    }

    fn track(&self, ch: usize) -> Option<&TrackAnnotations> {
        self.tracks.iter().find(|t| t.channels.contains(&ch))
    }

    pub fn missing(&self, visible: &[usize]) -> Option<u64> {
        if !self.enabled || self.error.is_some() {
            return None;
        }
        let mut mask = 0;
        for &ch in visible {
            if self.track(ch).is_none() {
                mask |= 1 << ch;
            }
        }
        (mask != 0).then_some(mask)
    }

    pub fn pending(&self) -> bool {
        self.pending != 0
    }

    pub fn request(&mut self, backend: &mut Backend, key: &str, mask: u64) {
        match backend.request(Request::Analyze {
            key: key.into(),
            job: Job::Annotations(mask),
        }) {
            Ok(()) => self.pending = mask,
            Err(e) => self.error = Some(e),
        }
    }

    // An overlay error must not block the trace or the spectrogram.
    pub fn receive(&mut self, reply: Option<sigmund_core::analysis::Response>) {
        let mask = std::mem::take(&mut self.pending);
        match reply {
            None => {} // Cancelled on pan. Ask again when the view settles.
            Some(Ok(Reply::Annotations(tracks)))
                if (0..64).all(|ch| {
                    mask & (1 << ch) == 0 || tracks.iter().any(|t| t.channels.contains(&ch))
                }) =>
            {
                self.tracks.extend(tracks)
            }
            Some(Err(e)) => self.error = Some(e),
            _ => self.error = Some("Invalid annotation response".into()),
        }
    }

    pub fn paint(
        &self,
        response: &eframe::egui::Response,
        p: &Painter,
        rect: Rect,
        view: View,
        info: &Recording,
        ch: usize,
    ) {
        if !self.enabled {
            return;
        }
        let Some(track) = self.track(ch) else { return };
        let channel = &info.channels[ch];
        let mut labels = Vec::new();
        let pointer = response.hover_pos().filter(|_| !response.dragged());
        // One annotation may cross thousands of captures. Bound paint work at
        // overview scale without truncating the original list in Metadata.
        let mut remaining = 4096;
        'items: for item in &track.items {
            let mut labelled = false;
            for area in regions(item, channel, view, info.rate, rect) {
                if remaining == 0 {
                    p.text(
                        rect.right_bottom() - vec2(5., 4.),
                        Align2::RIGHT_BOTTOM,
                        "Annotation preview · zoom in",
                        FontId::proportional(12.),
                        GOLD,
                    );
                    break 'items;
                }
                remaining -= 1;
                p.rect_filled(area, 1., Color32::from_rgba_unmultiplied(183, 153, 255, 19));
                p.rect_stroke(
                    area,
                    1.,
                    Stroke::new(1., Color32::from_rgba_unmultiplied(198, 172, 255, 162)),
                    StrokeKind::Inside,
                );
                if !labelled && labels.len() < 64 {
                    labelled = place_label(p, item, area, rect, &mut labels);
                }
            }
        }
        for LabelBox {
            bounds,
            text,
            item,
            shortened,
        } in labels
        {
            let hovered = pointer.is_some_and(|pos| bounds.contains(pos));
            let fill = if hovered {
                Color32::from_rgb(83, 61, 121)
            } else {
                Color32::from_rgba_unmultiplied(42, 32, 68, 225)
            };
            p.rect_filled(bounds, 3., fill);
            p.galley(bounds.min + vec2(4., 1.), text, PAPER);
            if hovered && (!item.comment.is_empty() || shortened) {
                Tooltip::for_enabled(response)
                    .at_pointer()
                    .gap(12.)
                    .width(310.)
                    .show(|ui| {
                        ui.add(Label::new(RichText::new(&item.label).strong().color(LILAC)).wrap());
                        if !item.comment.is_empty() {
                            ui.add(Label::new(&item.comment).wrap());
                        }
                    });
            }
        }
    }
}

// Map stored sample indices into each intersecting capture independently.
// A gap or a retune splits one annotation into distinct rectangles.
fn regions<'a>(
    item: &'a Annotation,
    channel: &'a Channel,
    view: View,
    rate: f64,
    rect: Rect,
) -> impl Iterator<Item = Rect> + 'a {
    let start = channel.captures.partition_point(|cap| {
        cap.frame(cap.end) <= item.frames.start || cap.end as f64 <= view.start
    });
    channel.captures[start..]
        .iter()
        .take_while(move |cap| {
            cap.stored < item.frames.end && (cap.start as f64) < view.start + view.span
        })
        .filter_map(move |cap| region(item, cap, view, rate, rect))
}

fn region(item: &Annotation, cap: &Segment, view: View, rate: f64, rect: Rect) -> Option<Rect> {
    let first = cap.start + item.frames.start.saturating_sub(cap.stored);
    let end = cap.start + (item.frames.end.min(cap.frame(cap.end)) - cap.stored);
    let left = (first as f64).max(view.start);
    let right = (end as f64).min(view.start + view.span);
    if right <= left {
        return None;
    }
    let (lo, hi) = item.frequencies.map_or((-0.5, 0.5), |(lo, hi)| {
        let center = cap.freq.unwrap_or(0.);
        ((lo - center) / rate, (hi - center) / rate)
    });
    if hi < view.low || lo > view.low + view.band {
        return None;
    }
    let x = |t| rect.left() + ((t - view.start) / view.span) as f32 * rect.width();
    let y = |f| rect.bottom() - ((f - view.low) / view.band) as f32 * rect.height();
    let min = pos2(x(left), y(hi.min(view.low + view.band)));
    let max = pos2(x(right), y(lo.max(view.low)));
    // Keep subpixel events visible when zoomed out.
    Some(Rect::from_min_max(
        min.min(rect.max - Vec2::splat(1.)),
        max.max(min + Vec2::splat(1.)).min(rect.max),
    ))
}

const LILAC: Color32 = Color32::from_rgb(225, 209, 255);

struct LabelBox<'a> {
    bounds: Rect,
    text: std::sync::Arc<Galley>,
    item: &'a Annotation,
    shortened: bool,
}

fn place_label<'a>(
    p: &Painter,
    item: &'a Annotation,
    area: Rect,
    track: Rect,
    labels: &mut Vec<LabelBox<'a>>,
) -> bool {
    let mut caption: String = item.label.chars().take(24).collect();
    if caption.len() < item.label.len() {
        caption.push('…');
    }
    caption = caption.replace(['\r', '\n'], " ");
    let shortened = caption != item.label;
    let text = p.layout_no_wrap(caption, FontId::proportional(11.), LILAC);
    let size = text.size() + vec2(8., 2.);
    if size.x > track.width() || size.y > track.height() {
        return false;
    }
    let left = area.left().min(track.right() - size.x);
    let right = (area.right() - size.x).max(track.left());
    // Prefer the space above the band to keep the signal itself visible.
    for y in [
        area.top() - size.y,
        area.bottom(),
        area.top(),
        area.bottom() - size.y,
    ] {
        if y < track.top() || y + size.y > track.bottom() {
            continue;
        }
        for x in [left, right] {
            let bounds = Rect::from_min_size(pos2(x, y), size);
            if labels
                .iter()
                .all(|other| !other.bounds.expand(1.).intersects(bounds))
            {
                labels.push(LabelBox {
                    bounds,
                    text,
                    item,
                    shortened,
                });
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_at_gaps_and_retunes_and_clip_both_axes() {
        let cap = |start, stored, freq| Segment {
            start,
            end: start + 10,
            stored,
            freq,
            utc: None,
            index: None,
        };
        let channel = Channel {
            name: "test".into(),
            datatype: "ci8".into(),
            frame_size: 2,
            offset: 100,
            len: 20,
            captures: vec![cap(5, 0, Some(100.)), cap(20, 10, Some(125.))],
        };
        let mut item = Annotation {
            frames: 5..15,
            frequencies: Some((100., 125.)),
            label: "Test".into(),
            comment: String::new(),
        };
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(300., 100.));
        let areas =
            |item: &Annotation, view| regions(item, &channel, view, 100., rect).collect::<Vec<_>>();
        assert_eq!(
            areas(&item, View::fit(30)),
            [
                Rect::from_min_max(pos2(100., 25.), pos2(150., 50.)),
                Rect::from_min_max(pos2(200., 50.), pos2(250., 75.)),
            ]
        );
        let zoom = View {
            start: 12.,
            span: 10.,
            low: 0.125,
            band: 0.25,
        };
        assert_eq!(
            areas(&item, zoom),
            [Rect::from_min_max(pos2(0., 50.), pos2(90., 100.))]
        );
        item.frequencies = None;
        assert_eq!(
            areas(&item, zoom),
            [
                Rect::from_min_max(pos2(0., 0.), pos2(90., 100.)),
                Rect::from_min_max(pos2(240., 0.), pos2(300., 100.)),
            ]
        );
        assert!(
            areas(
                &item,
                View {
                    start: 15.,
                    span: 5.,
                    ..zoom
                }
            )
            .is_empty()
        );
    }

    #[test]
    fn hidden_annotations_do_not_load_or_discard_shared_tracks() {
        let mut overlays = Overlays::default();
        overlays.pending = overlays.missing(&[1, 63]).unwrap();
        assert_eq!(overlays.pending, 2 | (1u64 << 63));
        overlays.receive(Some(Ok(Reply::Annotations(vec![
            TrackAnnotations {
                channels: 0..3,
                items: vec![],
            },
            TrackAnnotations {
                channels: 63..64,
                items: vec![],
            },
        ]))));
        overlays.enabled = false;
        assert_eq!(overlays.missing(&[0, 3]), None);
        overlays.enabled = true;
        assert_eq!(overlays.missing(&[0, 1, 2, 3, 63]), Some(8));
    }
}
