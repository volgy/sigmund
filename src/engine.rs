//! Bounded work queues. Views can replace work without waiting for a scan.
use crate::{
    dsp::*,
    recording::{Session, Source},
};
use anyhow::Result;
use crossbeam_channel::{Receiver, Sender, bounded};
use gpui_kit::RenderImage;
use image::{Frame, RgbaImage};
use lru::LruCache;
use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering::*},
    },
    thread,
};

pub const W: usize = 128;
const HEIGHT: usize = 256;
const COLS: usize = 4096;
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Tile {
    pub ch: usize,
    pub start: u64,
    pub step: u64,
    pub cfg: Settings,
    pub first_bin: usize,
    pub bins: usize,
    pub rows: usize,
}
impl Tile {
    pub fn span(self) -> u64 {
        self.step * W as u64
    }
    pub fn sparse(self) -> bool {
        self.step > 8 * (self.cfg.n / self.cfg.overlap) as u64
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Scale(pub i32, pub i32);
pub fn color(t: f32) -> [u8; 4] {
    let palette = [
        [5, 10, 18],
        [10, 24, 44],
        [17, 51, 88],
        [22, 91, 143],
        [36, 154, 193],
        [105, 211, 232],
        [219, 245, 250],
        [255, 255, 255],
    ];
    let v = t.clamp(0., 1.) * 6.999;
    let i = v as usize;
    let mut pixel = [255; 4];
    for (j, p) in pixel[..3].iter_mut().rev().enumerate() {
        *p = (palette[i][j] as f32 * (1. - v.fract()) + palette[i + 1][j] as f32 * v.fract()) as u8;
    }
    pixel
}
impl Scale {
    pub fn image(self, data: &[u8], h: usize) -> Arc<RenderImage> {
        let w = data.len() / h;
        let lut: [_; 256] = std::array::from_fn(|i| {
            color((db(i as u8) - self.0 as f32) / (self.1 - self.0) as f32)
        });
        let mut buf = vec![0; data.len() * 4];
        for (i, p) in buf.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            p.copy_from_slice(&lut[data[(i % w) * h + h - 1 - i / w] as usize]);
        }
        Arc::new(RenderImage::new(vec![Frame::new(
            RgbaImage::from_raw(w as u32, h as u32, buf).unwrap(),
        )]))
    }
}

fn tile(
    s: &Source,
    lane: usize,
    key: Tile,
    fft: &mut Analyzer,
    cancel: &impl Fn() -> bool,
) -> Result<Vec<u8>> {
    let h = key.rows;
    let n = key.cfg.n;
    let hop = (n / key.cfg.overlap) as u64;
    let mut out = vec![0; W * h];
    let mut power = vec![0.; h];
    let mut buf = vec![];
    let mut base = 0;
    let mut current = None;
    for col in 0..W {
        let start = key.start + col as u64 * key.step;
        if start >= s.len || cancel() {
            break;
        }
        power.fill(0.);
        let jump = if key.sparse() { key.step } else { hop };
        let mut t = start;
        while t < (start + key.step).min(s.len) {
            let (seg, _) = s.segment(t);
            if current != Some(seg) || t - base + n as u64 > buf.len() as u64 {
                let ahead = if key.sparse() {
                    0
                } else {
                    (key.start + key.span() - t).min(65536)
                };
                buf = s
                    .read(t as i64 - n as i64 / 2, n + ahead as usize, &[lane], seg)?
                    .pop()
                    .unwrap();
                base = t;
                current = Some(seg);
            }
            fft.accumulate(
                &buf[(t - base) as usize..],
                key.first_bin..key.first_bin + key.bins,
                &mut power,
            );
            t += jump;
        }
        for (p, &v) in out[col * h..].iter_mut().zip(&power) {
            *p = quantize(v)
        }
    }
    Ok(out)
}

pub enum Event {
    Image(Tile, Scale, Arc<RenderImage>),
    Skipped(Tile, Scale),
    Summary(Vec<Vec<u8>>, bool),
    Colored(Scale, usize, Vec<Arc<RenderImage>>),
    Detail(Detail),
    Error(String),
    Progress(u8),
}
type ColorJob = (Scale, usize, Arc<Vec<Vec<u8>>>);
pub struct Engine {
    pub rx: Receiver<Event>,
    colors: Sender<ColorJob>,
    jobs: Sender<(Tile, Scale, usize)>,
    epoch: Arc<AtomicUsize>,
    probe: Sender<Probe>,
    stop: Arc<AtomicBool>,
}
impl Drop for Engine {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        self.cancel()
    }
}
impl Engine {
    pub fn cancel(&self) {
        self.epoch.fetch_add(1, Relaxed);
    }
    pub fn request(&self, key: Tile, scale: Scale) -> bool {
        self.jobs
            .try_send((key, scale, self.epoch.load(Relaxed)))
            .is_ok()
    }
    pub fn recolor(&self, scale: Scale, version: usize, data: Arc<Vec<Vec<u8>>>) {
        let _ = self.colors.send((scale, version, data));
    }
    pub fn inspect(&self, p: Probe) {
        let _ = self.probe.send(p);
    }
    pub fn new(data: Arc<Session>) -> Self {
        let (tx, rx) = bounded(64);
        let (colors, updates) = crossbeam_channel::unbounded::<ColorJob>();
        {
            let tx = tx.clone();
            thread::spawn(move || {
                while let Ok(mut job) = updates.recv() {
                    for next in updates.try_iter() {
                        job = next
                    }
                    let (scale, version, data) = job;
                    let images = data.iter().map(|v| scale.image(v, HEIGHT)).collect();
                    if tx.send(Event::Colored(scale, version, images)).is_err() {
                        break;
                    }
                }
            });
        }
        let (jobs, work) = bounded::<(Tile, Scale, usize)>(96);
        let (probe, queries) = crossbeam_channel::unbounded::<Probe>();
        let stop = Arc::new(AtomicBool::new(false));
        let epoch = Arc::new(AtomicUsize::new(0));
        let cache = Arc::new(std::sync::Mutex::new(LruCache::new(
            3072.try_into().unwrap(),
        )));
        for _ in 0..4 {
            let (data, cache, tx, work, epoch) = (
                data.clone(),
                cache.clone(),
                tx.clone(),
                work.clone(),
                epoch.clone(),
            );
            thread::spawn(move || {
                let mut fft = Analyzer::new(Settings::default());
                while let Ok((key, scale, id)) = work.recv() {
                    let cancel = || epoch.load(Relaxed) != id;
                    if cancel() {
                        let _ = tx.send(Event::Skipped(key, scale));
                        continue;
                    }
                    let hit = cache.lock().unwrap().get(&key).cloned();
                    let pixels = match hit {
                        Some(v) => v,
                        None => {
                            if fft.cfg != key.cfg {
                                fft = Analyzer::new(key.cfg)
                            }
                            match tile(
                                data.source(key.ch),
                                data.channels[key.ch].1,
                                key,
                                &mut fft,
                                &cancel,
                            ) {
                                Ok(p) if !cancel() => {
                                    let v = Arc::new(p);
                                    cache.lock().unwrap().put(key, v.clone());
                                    v
                                }
                                Ok(_) => {
                                    let _ = tx.send(Event::Skipped(key, scale));
                                    continue;
                                }
                                Err(e) => {
                                    let _ = tx.send(Event::Skipped(key, scale));
                                    let _ = tx.send(Event::Error(e.to_string()));
                                    continue;
                                }
                            }
                        }
                    };
                    if tx
                        .send(Event::Image(key, scale, scale.image(&pixels, key.rows)))
                        .is_err()
                    {
                        break;
                    }
                }
            });
        }
        {
            let (data, tx, stop) = (data.clone(), tx.clone(), stop.clone());
            thread::spawn(move || {
                while let Ok(mut p) = queries.recv() {
                    if stop.load(Relaxed) {
                        break;
                    }
                    for q in queries.try_iter() {
                        p = q
                    }
                    let event =
                        match Detail::read(p, data.source(p.channel), data.channels[p.channel].1) {
                            Ok(d) => Event::Detail(d),
                            Err(e) => Event::Error(e.to_string()),
                        };
                    if tx.send(event).is_err() {
                        break;
                    }
                }
            });
        }
        let quit = stop.clone();
        thread::spawn(move || {
            if let Err(e) = overview(&data, &tx, &quit) {
                let _ = tx.send(Event::Error(format!("Overview: {e}")));
            }
        });
        Self {
            rx,
            colors,
            jobs,
            epoch,
            probe,
            stop,
        }
    }
}

fn cache_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|s| PathBuf::from(s).join("Library/Caches/sigmund/overviews"))
}
pub fn trim(limit: u64) -> Result<()> {
    let Some(dir) = cache_dir() else {
        return Ok(());
    };
    trim_in(&dir, limit)
}
fn trim_in(dir: &std::path::Path, limit: u64) -> Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    let mut list = vec![];
    for e in fs::read_dir(dir)? {
        let e = e?;
        if e.path().extension().is_some_and(|x| x == "peaks") {
            let meta = e.metadata()?;
            list.push((meta.modified()?, e.path(), meta.len()));
        }
    }
    list.sort_unstable();
    let mut total = 0;
    for (_, p, n) in list.into_iter().rev() {
        total += n;
        if total > limit {
            fs::remove_file(p)?
        }
    }
    Ok(())
}
fn overview(data: &Session, tx: &Sender<Event>, stop: &AtomicBool) -> Result<()> {
    let path = cache_dir()
        .filter(|_| !data.key.is_empty())
        .map(|d| d.join(format!("{}.peaks", data.key)));
    scan(data, tx, stop, path)
}
fn scan(
    data: &Session,
    tx: &Sender<Event>,
    stop: &AtomicBool,
    path: Option<PathBuf>,
) -> Result<()> {
    let size = COLS * HEIGHT;
    if let Some(p) = &path
        && fs::metadata(p).is_ok_and(|m| m.len() == (size * data.channels.len()) as u64)
        && let Ok(bytes) = fs::read(p)
        && bytes.len() == size * data.channels.len()
    {
        tx.send(Event::Summary(
            bytes.chunks_exact(size).map(<[u8]>::to_vec).collect(),
            true,
        ))?;
        return Ok(());
    }
    let mut fft = Analyzer::new(Settings {
        n: 512,
        ..Settings::default()
    });
    let mut summary = vec![vec![0; size]; data.channels.len()];
    let mut powers = [0f32; HEIGHT];
    let mut done = 0u64;
    let total = data.sources.iter().map(|s| s.len as f64).sum::<f64>();
    let mut percent = 0;
    let mut partial: Vec<Vec<u8>> = Vec::new();
    let mut last = std::time::Instant::now();
    let mut prior_source = 0;
    let mut prior_col = 0;
    for preview in [true, false] {
        let mut ch = 0;
        for src in &data.sources {
            let lanes = (0..src.lanes).collect::<Vec<_>>();
            for (seg, cap) in src.captures.iter().enumerate() {
                let mut start = cap.start;
                while start < src.end(seg) {
                    if stop.load(Relaxed) {
                        return Ok(());
                    }
                    let step = if preview {
                        data.len.div_ceil(512).max(256)
                    } else {
                        256
                    };
                    let span = if preview { step } else { 65536 };
                    let end = (start + span).min(src.end(seg));
                    let count = if preview {
                        512
                    } else {
                        (end - start) as usize + 512
                    };
                    let x = src.read(start as i64 - 256, count, &lanes, seg)?;
                    for (lane, v) in x.iter().enumerate() {
                        let mut t = start;
                        while t < end {
                            let col = (t as u128 * COLS as u128 / data.len as u128) as usize;
                            let next = (((t + step).min(end) as u128 * COLS as u128)
                                .div_ceil(data.len as u128)
                                as usize)
                                .max(col + 1);
                            powers.fill(0.);
                            fft.accumulate(&v[(t - start) as usize..], 0..512, &mut powers);
                            for dst in summary[ch + lane][col * HEIGHT..next * HEIGHT]
                                .as_chunks_mut::<HEIGHT>()
                                .0
                            {
                                for (p, &v) in dst.iter_mut().zip(&powers) {
                                    *p = (*p).max(quantize(v))
                                }
                            }
                            t += step;
                        }
                    }
                    if !preview {
                        done += end - start;
                        let pct = (done as f64 / total * 100.) as u8;
                        // Publish newly scanned columns over the sparse preview.
                        // Rate limit snapshots even on very fast storage.
                        if !partial.is_empty() && last.elapsed().as_secs() >= 2 {
                            partial[prior_source..ch].clone_from_slice(&summary[prior_source..ch]);
                            let upto =
                                (end as u128 * COLS as u128 / data.len as u128) as usize * HEIGHT;
                            for i in ch..ch + src.lanes {
                                let from = if prior_source == ch { prior_col } else { 0 };
                                partial[i][from..upto].copy_from_slice(&summary[i][from..upto]);
                            }
                            prior_source = ch;
                            prior_col = upto;
                            let _ = tx.try_send(Event::Summary(partial.clone(), false));
                            last = std::time::Instant::now();
                        }
                        if pct != percent {
                            percent = pct;
                            let _ = tx.try_send(Event::Progress(pct));
                        }
                    }
                    start = end;
                }
            }
            ch += src.lanes;
        }
        if preview {
            partial = summary.clone();
            tx.send(Event::Summary(summary.clone(), false))?;
            for v in &mut summary {
                v.fill(0)
            }
        }
    }
    if stop.load(Relaxed) {
        return Ok(());
    }
    if let Some(p) = path
        && fs::create_dir_all(p.parent().unwrap()).is_ok()
    {
        let tmp = p.with_extension(format!("{}.tmp", std::process::id()));
        if fs::write(&tmp, summary.concat()).is_ok() {
            let _ = fs::rename(tmp, &p);
            let _ = trim_in(p.parent().unwrap(), 4 << 30);
        }
    }
    tx.send(Event::Summary(summary, true))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording::Raw;
    #[test]
    fn cached_overview_is_reused_and_invalidated() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("signal.iq");
        fs::write(&file, [0, 64, 0, 0].repeat(8192)).unwrap();
        let session = |rate| {
            Session::open(
                &file,
                Some(Raw {
                    datatype: "ci16_le".into(),
                    rate,
                    center: 0.,
                    lanes: 1,
                }),
            )
            .unwrap()
        };
        let data = session(1e6);
        let path = dir.path().join(format!("{}.peaks", data.key));
        let load = |cancel| {
            let (tx, rx) = crossbeam_channel::unbounded();
            scan(&data, &tx, &AtomicBool::new(cancel), Some(path.clone())).unwrap();
            rx.try_iter()
                .filter_map(|e| {
                    if let Event::Summary(_, done) = e {
                        Some(done)
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
        };
        assert!(load(true).is_empty());
        assert!(!path.exists());
        assert_eq!(load(false), [false, true]);
        assert_eq!(load(false), [true]);
        assert_ne!(data.key, session(2e6).key);
        fs::write(&path, b"bad cache").unwrap();
        assert_eq!(load(false), [false, true]);
        fs::write(&file, [0, 64, 0, 0].repeat(4096)).unwrap();
        assert_ne!(data.key, session(1e6).key);
        trim_in(dir.path(), 0).unwrap();
        assert!(!path.exists() && file.exists());
    }
}
