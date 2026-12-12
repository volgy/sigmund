mod paint;
use crate::{
    dsp::*,
    engine::{self, Engine, Event, Scale, Tile},
    recording::{Raw, Session, is_sigmf},
};
use gpui_kit::{
    component::input::{Input, InputState},
    *,
};
use lru::LruCache;
use paint::Rect;
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Action {
    Open,
    Demo,
    Fit,
    Zoom(f64),
    Focus,
    Undo,
    Panel,
    Drawer,
    Copy,
    Info,
    Help,
    Close,
    Fft(i32),
    Window,
    Overlap,
    Power(bool, i32),
    Tune,
    Mode(usize),
    Channel(usize),
    Solo(usize),
    Hide(usize),
    Move(i32),
    Shift(i64),
    All,
    Clear,
    Next(i32),
    Annotations,
}
#[derive(Clone, Copy, Debug)]
struct View {
    start: f64,
    len: f64,
    low: f64,
    band: f64,
}
impl View {
    fn fit(len: u64) -> Self {
        Self {
            start: 0.,
            len: len as f64,
            low: -0.5,
            band: 1.,
        }
    }
    fn clamp(&mut self, len: u64) {
        self.len = self.len.clamp(16f64.min(len as f64), len as f64);
        self.start = self.start.clamp(0., len as f64 - self.len);
        self.band = self.band.clamp(1. / 512., 1.);
        self.low = self.low.clamp(-0.5, 0.5 - self.band);
    }
}
#[derive(Clone, Copy, Debug, Default)]
struct Mark {
    t: f64,
    f: f64,
}
#[derive(Clone, Copy)]
enum Drag {
    Select(usize, usize, Mark),
    Pan(f32, f64),
    Overview(f64),
    Tune(usize, f64),
}
#[derive(Clone, Copy, PartialEq)]
enum Dialog {
    Help,
    Info,
    Raw,
}
struct AppData {
    data: Arc<Session>,
    engine: Engine,
    images: LruCache<(Tile, Scale), Arc<RenderImage>>,
    pending: HashSet<(Tile, Scale)>,
    neighbors: Vec<Tile>,
    overview: Vec<Arc<RenderImage>>,
    summary: Arc<Vec<Vec<u8>>>,
    version: usize,
    last_view: Option<(u64, u64, Scale)>,
    complete: bool,
    progress: u8,
    detail: Option<Detail>,
    requested: Option<Probe>,
    failed: bool,
}
impl AppData {
    fn new(data: Arc<Session>) -> Self {
        let engine = Engine::new(data.clone());
        Self {
            data,
            engine,
            images: LruCache::new(512.try_into().unwrap()),
            pending: HashSet::new(),
            neighbors: Vec::new(),
            overview: vec![],
            summary: Arc::default(),
            version: 0,
            last_view: None,
            complete: false,
            progress: 0,
            detail: None,
            requested: None,
            failed: false,
        }
    }
    fn release(&mut self, w: &mut Window) {
        while let Some((_, img)) = self.images.pop_lru() {
            let _ = w.drop_image(img);
        }
        for img in self.overview.drain(..) {
            let _ = w.drop_image(img);
        }
    }
}
pub struct Scope {
    focus: FocusHandle,
    state: AppData,
    view: View,
    history: Vec<View>,
    last_gesture: Instant,
    cfg: Settings,
    scale: Scale,
    active: usize,
    visible: Vec<usize>,
    solo: bool,
    shifts: Vec<i64>,
    marks: Option<[Mark; 2]>,
    cursor: Mark,
    band: Option<Band>,
    mode: usize,
    buttons: Vec<(Rect, Action)>,
    tracks: Vec<(Rect, usize)>,
    nav: Rect,
    mouse: (f32, f32),
    drag: Option<Drag>,
    panel: bool,
    drawer: bool,
    annotations: bool,
    dialog: Option<Dialog>,
    info_start: usize,
    info: Vec<String>,
    inputs: Vec<Entity<InputState>>,
    raw_path: Option<PathBuf>,
    message: String,
    notice: Instant,
    opening: bool,
    load_id: u64,
}
impl Scope {
    pub fn new(path: Option<PathBuf>, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(w, cx);
        let inputs = ["ci16_le", "10000000", "915000000", "1"]
            .into_iter()
            .map(|s| cx.new(|cx| InputState::new(w, cx).default_value(s)))
            .collect();
        let demo = Session::demo();
        let mut app = Self {
            focus,
            view: View::fit(demo.len),
            state: AppData::new(demo),
            history: vec![],
            last_gesture: Instant::now(),
            cfg: Settings::default(),
            scale: Scale(-105, -30),
            active: 0,
            visible: (0..4).collect(),
            solo: false,
            shifts: vec![0; 8],
            marks: None,
            cursor: Mark {
                t: 414720.,
                f: 0.205,
            },
            mode: 2,
            band: None,
            buttons: vec![],
            tracks: vec![],
            nav: Rect::default(),
            mouse: (-1., -1.),
            drag: None,
            panel: true,
            drawer: true,
            annotations: true,
            dialog: None,
            info_start: 0,
            info: vec![],
            inputs,
            raw_path: None,
            message: String::new(),
            notice: Instant::now(),
            opening: false,
            load_id: 0,
        };
        if let Some(path) = path {
            app.choose(path, cx)
        }
        cx.spawn_in(w, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(12))
                    .await;
                if this
                    .update_in(cx, |app, w, cx| {
                        if app.poll(w) {
                            cx.notify()
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        #[cfg(feature = "snapshot")]
        if std::env::var_os("SIGMUND_FRAME_TEST").is_some() {
            cx.spawn_in(w, async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                this.update_in(cx, |s, w, cx| {
                    s.act(Action::All, w, cx);
                    s.zoom(0.5, 0.5, None);
                    s.frame_test(w, cx, Vec::new());
                })
                .unwrap();
                cx.background_executor()
                    .timer(Duration::from_secs(12))
                    .await;
                let _ = cx.update(|_, cx| {
                    eprintln!(
                        "Frame benchmark timed out. Keep the window visible during the test."
                    );
                    cx.quit();
                });
            })
            .detach();
        }
        #[cfg(feature = "snapshot")]
        if let Ok(path) = std::env::var("SIGMUND_SNAPSHOT") {
            cx.spawn_in(w, async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if std::env::var_os("SIGMUND_EIGHT").is_some() {
                    // Drive real event dispatch so a snapshot also verifies
                    // focus, hit-testing, linked selection and tuner controls.
                    this.update_in(cx, |s, w, cx| s.act(Action::All, w, cx))
                        .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(200))
                        .await;
                    let r = this.update_in(cx, |s, _, _| s.tracks[0].0).unwrap();
                    cx.update(|w, cx| {
                        let a = point(px(r.x + r.w * 0.19), px(r.y + r.h * 0.23));
                        let b = point(px(r.x + r.w * 0.31), px(r.y + r.h * 0.32));
                        let button = MouseButton::Left;
                        w.dispatch_event(
                            PlatformInput::MouseDown(MouseDownEvent {
                                button,
                                position: a,
                                modifiers: Modifiers::default(),
                                click_count: 1,
                                first_mouse: false,
                            }),
                            cx,
                        );
                        w.dispatch_event(
                            PlatformInput::MouseMove(MouseMoveEvent {
                                position: b,
                                pressed_button: Some(button),
                                modifiers: Modifiers::default(),
                            }),
                            cx,
                        );
                        w.dispatch_event(
                            PlatformInput::MouseUp(MouseUpEvent {
                                button,
                                position: b,
                                modifiers: Modifiers::default(),
                                click_count: 1,
                            }),
                            cx,
                        );
                        w.dispatch_keystroke(Keystroke::parse("t").unwrap(), cx);
                    })
                    .unwrap();
                    this.update_in(cx, |s, _, _| {
                        assert_eq!(s.tracks.len(), 8);
                        let [a, b] = s.marks.unwrap();
                        assert!(b.t > a.t && s.band.is_some());
                    })
                    .unwrap();
                }
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let _ = this.update_in(cx, |_, w, cx| {
                    w.render_to_image().unwrap().save(path).unwrap();
                    cx.quit();
                });
            })
            .detach();
        }
        app
    }
    #[cfg(feature = "snapshot")]
    fn frame_test(&mut self, w: &mut Window, cx: &mut Context<Self>, mut times: Vec<Instant>) {
        times.push(Instant::now());
        if times.len() > 240 {
            let mut intervals = times[60..]
                .windows(2)
                .map(|t| t[1] - t[0])
                .collect::<Vec<_>>();
            let fps = 180. / (times[240] - times[60]).as_secs_f64();
            intervals.sort();
            eprintln!(
                "8 channels, cached pan: {fps:.1} frames/s, median {:?}, p95 {:?}, {} tiles",
                intervals[90],
                intervals[170],
                self.state.images.len()
            );
            cx.quit();
            return;
        }
        self.view.start =
            self.view.len * (0.5 + 0.49 * (times.len() as f64 * std::f64::consts::TAU / 60.).sin());
        cx.on_next_frame(w, move |s, w, cx| s.frame_test(w, cx, times));
        w.refresh();
        cx.notify()
    }
    fn poll(&mut self, w: &mut Window) -> bool {
        let mut changed = false;
        if !self.message.is_empty() && self.notice.elapsed().as_secs() >= 7 {
            self.message.clear();
            changed = true
        }
        for _ in 0..16 {
            let Ok(event) = self.state.engine.rx.try_recv() else {
                break;
            };
            changed = true;
            let st = &mut self.state;
            match event {
                Event::Image(key, scale, img) => {
                    st.pending.remove(&(key, scale));
                    if let Some((_, old)) = st.images.push((key, scale), img) {
                        let _ = w.drop_image(old);
                    }
                }
                Event::Skipped(key, scale) => {
                    st.pending.remove(&(key, scale));
                }
                Event::Summary(data, complete) => {
                    st.summary = Arc::new(data);
                    st.version += 1;
                    st.engine
                        .recolor(self.scale, st.version, st.summary.clone());
                    st.complete = complete;
                }
                Event::Colored(scale, version, images) => {
                    if st.version == version && self.scale == scale {
                        for img in std::mem::replace(&mut st.overview, images) {
                            let _ = w.drop_image(img);
                        }
                    }
                }
                Event::Detail(d) => st.detail = Some(d),
                Event::Progress(p) => st.progress = p,
                Event::Error(e) => {
                    st.failed = true;
                    self.tell(e)
                }
            }
        }
        changed
    }
    fn tell(&mut self, msg: impl Into<String>) {
        self.message = msg.into();
        self.notice = Instant::now()
    }
    fn choose(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if is_sigmf(&path) {
            self.load(Some(path), None, cx)
        } else {
            self.dialog = Some(Dialog::Raw);
            self.raw_path = Some(path)
        }
        cx.notify();
    }
    fn load(&mut self, path: Option<PathBuf>, raw: Option<Raw>, cx: &mut Context<Self>) {
        self.opening = true;
        self.load_id += 1;
        let id = self.load_id;
        let job = cx.background_executor().spawn(async move {
            if let Some(p) = path {
                Session::open(&p, raw)
            } else {
                Ok(Session::demo())
            }
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |app, w, cx| {
                if id != app.load_id {
                    return;
                }
                app.opening = false;
                match result {
                    Err(e) => app.tell(format!("{e:#}")),
                    Ok(data) => {
                        app.state.release(w);
                        app.view = View::fit(data.len);
                        app.cursor = Mark {
                            t: (data.len / 2) as f64,
                            f: 0.,
                        };
                        app.active = 0;
                        app.visible = (0..data.channels.len().min(8)).collect();
                        app.shifts = vec![0; data.channels.len()];
                        app.solo = false;
                        app.history.clear();
                        app.marks = None;
                        app.band = None;
                        app.state = AppData::new(data);
                        app.message.clear();
                        app.dialog = None;
                        app.drag = None;
                        app.focus.focus(w, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn import(&mut self, cx: &mut Context<Self>) {
        let fields = self
            .inputs
            .iter()
            .map(|i| i.read(cx).value().trim().to_string())
            .collect::<Vec<_>>();
        if let (Ok(rate), Ok(center), Ok(lanes)) =
            (fields[1].parse(), fields[2].parse(), fields[3].parse())
        {
            self.load(
                self.raw_path.clone(),
                Some(Raw {
                    datatype: fields[0].clone(),
                    rate,
                    center,
                    lanes,
                }),
                cx,
            );
        } else {
            self.tell("Check rate, center frequency and channel count")
        }
        cx.notify()
    }
    fn save_view(&mut self) {
        if self.history.len() >= 100 {
            self.history.remove(0);
        }
        self.history.push(self.view);
    }
    fn zoom(&mut self, factor: f64, x: f64, y: Option<f64>) {
        if let Some(anchor) = y {
            self.view.low += self.view.band * (1. - factor) * anchor;
            self.view.band *= factor
        } else {
            self.view.start += self.view.len * (1. - factor) * x;
            self.view.len *= factor
        }
        self.view.clamp(self.state.data.len);
    }
    fn probe(&self) -> Probe {
        Probe {
            channel: self.active,
            time: self.cursor.t.round() as i64 + self.shifts[self.active],
            cfg: self.cfg,
            band: self.band,
            span: (self.view.len as usize).clamp(16, 16384),
        }
    }
    fn selection_freq(&self, a: Mark, b: Mark) -> f64 {
        let src = self.state.data.source(self.active);
        let freq = |m: Mark| {
            let t = (m.t as i64 + self.shifts[self.active]).max(0) as u64;
            src.segment(t).1.freq.unwrap_or(0.) + self.state.data.rate * m.f
        };
        (freq(a) - freq(b)).abs()
    }
    fn readout(&self) -> String {
        let p = self.probe();
        let src = self.state.data.source(self.active);
        if p.time < 0 || p.time as u64 >= src.len {
            return format!("CH {:02}   Outside channel recording", self.active + 1);
        }
        let fs = self.state.data.rate;
        let freq = src.segment(p.time.max(0) as u64).1.freq.unwrap_or(0.) + self.cursor.f * fs;
        let level = self
            .state
            .detail
            .as_ref()
            .filter(|d| d.probe == p)
            .map(|d| format!("{:.3} dBFS", d.level(self.cursor.f)))
            .unwrap_or("pending".into());
        let mut msg = format!(
            "CH {:02}  sample {}  {:.9} s  {:.3} Hz  {}",
            self.active + 1,
            src.offset as i128 + p.time as i128,
            self.cursor.t / fs,
            freq,
            level
        );
        let (_, segment) = src.segment(p.time as u64);
        if let Some(utc) = &segment.utc {
            msg += &format!(
                "  capture {utc} + {} samples",
                p.time as u64 - segment.start
            );
        }
        if let Some([a, b]) = self.marks {
            let n = (a.t - b.t).abs();
            let first = a.t as i64 + self.shifts[self.active];
            let last = b.t as i64 + self.shifts[self.active];
            let delta = self.selection_freq(a, b);
            msg += &format!(
                "  A {}  B {}  recorded Δt {:.9} s  Δn {:.0}  Δf {:.3} Hz",
                src.offset as i128 + first as i128,
                src.offset as i128 + last as i128,
                n / fs,
                n,
                delta
            );
            if n > 0. {
                msg += &format!("  {:.6} Hz", fs / n)
            }
        }
        msg
    }
    fn act(&mut self, a: Action, w: &mut Window, cx: &mut Context<Self>) {
        use self::Action::*;
        match a {
            Open => {
                let req = cx.prompt_for_paths(PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some("Open recording".into()),
                });
                cx.spawn(async move |this, cx| {
                    if let Ok(Ok(Some(paths))) = req.await
                        && let Some(p) = paths.first()
                    {
                        let _ = this.update(cx, |s, cx| s.choose(p.clone(), cx));
                    }
                })
                .detach();
            }
            Demo => self.load(None, None, cx),
            Fit => {
                self.save_view();
                self.view = View::fit(self.state.data.len)
            }
            Undo => {
                if let Some(v) = self.history.pop() {
                    self.view = v
                }
            }
            Zoom(z) => {
                self.save_view();
                self.zoom(z, 0.5, None)
            }
            Focus => {
                if let Some([a, b]) = self.marks {
                    self.save_view();
                    if (a.t - b.t).abs() > 1. {
                        self.view.start = a.t.min(b.t);
                        self.view.len = (a.t - b.t).abs()
                    }
                    if (a.f - b.f).abs() > 0.001 {
                        self.view.low = a.f.min(b.f);
                        self.view.band = (a.f - b.f).abs()
                    }
                    self.view.clamp(self.state.data.len);
                } else {
                    self.tell("Drag across a track to select an interval first")
                }
            }
            Panel => self.panel = !self.panel,
            Drawer => self.drawer = !self.drawer,
            Copy if self
                .state
                .detail
                .as_ref()
                .is_none_or(|d| d.probe != self.probe()) =>
            {
                self.tell("Waiting for cursor data")
            }
            Copy => {
                cx.write_to_clipboard(ClipboardItem::new_string(self.readout()));
                self.tell("Measurements copied")
            }
            Help => self.dialog = Some(Dialog::Help),
            Close => {
                self.dialog = None;
                self.focus.focus(w, cx);
            }
            Info => {
                let src = self.state.data.source(self.active);
                let mut text = format!("{}    {}    {} samples\n", src.name, src.datatype, src.len);
                if let Some(m) = &src.meta
                    && let Ok(v) = m.to_vec_pretty()
                {
                    text += &String::from_utf8_lossy(&v)
                }
                if let Some(col) = &self.state.data.collection {
                    text += "\n";
                    text += col;
                }
                self.info = text
                    .lines()
                    .flat_map(|line| {
                        line.replace('\t', "  ")
                            .chars()
                            .collect::<Vec<_>>()
                            .chunks(80)
                            .map(|s| s.iter().collect())
                            .collect::<Vec<String>>()
                    })
                    .collect();
                self.dialog = Some(Dialog::Info);
                self.info_start = 0;
            }
            Clear => {
                cx.spawn(async move |this, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async { engine::trim(0) })
                        .await;
                    let _ = this.update(cx, |app, cx| {
                        app.tell(
                            result
                                .map(|_| "Overview cache cleared".to_owned())
                                .unwrap_or_else(|e| e.to_string()),
                        );
                        cx.notify()
                    });
                })
                .detach();
            }
            Fft(d) => {
                self.cfg.n = if d > 0 {
                    (self.cfg.n * 2).min(65536)
                } else {
                    (self.cfg.n / 2).max(64)
                };
                self.state.engine.cancel()
            }
            Window => {
                self.cfg.window = (self.cfg.window + 1) % 4;
                self.state.engine.cancel()
            }
            Overlap => {
                self.cfg.overlap = self.cfg.overlap % 4 * 2;
                self.state.engine.cancel()
            }
            Power(top, d) => {
                if top {
                    self.scale.1 = (self.scale.1 + d).clamp(self.scale.0 + 10, 10)
                } else {
                    self.scale.0 = (self.scale.0 + d).clamp(-160, self.scale.1 - 10)
                }
                self.state.engine.recolor(
                    self.scale,
                    self.state.version,
                    self.state.summary.clone(),
                );
            }
            Tune => {
                self.band = if self.band.is_some() {
                    None
                } else {
                    let (f, width) = self
                        .marks
                        .map(|[a, b]| ((a.f + b.f) * 0.5, (a.f - b.f).abs()))
                        .unwrap_or((self.cursor.f, self.view.band * 0.15));
                    let width = width.clamp(0.001, 1.);
                    Some(Band {
                        center: f.clamp(-0.5 + width / 2., 0.5 - width / 2.),
                        width,
                    })
                }
            }
            Mode(m) => {
                self.drawer = true;
                self.mode = m
            }
            Channel(ch) | Solo(ch) => {
                if matches!(a, Solo(_)) {
                    self.solo = !self.solo || self.active != ch
                }
                self.active = ch;
                if !self.visible.contains(&ch) {
                    self.visible.push(ch)
                }
            }
            Hide(ch) => {
                if self.visible.len() > 1 {
                    self.visible.retain(|x| *x != ch);
                    if self.active == ch {
                        self.active = self.visible[0]
                    }
                    self.solo = false;
                }
            }
            Move(d) => {
                if let Some(i) = self.visible.iter().position(|&x| x == self.active) {
                    let j = (i as i32 + d).clamp(0, self.visible.len() as i32 - 1);
                    self.visible.swap(i, j as usize);
                }
            }
            Next(d) => {
                let ch = (self.active as i32 + d).rem_euclid(self.shifts.len() as i32) as usize;
                self.act(Channel(ch), w, cx)
            }
            All => {
                self.visible = (0..self.shifts.len()).collect();
                self.solo = false;
            }
            Shift(d) => self.shifts[self.active] += d,
            Annotations => self.annotations = !self.annotations,
        }
        cx.notify()
    }
    fn pointer(&self, x: f32, y: f32, r: Rect) -> Mark {
        let t = self.view.start + self.view.len * ((x - r.x) / r.w).clamp(0., 1.) as f64;
        Mark {
            t: t.round().clamp(0., (self.state.data.len - 1) as f64),
            f: self.view.low + self.view.band * (1. - ((y - r.y) / r.h).clamp(0., 1.) as f64),
        }
    }
    fn down(&mut self, e: &MouseDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let (x, y) = (f32::from(e.position.x), f32::from(e.position.y));
        if self.dialog == Some(Dialog::Raw) {
            return;
        }
        self.focus.focus(w, cx);
        if let Some(&(_, action)) = self.buttons.iter().rev().find(|(r, _)| r.has(x, y)) {
            self.act(action, w, cx);
            return;
        }
        if self.dialog.is_some() {
            return;
        }
        if self.nav.has(x, y) {
            self.save_view();
            let t = ((x - self.nav.x) / self.nav.w) as f64 * self.state.data.len as f64;
            let mut offset = t - self.view.start;
            if !(0.0..=self.view.len).contains(&offset) {
                offset = self.view.len / 2.;
                self.view.start = t - offset;
                self.view.clamp(self.state.data.len)
            }
            self.drag = Some(Drag::Overview(offset));
        } else if let Some(&(r, ch)) = self.tracks.iter().find(|(r, _)| r.has(x, y)) {
            self.active = ch;
            let m = self.pointer(x, y, r);
            if e.click_count == 2 {
                if self.marks.is_some_and(|[a, b]| (a.t - b.t).abs() > 2.) {
                    self.act(Action::Focus, w, cx)
                } else {
                    self.save_view();
                    self.zoom(0.25, ((x - r.x) / r.w) as f64, None)
                }
            } else if e.button == MouseButton::Right || e.modifiers.platform {
                self.save_view();
                self.drag = Some(Drag::Pan(x, self.view.start))
            } else if let Some(b) = self.band
                && (m.f - b.center).abs() <= b.width / 2.
                && !e.modifiers.shift
            {
                self.drag = Some(Drag::Tune(ch, m.f - b.center));
            } else {
                let i = self.marks.and_then(|v| {
                    v.iter()
                        .position(|q| (q.t - m.t).abs() / self.view.len * (r.w as f64) < 6.)
                });
                if i.is_none() {
                    self.marks = None;
                }
                self.cursor = m;
                self.drag = Some(Drag::Select(ch, i.unwrap_or(1), m));
            }
        }
        cx.notify()
    }
    fn motion(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let (x, y) = (f32::from(e.position.x), f32::from(e.position.y));
        self.mouse = (x, y);
        if e.pressed_button.is_none() {
            self.drag = None
        }
        if self.dialog.is_some() {
            return;
        }
        match self.drag {
            Some(Drag::Pan(x0, start)) => {
                self.view.start = start + (x0 - x) as f64 / self.nav.w as f64 * self.view.len
            }
            Some(Drag::Overview(o)) => {
                self.view.start =
                    ((x - self.nav.x) / self.nav.w) as f64 * self.state.data.len as f64 - o
            }
            Some(Drag::Select(ch, i, origin)) => {
                if let Some((r, _)) = self.tracks.iter().find(|(_, c)| *c == ch) {
                    let m = self.pointer(x, y, *r);
                    self.cursor = m;
                    self.marks.get_or_insert([origin, origin])[i] = m;
                }
            }
            Some(Drag::Tune(ch, dy)) => {
                if let Some((r, _)) = self.tracks.iter().find(|(_, c)| *c == ch) {
                    let m = self.pointer(x, y, *r);
                    if let Some(b) = &mut self.band {
                        b.center = (m.f - dy).clamp(-0.5 + b.width / 2., 0.5 - b.width / 2.)
                    }
                }
            }
            None => {
                if let Some(&(r, _)) = self.tracks.iter().find(|(r, _)| r.has(x, y)) {
                    self.cursor = self.pointer(x, y, r)
                }
            }
        }
        self.view.clamp(self.state.data.len);
        cx.notify()
    }
    fn gesture(&mut self, p: Point<Pixels>, z: f64, pan: f64, freq: bool, cx: &mut Context<Self>) {
        if self.dialog.is_some() {
            return;
        }
        if self.last_gesture.elapsed() > Duration::from_millis(250) {
            self.save_view()
        }
        self.last_gesture = Instant::now();
        let x = f32::from(p.x);
        let y = f32::from(p.y);
        let f = self
            .tracks
            .iter()
            .find(|(r, _)| y >= r.y && y <= r.y + r.h && (freq || x < r.x))
            .map(|(r, _)| 1. - ((y - r.y) / r.h) as f64);
        self.view.start -= pan / self.nav.w as f64 * self.view.len;
        self.zoom(z, ((x - self.nav.x) / self.nav.w).clamp(0., 1.) as f64, f);
        cx.notify()
    }
    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let k = e.keystroke.key.as_str();
        if e.keystroke.modifiers.platform && k == "q" {
            cx.quit();
            return;
        }
        if self.dialog.is_some() {
            if k == "escape" {
                self.act(Action::Close, w, cx)
            } else if k == "enter" && self.dialog == Some(Dialog::Raw) {
                self.import(cx)
            }
            return;
        }
        use self::Action::*;
        let a = match k {
            "o" => Open,
            "c" => Copy,
            "f" | "0" => Fit,
            "z" | "enter" => Focus,
            "backspace" | "left" => Undo,
            "s" => Solo(self.active),
            "t" => Tune,
            "i" => Info,
            "p" => Panel,
            "d" => Drawer,
            "h" | "/" => Help,
            "up" => Next(-1),
            "down" => Next(1),
            "-" => Zoom(2.),
            "=" | "+" => Zoom(0.5),
            "escape" => {
                self.marks = None;
                self.band = None;
                cx.notify();
                return;
            }
            _ => {
                if let Ok(i) = k.parse::<usize>()
                    && (1..=self.shifts.len()).contains(&i)
                {
                    Channel(i - 1)
                } else {
                    return;
                }
            }
        };
        self.act(a, w, cx)
    }
}

impl Render for Scope {
    fn render(&mut self, _w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let mut root = div()
            .relative()
            .size_full()
            .bg(rgb(0x0c0f12))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::down))
            .on_mouse_move(cx.listener(Self::motion))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| {
                    s.drag = None;
                    cx.notify()
                }),
            )
            .on_mouse_up(
                MouseButton::Right,
                cx.listener(|s, _, _, cx| {
                    s.drag = None;
                    cx.notify()
                }),
            )
            .on_pinch(cx.listener(|s, e: &PinchEvent, _, cx| {
                s.gesture(e.position, (-e.delta as f64).exp(), 0., e.modifiers.alt, cx)
            }))
            .on_scroll(cx.listener(|s, e: &ScrollEvent, _, cx| {
                let (dx, dy, precise) = match e.delta {
                    ScrollDelta::Pixels(p) => (f32::from(p.x), f32::from(p.y), true),
                    ScrollDelta::Lines(p) => (p.x * 30., p.y * 30., false),
                };
                if s.dialog == Some(Dialog::Info) {
                    s.info_start = (s.info_start as isize - (dy / 8.).round() as isize)
                        .clamp(0, s.info.len().saturating_sub(10) as isize)
                        as usize;
                    cx.notify();
                    return;
                }
                let zoom = !precise
                    || e.modifiers.alt
                    || e.modifiers.platform
                    || f32::from(e.position.x) < s.nav.x;
                let pan = if zoom {
                    0.
                } else if dx.abs() > dy.abs() {
                    dx
                } else {
                    dy
                };
                s.gesture(
                    e.position,
                    if zoom { (-dy as f64 * 0.008).exp() } else { 1. },
                    pan as f64,
                    e.modifiers.alt,
                    cx,
                )
            }))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, w, cx| view.update(cx, |s, cx| s.paint(bounds, w, cx)),
                )
                .size_full(),
            );
        if self.dialog == Some(Dialog::Raw) {
            let mut form = div()
                .flex()
                .flex_col()
                .gap_2()
                .p_6()
                .rounded_lg()
                .bg(rgb(0x171c21))
                .text_color(rgb(0xdde6ee))
                .w(px(420.))
                .child("Import raw I/Q")
                .child(
                    self.raw_path
                        .as_ref()
                        .unwrap()
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                );
            for (name, i) in [
                "Datatype  ·  ci16_le, cf32_le, cu8 …",
                "Sample rate (Hz)",
                "Center frequency (Hz)",
                "Interleaved channels",
            ]
            .iter()
            .zip(&self.inputs)
            {
                form = form
                    .child(div().text_sm().child(*name))
                    .child(Input::new(i));
            }
            form = form.child(self.message.clone()).child(
                div()
                    .flex()
                    .gap_3()
                    .child(
                        div()
                            .id("import")
                            .cursor_pointer()
                            .bg(rgb(0xffb547))
                            .text_color(rgb(0x141618))
                            .rounded_md()
                            .px_4()
                            .py_2()
                            .child("Import")
                            .on_click(cx.listener(|s, _, _, cx| s.import(cx))),
                    )
                    .child(
                        div()
                            .id("cancel")
                            .cursor_pointer()
                            .px_4()
                            .py_2()
                            .child("Cancel")
                            .on_click(cx.listener(|s, _, w, cx| s.act(Action::Close, w, cx))),
                    ),
            );
            root = root.child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(rgba(0x050608bb))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(form),
            );
        }
        root
    }
}
