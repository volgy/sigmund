use super::*;
const INK: u32 = 0x0c0f12;
const STEEL: u32 = 0x303840;
const PANEL: u32 = 0x151a1f;
const PAPER: u32 = 0xe2e7eb;
const SOFT: u32 = 0x96a6b4;
const DIM: u32 = 0x738594;
const AMBER: u32 = 0xffb547;
const ICE: u32 = 0x76d6ec;
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}
impl Rect {
    pub fn has(self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
    fn bounds(self) -> Bounds<Pixels> {
        Bounds::new(point(px(self.x), px(self.y)), size(px(self.w), px(self.h)))
    }
}
struct Pen<'a> {
    w: &'a mut Window,
    cx: &'a mut App,
    buttons: Vec<(Rect, Action)>,
    mouse: (f32, f32),
}
impl Pen<'_> {
    fn box_(&mut self, r: Rect, c: u32) {
        self.w.paint_quad(fill(r.bounds(), rgb(c)))
    }
    fn tint(&mut self, r: Rect, c: u32) {
        self.w.paint_quad(fill(r.bounds(), rgba(c)))
    }
    fn frame(&mut self, r: Rect, c: u32) {
        self.w.paint_quad(quad(
            r.bounds(),
            px(0.),
            transparent_black(),
            px(1.),
            rgb(c),
            BorderStyle::default(),
        ))
    }
    fn label(&mut self, x: f32, y: f32, t: impl Into<SharedString>, sz: f32, c: u32) {
        let t = t.into();
        let mut f = font(if sz >= 13. { "Helvetica Neue" } else { "Menlo" });
        if sz >= 13. {
            f.weight = FontWeight::MEDIUM;
        }
        let run = TextRun {
            font: f,
            len: t.len(),
            color: rgb(c).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = self.w.text_system().shape_line(t, px(sz), &[run], None);
        let _ = line.paint(
            point(px(x.round()), px(y.round())),
            px(sz + 4.),
            TextAlign::Left,
            None,
            self.w,
            self.cx,
        );
    }
    fn btn(&mut self, r: Rect, s: &str, a: Action, active: bool) {
        let over = r.has(self.mouse.0, self.mouse.1);
        let (bg, fg, border) = if active {
            (0x362b1e, AMBER, 0x745634)
        } else if over {
            (0x303b45, PAPER, 0x51616e)
        } else {
            (0x1c232a, 0xc1cdd6, 0x303941)
        };
        self.w.paint_quad(quad(
            r.bounds(),
            px(4.),
            rgb(bg),
            px(1.),
            rgb(border),
            BorderStyle::default(),
        ));
        self.label(
            r.x + (r.w - s.chars().count() as f32 * 6.6) / 2.,
            r.y + (r.h - 15.) / 2.,
            s.to_string(),
            11.,
            fg,
        );
        self.buttons.push((r, a))
    }
    fn image(&mut self, r: Rect, clip: Rect, img: Arc<RenderImage>) {
        self.w.with_content_mask(
            Some(ContentMask {
                bounds: clip.bounds(),
            }),
            |w| {
                let _ = w.paint_image(r.bounds(), r.bounds(), px(0.).into(), img, 0, false);
            },
        );
    }
    fn line(&mut self, r: Rect, v: &[f32], c: u32) {
        if v.len() < 2 {
            return;
        }
        let mut path = PathBuilder::stroke(px(1.15));
        for (i, &a) in v.iter().enumerate() {
            let p = point(
                px(r.x + r.w * i as f32 / (v.len() - 1) as f32),
                px(r.y + r.h * (1. - a.clamp(0., 1.))),
            );
            if i == 0 {
                path.move_to(p)
            } else {
                path.line_to(p)
            }
        }
        if let Ok(path) = path.build() {
            self.w.paint_path(path, rgb(c))
        }
    }
}
impl Scope {
    pub(super) fn paint(&mut self, b: Bounds<Pixels>, w: &mut Window, cx: &mut App) {
        let (width, height) = (f32::from(b.size.width), f32::from(b.size.height));
        let mut p = Pen {
            w,
            cx,
            buttons: vec![],
            mouse: self.mouse,
        };
        let side = if self.panel { 230. } else { 0. };
        let right = width - side;
        let data = self.state.data.clone();
        let rate = data.rate;
        let probe = self.probe();
        if self.state.requested != Some(probe) && !self.state.failed {
            self.state.engine.inspect(probe);
            self.state.requested = Some(probe);
        }
        p.box_(rect(0., 0., width, 58.), PANEL);
        p.box_(rect(0., 57., width, 1.), STEEL);
        let _ = p.w.paint_svg(
            rect(16., 12., 32., 32.).bounds(),
            "b-sine.svg".into(),
            Some(include_bytes!("../../design/logos/session/b-sine.svg")),
            TransformationMatrix::unit(),
            rgb(AMBER).into(),
            p.cx,
        );
        p.label(56., 12., "sigmund", 22., PAPER);
        p.box_(rect(160., 15., 1., 28.), STEEL);
        p.btn(rect(177., 15., 68., 28.), "Open…", Action::Open, false);
        p.label(
            263.,
            9.,
            short(&data.name, ((width - 650.) / 8.) as usize),
            14.,
            PAPER,
        );
        p.label(
            263.,
            31.,
            format!(
                "{} CH   ·   {}S/s   ·   {}   ·   {}",
                data.channels.len(),
                unit(rate),
                data.source(self.active).datatype,
                duration(data.len as f64 / rate)
            ),
            10.,
            SOFT,
        );
        for (i, (s, a, on)) in [
            ("Demo", Action::Demo, false),
            ("Metadata", Action::Info, self.dialog == Some(Dialog::Info)),
            ("Analysis", Action::Panel, self.panel),
            ("?", Action::Help, false),
        ]
        .into_iter()
        .enumerate()
        {
            p.btn(
                rect(
                    width - 306. + 77. * i as f32,
                    15.,
                    if i == 3 { 54. } else { 71. },
                    28.,
                ),
                s,
                a,
                on,
            )
        }
        let x = 100.;
        let plot_w = right - x - 15.;
        self.nav = rect(x, 73., plot_w, 40.);
        p.label(16., 74., "OVERVIEW", 11., SOFT);
        p.label(
            16.,
            93.,
            if self.state.failed {
                "ERROR".into()
            } else if self.state.complete {
                "FULL".into()
            } else {
                format!("SCAN {}%", self.state.progress)
            },
            10.,
            if self.state.complete { ICE } else { AMBER },
        );
        p.box_(self.nav, 0x070d16);
        if let Some(img) = self.state.overview.get(self.active) {
            p.image(self.nav, self.nav, img.clone())
        }
        let nx = x + plot_w * (self.view.start / data.len as f64) as f32;
        let nw = (plot_w * (self.view.len / data.len as f64) as f32).max(2.);
        p.tint(rect(x, 73., nx - x, 40.), 0x05080b99);
        p.tint(
            rect(nx + nw, 73., (x + plot_w - nx - nw).max(0.), 40.),
            0x05080b99,
        );
        p.frame(rect(nx, 73., nw, 40.), 0xb89055);
        for x in [nx, nx + nw - 3.] {
            p.box_(rect(x, 84., 3., 18.), AMBER)
        }
        let trace_h = if self.drawer {
            (height * 0.203).clamp(128., 205.)
        } else {
            0.
        };
        let bottom = height - 42. - trace_h;
        let top = 150.;
        let range = self.view.len / rate;
        let step = nice(range / (plot_w / 108.) as f64);
        let t0 = self.view.start / rate;
        let mut ticks = vec![];
        let span = (range / step).ceil().min(256.) as usize;
        p.label(16., 123., "TIME", 11., DIM);
        for i in 0..=span {
            let t = ((t0 / step).ceil() + i as f64) * step;
            let tx = x + ((t - t0) / range) as f32 * plot_w;
            if tx > x + plot_w {
                break;
            }
            if tx < x + plot_w - 55. {
                p.label(tx, 122., tick(t, step), 11., SOFT)
            }
            p.box_(rect(tx, 140., 1., 7.), DIM);
            ticks.push(tx);
        }
        let mut tracks = if self.solo {
            vec![self.active]
        } else {
            self.visible.clone()
        };
        let n = ((bottom - top) / 44.).floor().max(1.) as usize;
        if tracks.len() > n {
            let index = tracks.iter().position(|&x| x == self.active).unwrap_or(0);
            let first = (index / n * n).min(tracks.len() - n);
            tracks = tracks[first..first + n].to_vec()
        }
        // Cancel obsolete work on a jump or scale change. Keep neighboring
        // tiles during small pans, so a continuous gesture can still refine.
        let pos = self.view.start as u64;
        let len = self.view.len as u64;
        if self.state.last_view.is_some_and(|(start, span, scale)| {
            scale != self.scale || start.abs_diff(pos) > len / 2 || span.abs_diff(len) > len / 2
        }) {
            self.state.engine.cancel()
        }
        self.state.last_view = Some((pos, len, self.scale));
        let dy = (bottom - top) / tracks.len() as f32;
        self.tracks.clear();
        self.state.neighbors.clear();
        let mut sparse = false;
        for (i, ch) in tracks.iter().copied().enumerate() {
            let r = rect(x, top + dy * i as f32, plot_w, dy - 5.);
            self.tracks.push((r, ch));
            sparse |= self.track(&mut p, r, ch, &ticks)
        }
        // Only enqueue speculative neighbors once all visible tiles are ready.
        let st = &mut self.state;
        if st.pending.is_empty() && !st.failed {
            for &key in &st.neighbors {
                let id = (key, self.scale);
                if !st.images.contains(&id) && st.engine.request(key, self.scale) {
                    st.pending.insert(id);
                }
            }
        }
        if let Some(marks) = self.marks {
            let xs = marks.map(|m| x + ((m.t - self.view.start) / self.view.len) as f32 * plot_w);
            let left = xs[0].min(xs[1]).max(x);
            let end = xs[0].max(xs[1]).min(x + plot_w);
            if end > left {
                p.tint(rect(left, top, end - left, bottom - top - 5.), 0xffb54713);
            }
            if end > left {
                let [a, b] =
                    marks.map(|m| ((m.f - self.view.low) / self.view.band).clamp(0., 1.) as f32);
                for &(r, _) in &self.tracks {
                    p.frame(
                        rect(
                            left,
                            r.y + r.h * (1. - a.max(b)),
                            end - left,
                            (r.h * (a - b).abs()).max(1.),
                        ),
                        AMBER,
                    );
                }
            }
            for (tx, s) in xs.into_iter().zip(["A", "B"]) {
                if tx >= x && tx <= x + plot_w {
                    p.box_(rect(tx, top, 1., bottom - top - 5.), AMBER);
                    p.box_(rect(tx - 7., top - 16., 15., 16.), AMBER);
                    p.label(tx - 3., top - 16., s, 11., INK);
                }
            }
        }
        if self.drawer {
            self.draw_detail(&mut p, rect(0., bottom, right, trace_h))
        }
        if self.panel {
            self.sidebar(&mut p, right, height)
        }
        p.box_(rect(0., height - 42., width, 42.), 0x191f25);
        p.box_(rect(0., height - 42., width, 1.), STEEL);
        let status = if self.opening {
            "Opening recording…".into()
        } else if !self.message.is_empty() {
            self.message.clone()
        } else if let Some([a, b]) = self.marks {
            let n = (a.t - b.t).abs();
            format!(
                "Δt {}   ·   {:.0} samples   ·   Δf {}Hz   ·   1/Δt {}Hz",
                duration(n / rate),
                n,
                unit(self.selection_freq(a, b)),
                if n > 0. { unit(rate / n) } else { "—".into() }
            )
        } else {
            self.readout()
        };
        p.label(
            17.,
            height - 29.,
            short(&status, ((width - 290.) / 7.3) as usize),
            12.,
            if self.message.is_empty() {
                PAPER
            } else {
                AMBER
            },
        );
        p.label(
            width - 270.,
            height - 28.,
            if self.state.failed {
                "ERROR"
            } else if sparse {
                "PREVIEW"
            } else if !self.state.pending.is_empty() {
                "RENDER"
            } else {
                "READY"
            },
            11.,
            if sparse { AMBER } else { ICE },
        );
        p.btn(
            rect(width - 200., height - 34., 88., 26.),
            "Copy",
            Action::Copy,
            false,
        );
        p.btn(
            rect(width - 105., height - 34., 88., 26.),
            "Traces",
            Action::Drawer,
            self.drawer,
        );
        if matches!(self.dialog, Some(Dialog::Info | Dialog::Help)) {
            self.overlay(&mut p, width, height)
        }
        self.buttons = p.buttons;
    }
    fn track(&mut self, p: &mut Pen, r: Rect, ch: usize, ticks: &[f32]) -> bool {
        let selected = self.active == ch;
        let c = if selected { AMBER } else { PAPER };
        p.box_(
            rect(0., r.y, 97., r.h),
            if selected { 0x25231f } else { PANEL },
        );
        if selected {
            p.box_(rect(0., r.y, 3., r.h), AMBER)
        }
        p.label(13., r.y + 6., format!("CH {:02}", ch + 1), 13., c);
        p.buttons
            .push((rect(0., r.y, 97., r.h), Action::Channel(ch)));
        if r.h > 51. {
            p.btn(
                rect(61., r.y + 5., 26., 20.),
                "S",
                Action::Solo(ch),
                selected && self.solo,
            );
            p.btn(rect(61., r.y + 29., 26., 20.), "×", Action::Hide(ch), false);
        }
        if r.h > 69. {
            p.label(
                12.,
                r.y + r.h - 21.,
                format!("{}Hz", unit(self.view.band * self.state.data.rate)),
                10.,
                DIM,
            )
        }
        let v = self.view;
        let st = &mut self.state;
        let src = st.data.source(ch);
        let shift = self.shifts[ch] as f64;
        let xat = |t: f64| r.x + ((t - v.start - shift) / v.len) as f32 * r.w;
        let yat = |f: f64| r.y + (1. - ((f - v.low) / v.band) as f32) * r.h;
        let y = yat(0.5);
        let h = r.h / v.band as f32;
        p.box_(r, 0x070e17);
        let start = (v.start + shift).max(0.) as u64;
        let end = ((v.start + v.len + shift).ceil() as u64).min(src.len);
        let step = ((v.len / r.w as f64).max(1.) as u64)
            .next_power_of_two()
            .max((self.cfg.n / self.cfg.overlap) as u64);
        // Select enough FFT bins for this zoom. Quantize the extent so
        // adjacent pans can share the same max-pooled spectral tiles.
        let n = self.cfg.n;
        let bins = ((v.band * n as f64).ceil() as usize)
            .next_power_of_two()
            .clamp(n.min(1024), n);
        let first_bin = (((v.low + 0.5 + v.band * 0.5) * n as f64) as usize)
            .saturating_sub(bins / 2)
            .min(n - bins);
        // Max-pool before the GPU scales the image. Bilinear sampling on
        // its own drops narrow peaks when many channels share a display.
        let physical_rows = (h * bins as f32 / n as f32 * p.w.scale_factor()).max(1.);
        let rows = 1usize << (physical_rows.log2().floor() as u32).min(10);
        let mut key = Tile {
            rows: rows.min(bins),
            first_bin,
            bins,
            ch,
            start: 0,
            step,
            cfg: self.cfg,
        };
        let sparse = key.sparse();
        let summary_only = sparse && v.len >= st.data.len as f64 * 0.12;
        if let Some(img) = st.overview.get(ch)
            && v.len * 4096. > st.data.len as f64
        {
            p.image(
                rect(xat(0.), y, r.w * (st.data.len as f64 / v.len) as f32, h),
                r,
                img.clone(),
            )
        }
        if !summary_only {
            let span = key.span();
            key.start = start / span * span;
            if key.start >= span && key.start < end {
                st.neighbors.push(Tile {
                    start: key.start - span,
                    ..key
                });
            }
            while key.start < end {
                let id = (key, self.scale);
                if let Some(img) = st.images.get(&id) {
                    let l = xat(key.start as f64);
                    let right = xat((key.start + span) as f64);
                    let tile_y = yat((first_bin + bins) as f64 / n as f64 - 0.5);
                    let tile_h = h * bins as f32 / n as f32;
                    p.image(rect(l, tile_y, right - l, tile_h), r, img.clone())
                } else if !st.failed
                    && !st.pending.contains(&id)
                    && st.engine.request(key, self.scale)
                {
                    st.pending.insert(id);
                }
                key.start += span;
            }
            if key.start < src.len && start < end {
                st.neighbors.push(key);
            }
        }
        for tx in ticks {
            p.tint(rect(*tx, r.y, 1., r.h), 0xbddef21b);
        }
        let rate = st.data.rate;
        for i in 1..4 {
            let f = v.low + v.band * i as f64 / 4.;
            p.tint(rect(r.x, yat(f), r.w, 1.), 0xb4d1ee16);
            if r.h > 95. || i == 2 && r.h > 52. {
                let mid = src
                    .segment((self.cursor.t + shift) as u64)
                    .1
                    .freq
                    .unwrap_or(0.);
                let text = if mid != 0. {
                    format!("{:.3} MHz", (mid + f * rate) / 1e6)
                } else {
                    format!("{}Hz", unit(f * rate))
                };
                p.tint(rect(r.x + 3., yat(f) - 8., 75., 16.), 0x070e1777);
                p.label(r.x + 7., yat(f) - 7., text, 10., 0x9fb6cb);
            }
        }
        for pair in src.captures.windows(2) {
            let (prev, cap) = (&pair[0], &pair[1]);
            let x = xat(cap.start as f64);
            if x >= r.x && x < r.x + r.w {
                p.box_(rect(x, r.y, 1., r.h), AMBER);
                let missing =
                    cap.index as i128 - prev.index as i128 - (cap.start - prev.start) as i128;
                if x + 112. < r.x + r.w {
                    let label = if missing != 0 {
                        format!("Δn {missing:+}")
                    } else if let Some(f) = cap.freq {
                        format!("{}Hz", unit(f))
                    } else {
                        "Capture".to_string()
                    };
                    p.label(x + 4., r.y + 2., label, 10., AMBER);
                }
            }
        }
        if self.annotations
            && let Some(m) = &src.meta
        {
            for a in m.annotations() {
                let t = a.sample_start.saturating_sub(src.offset);
                if t > end {
                    break;
                }
                let (i, seg) = src.segment(t);
                let stop = a
                    .sample_count
                    .map_or_else(|| src.end(i), |n| t.saturating_add(n));
                if stop < start {
                    continue;
                }
                let x = xat(t as f64).max(r.x);
                let freq = |f: f64| yat((f - seg.freq.unwrap_or(0.)) / rate).clamp(r.y, r.y + r.h);
                let upper = a.freq_upper_edge.map_or(r.y, freq);
                let lower = a.freq_lower_edge.map_or(r.y + r.h, freq);
                let width = xat(stop as f64).min(r.x + r.w) - x;
                if lower > upper && width > 0. {
                    p.frame(rect(x, upper, width, lower - upper), 0x72d7be);
                    if width > 42. {
                        p.label(
                            x + 4.,
                            upper + 2.,
                            short(
                                a.label.as_deref().unwrap_or("Annotation"),
                                (width / 7.) as usize,
                            ),
                            10.,
                            0xabf6d7,
                        )
                    }
                }
            }
        }
        if let Some(b) = self.band {
            let y0 = yat(b.center + b.width / 2.).max(r.y);
            let y1 = yat(b.center - b.width / 2.).min(r.y + r.h);
            if y1 >= y0 {
                p.tint(rect(r.x, y0, r.w, y1 - y0), 0xffb54724);
                p.frame(rect(r.x, y0, r.w, (y1 - y0).max(1.)), AMBER)
            }
        }
        let x = xat(self.cursor.t + shift);
        if x >= r.x && x <= r.x + r.w {
            p.tint(rect(x, r.y, 1., r.h), 0xeaf3ffb0)
        }
        if r.has(p.mouse.0, p.mouse.1) {
            p.tint(rect(r.x, p.mouse.1, r.w, 1.), 0xeaf3ffa0)
        }
        sparse
    }
    fn draw_detail(&self, p: &mut Pen, r: Rect) {
        let split = (r.w * 0.62).round();
        p.box_(r, PANEL);
        p.label(
            15.,
            r.y + 10.,
            format!("CH {:02}", self.active + 1),
            12.,
            AMBER,
        );
        for (i, name) in ["I/Q", "AMP", "PHASE", "FREQ"].into_iter().enumerate() {
            p.btn(
                rect(74. + i as f32 * 61., r.y + 6., 56., 24.),
                name,
                Action::Mode([0, 2, 3, 4][i]),
                self.mode == [0, 2, 3, 4][i],
            );
        }
        p.label(split + 12., r.y + 11., "SPECTRUM", 11., SOFT);
        p.label(r.w - 86., r.y + 11., "dBFS / bin", 11., SOFT);
        let a = rect(14., r.y + 37., split - 23., r.h - 59.);
        let b = rect(split + 10., a.y, r.w - split - 25., a.h);
        for q in [a, b] {
            p.box_(q, 0x0a1016);
            for j in 1..8 {
                p.box_(rect(q.x + q.w * j as f32 / 8., q.y, 1., q.h), 0x1c2833);
            }
            for j in 1..4 {
                p.box_(rect(q.x, q.y + q.h * j as f32 / 4., q.w, 1.), 0x22303a);
            }
        }
        if let Some(d) = &self.state.detail
            && !d.spectrum.is_empty()
            && d.probe.channel == self.active
        {
            let fs = self.state.data.rate;
            if self.mode == 0 {
                p.line(a, &d.trace(1, a.w as usize), AMBER)
            }
            p.line(a, &d.trace(self.mode, a.w as usize), ICE);
            let spec = d
                .spectrum
                .chunks(d.spectrum.len().div_ceil(b.w as usize))
                .map(|s| {
                    (s.iter().copied().fold(-200., f32::max) - self.scale.0 as f32)
                        / (self.scale.1 - self.scale.0) as f32
                })
                .collect::<Vec<_>>();
            p.line(b, &spec, AMBER);
            p.label(
                a.x,
                a.y + a.h + 3.,
                format!(
                    "{}   ·   {} samples   ·   {}",
                    duration(d.first as f64 / fs),
                    d.iq.len(),
                    if d.probe.band.is_some() {
                        "TUNED"
                    } else {
                        "BASEBAND"
                    }
                ),
                10.,
                SOFT,
            );
            let mid = self
                .state
                .data
                .source(self.active)
                .segment(d.probe.time.max(0) as u64)
                .1
                .freq
                .unwrap_or(0.);
            for (i, f) in [-0.5, 0., 0.5].into_iter().enumerate() {
                p.label(
                    b.x + (b.w - 64.) * i as f32 / 2.,
                    a.y + a.h + 3.,
                    format!("{}Hz", unit(mid + fs * f)),
                    10.,
                    SOFT,
                )
            }
        }
    }
    fn sidebar(&self, p: &mut Pen, x: f32, height: f32) {
        use super::Action::*;
        p.box_(rect(x, 58., 230., height - 100.), PANEL);
        p.box_(rect(x, 58., 1., height - 100.), STEEL);
        let x = x + 15.;
        let mut y = 73.;
        let gap = ((height - 595.) / 11.).clamp(0., 10.);
        let header = |p: &mut Pen, y: f32, title: &str| {
            p.label(x, y, title.to_owned(), 11., SOFT);
            let end = x + title.len() as f32 * 6.7 + 12.;
            p.box_(rect(end, y + 7., x + 200. - end, 1.), STEEL);
        };
        let row = |p: &mut Pen, y: f32, s: &str, value: String, a: Action, b: Action| {
            p.label(x, y + 5., s.to_owned(), 11., SOFT);
            p.btn(rect(x + 70., y, 28., 25.), "−", a, false);
            p.label(x + 104., y + 5., value, 11., PAPER);
            p.btn(rect(x + 172., y, 28., 25.), "+", b, false);
        };
        header(p, y, "VIEW");
        y += 21. + gap;
        for (i, (name, a)) in [
            ("Fit", Fit),
            ("Focus", Focus),
            ("Back", Undo),
            ("−", Zoom(2.)),
            ("+", Zoom(0.5)),
        ]
        .into_iter()
        .enumerate()
        {
            let (dx, w) = [(0., 35.), (39., 45.), (88., 42.), (134., 31.), (169., 31.)][i];
            p.btn(rect(x + dx, y, w, 26.), name, a, false);
        }
        y += 34. + gap;
        header(p, y, "SPECTROGRAM");
        y += 21. + gap;
        row(p, y, "FFT", self.cfg.n.to_string(), Fft(-1), Fft(1));
        y += 30. + gap;
        p.btn(
            rect(x, y, 108., 26.),
            WINDOWS[self.cfg.window],
            Window,
            false,
        );
        p.btn(
            rect(x + 114., y, 86., 26.),
            &format!("{}% OVL", 100 - 100 / self.cfg.overlap),
            Overlap,
            false,
        );
        y += 33. + gap;
        header(p, y, "POWER  /  dBFS");
        y += 20.;
        for i in 0..100 {
            let [b, g, r, _] = engine::color(i as f32 / 99.);
            p.box_(
                rect(x + 2. * i as f32, y, 2., 8.),
                u32::from_be_bytes([0, r, g, b]),
            )
        }
        y += 16.;
        row(
            p,
            y,
            "Ceiling",
            self.scale.1.to_string(),
            Power(true, -5),
            Power(true, 5),
        );
        y += 30.;
        row(
            p,
            y,
            "Floor",
            self.scale.0.to_string(),
            Power(false, -5),
            Power(false, 5),
        );
        y += 34. + gap;
        header(p, y, "PASSBAND");
        y += 21. + gap;
        p.btn(
            rect(x, y, 200., 26.),
            if self.band.is_some() {
                "Return to full band"
            } else {
                "Isolate selection"
            },
            Tune,
            self.band.is_some(),
        );
        y += 33.;
        if let Some(b) = self.band {
            p.label(
                x,
                y,
                format!(
                    "BW {}Hz   Δ {}Hz",
                    unit(b.width * self.state.data.rate),
                    unit(b.center * self.state.data.rate)
                ),
                10.,
                AMBER,
            );
            y += 18.;
        }
        header(p, y, "CHANNELS");
        y += 20. + gap;
        p.btn(rect(x, y, 26., 25.), "‹", Next(-1), false);
        p.label(
            x + 33.,
            y + 5.,
            format!("{:02}/{:02}", self.active + 1, self.shifts.len()),
            11.,
            PAPER,
        );
        p.btn(rect(x + 73., y, 26., 25.), "›", Next(1), false);
        p.btn(
            rect(x + 105., y, 45., 25.),
            "Solo",
            Solo(self.active),
            self.solo,
        );
        p.btn(rect(x + 155., y, 45., 25.), "All", All, false);
        y += 30.;
        row(
            p,
            y,
            "Shift",
            self.shifts[self.active].to_string(),
            Shift(-1),
            Shift(1),
        );
        y += 30.;
        for (i, (s, a)) in [
            ("↑", Move(-1)),
            ("↓", Move(1)),
            ("Hide", Hide(self.active)),
            ("Labels", Annotations),
        ]
        .into_iter()
        .enumerate()
        {
            let (dx, w) = [(0., 32.), (37., 32.), (74., 53.), (132., 68.)][i];
            p.btn(rect(x + dx, y, w, 25.), s, a, i == 3 && self.annotations)
        }
        y += 36. + gap;
        let data = &self.state.data;
        let src = data.source(self.active);
        if y + 50. < height - 42. {
            header(p, y, "SOURCE");
            y += 22.;
            p.label(x, y, short(&src.name, 29), 11., PAPER);
            y += 18.;
            let seg = src.segment(self.probe().time.max(0) as u64).1;
            p.label(
                x,
                y,
                format!(
                    "{}  ·  {} {}",
                    seg.freq
                        .map(|v| format!("{}Hz", unit(v)))
                        .unwrap_or("Baseband".into()),
                    src.captures.len(),
                    if src.captures.len() == 1 {
                        "capture"
                    } else {
                        "captures"
                    }
                ),
                10.,
                SOFT,
            );
        }
        if !data.warning.is_empty() {
            p.label(x, height - 64., short(&data.warning, 32), 10., AMBER)
        }
    }
    fn overlay(&self, p: &mut Pen, w: f32, h: f32) {
        let x = (w - 640.) / 2.;
        let y = (h - 494.) / 2.;
        p.buttons.clear();
        p.tint(rect(0., 0., w, h), 0x030608cf);
        p.box_(rect(x, y, 640., 494.), PANEL);
        p.frame(rect(x, y, 640., 494.), STEEL);
        p.btn(
            rect(x + 554., y + 16., 65., 26.),
            "Close",
            Action::Close,
            false,
        );
        if self.dialog == Some(Dialog::Help) {
            p.label(x + 24., y + 15., "sigmund", 21., PAPER);
            p.label(x + 24., y + 49., "Psychoanalysis for signals.", 13., AMBER);
            for (i, (key, desc)) in [
                ("O   /   I", "Open recording   /   Inspect metadata"),
                ("Drag   /   Z", "Select A and B   /   Zoom to selection"),
                ("Pinch   /   Wheel", "Zoom around the pointer"),
                ("Scroll   /   Right-drag", "Pan through time"),
                ("Option + scroll", "Zoom the frequency axis"),
                ("F   /   Backspace", "Fit recording   /   Previous view"),
                (
                    "1–9   /   ↑ ↓   /   S",
                    "Select channel   /   Cycle   /   Solo",
                ),
                (
                    "T   /   Drag band",
                    "Isolate the selection   /   Move passband",
                ),
                (
                    "C   /   Esc",
                    "Copy measurements   /   Reset cursors and tuner",
                ),
                ("D   /   P", "Toggle traces   /   Analysis panel"),
                (
                    "PREVIEW",
                    "Sparse or reduced detail. Zoom in for exact bins.",
                ),
                (
                    "SHIFT",
                    "Positive offsets read later samples on this channel.",
                ),
            ]
            .iter()
            .enumerate()
            {
                p.label(x + 24., y + 87. + i as f32 * 28., *key, 11., ICE);
                p.label(x + 209., y + 86. + i as f32 * 28., *desc, 13., PAPER);
            }
            p.btn(
                rect(x + 24., y + 442., 172., 29.),
                "Clear overview cache",
                Action::Clear,
                false,
            )
        } else {
            p.label(x + 24., y + 18., "Recording metadata", 18., PAPER);
            for (i, line) in self.info.iter().skip(self.info_start).take(21).enumerate() {
                p.label(x + 24., y + 59. + i as f32 * 19., line.clone(), 12., SOFT)
            }
            p.label(
                x + 24.,
                y + 464.,
                format!(
                    "Line {} / {}    ·    Scroll to inspect",
                    self.info_start + 1,
                    self.info.len()
                ),
                11.,
                AMBER,
            )
        }
    }
}
fn short(s: &str, n: usize) -> String {
    if s.chars().count() > n {
        format!(
            "{}…",
            s.chars().take(n.saturating_sub(1)).collect::<String>()
        )
    } else {
        s.into()
    }
}
fn unit(f: f64) -> String {
    let (s, u) = if f.abs() >= 1e9 {
        (1e9, "G")
    } else if f.abs() >= 1e6 {
        (1e6, "M")
    } else if f.abs() >= 1e3 {
        (1e3, "k")
    } else {
        (1., "")
    };
    format!(
        "{} {u}",
        format!("{:.3}", f / s)
            .trim_end_matches('0')
            .trim_end_matches('.')
    )
}
fn duration(t: f64) -> String {
    tick(t, t.abs())
}
fn tick(t: f64, step: f64) -> String {
    let (unit, label) = if step >= 1. {
        (1., "s")
    } else if step >= 1e-3 {
        (1e3, "ms")
    } else if step >= 1e-6 {
        (1e6, "µs")
    } else {
        (1e9, "ns")
    };
    format!(
        "{} {label}",
        format!("{:.3}", t * unit)
            .trim_end_matches('0')
            .trim_end_matches('.')
    )
}
fn nice(x: f64) -> f64 {
    let base = 10f64.powf(x.log10().floor());
    [1., 2., 5., 10.]
        .into_iter()
        .find(|n| n * base >= x)
        .unwrap_or(10.)
        * base
}
