//! The same requests run in-process, on a browser worker, or on a Sigmund server.
use crate::{
    delay::{Calibration, Delay, DelayRequest, Method},
    dsp::*,
    recording::{Segment, Session, Source},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

pub const WIDTH: usize = 128;
pub const HEIGHT: usize = 256;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Channel {
    pub name: String,
    pub datatype: String,
    pub frame_size: usize,
    pub captures: Vec<Segment>,
    pub offset: u64,
    /// Stored frames, excluding start delay and gaps.
    pub len: u64,
}

impl Channel {
    /// A recording basename cannot contain the slash used for a lane suffix.
    pub fn recording_stem(&self) -> &str {
        self.name
            .split_once(" / ")
            .map_or(&self.name, |(stem, _)| stem)
    }

    pub fn valid_timeline(&self, duration: u64) -> bool {
        let mut previous = 0;
        let mut stored = 0;
        for cap in &self.captures {
            if cap.start < previous
                || cap.end <= cap.start
                || cap.end > duration
                || cap.stored != stored
            {
                return false;
            }
            stored = cap.frame(cap.end);
            previous = cap.end;
        }
        stored > 0 && stored == self.len && self.offset.checked_add(stored).is_some()
    }

    /// File position of the first sample at or after a timeline boundary.
    pub fn stored_before(&self, t: u64) -> u64 {
        let i = self.captures.partition_point(|c| c.end <= t);
        self.captures
            .get(i)
            .map_or(self.len, |c| c.frame(t.max(c.start)))
    }

    pub fn capture(&self, t: u64) -> Option<&Segment> {
        Segment::at(&self.captures, t).map(|(_, cap)| cap)
    }

    /// Trim empty margins, retaining any gaps between the first and last samples.
    pub fn coverage(&self, start: u64, end: u64) -> Option<(u64, u64)> {
        let (_, first) = Segment::first_in(&self.captures, start, end)?;
        let last = self.captures.partition_point(|c| c.start < end) - 1;
        Some((start.max(first.start), end.min(self.captures[last].end)))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Recording {
    pub s3: bool,
    pub name: String,
    pub key: String,
    pub rate: f64,
    pub len: u64,
    pub channels: Vec<Channel>,
    pub warning: String,
}

impl Recording {
    /// File-backed sessions always have a content key.
    pub fn is_demo(&self) -> bool {
        self.key.is_empty()
    }
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tile {
    pub channel: usize,
    pub start: u64,
    pub step: u64,
    pub cfg: Settings,
    pub first_bin: usize,
    pub bins: usize,
}

impl Tile {
    pub fn sparse(self) -> bool {
        self.step > 8 * (self.cfg.n / self.cfg.overlap) as u64
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Location {
    pub library: String,
    pub path: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    pub directory: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Page {
    pub entries: Vec<Entry>,
    pub next: Option<String>,
}

/// An ordered set of inputs from one library. Empty library means local files.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OpenSet {
    pub library: String,
    pub paths: Vec<String>,
    pub require_utc: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Request {
    Libraries,
    List(Location, Option<String>),
    OpenLibrary(Location),
    Open(String),
    Analyze { key: String, job: Job },
    BuildInfo,
    OpenSet(OpenSet),
    Demo(crate::recording::Demo),
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Job {
    Image(Tile),
    Trace(Probe),
    Psd(PsdRequest),
    Metadata(MetadataTarget),
    /// Bit mask of up to eight visible channels with uncached annotations.
    Annotations(u64),
    Delay(DelayRequest),
    DelayOverlap(DelayRequest),
    Calibration(DelayRequest),
    Direction(crate::df::Selection),
    /// Measure residuals after removing the reference and target receiver errors.
    CalibrationResidual(DelayRequest, [crate::df::Offset; 2]),
}

#[derive(Debug, Serialize, Deserialize)]
pub struct TrackAnnotations {
    /// Interleaved channels share one annotation list.
    pub channels: std::ops::Range<usize>,
    pub items: Vec<Annotation>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Annotation {
    /// Half-open stored frame range, excluding core:offset and timeline gaps.
    pub frames: std::ops::Range<u64>,
    pub frequencies: Option<(f64, f64)>,
    pub label: String,
    pub comment: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MetadataTarget {
    Collection,
    /// Any channel in the recording, including interleaved lanes.
    Channel(usize),
}

/// Half-open sample interval for the next batch of Welch windows.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PsdRequest {
    pub channel: usize,
    pub cfg: Settings,
    pub band: Option<Band>,
    pub start: u64,
    pub end: u64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PsdBatch {
    pub request: PsdRequest,
    pub next: u64,
    pub windows: usize,
    pub sum: Vec<f64>,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Reply {
    Libraries(Vec<String>),
    Page(Page),
    Missing(Vec<String>),
    Opened(Recording),
    Image(Tile, Vec<u8>),
    Trace {
        probe: Probe,
        spectrum: Vec<f32>,
        traces: [Vec<f32>; 5],
    },
    Psd(PsdBatch),
    BuildInfo(String),
    /// Number of logical channels contributed by each input, in order.
    OpenedSet(Recording, Vec<usize>),
    /// One original document plus channel counts in recording order.
    Metadata {
        document: String,
        lanes: Vec<usize>,
    },
    Annotations(Vec<TrackAnnotations>),
    Delay(Delay),
    Calibration(Delay, Box<Calibration>),
    Direction(crate::df::Measurement),
}

pub type Response = Result<Reply, String>;

fn validate(s: Settings) -> Result<()> {
    ensure!(
        (256..=8192).contains(&s.n)
            && s.n.is_power_of_two()
            && s.window < WINDOWS.len()
            && matches!(s.overlap, 1 | 2 | 4 | 8),
        "Invalid FFT settings"
    );
    Ok(())
}

fn validate_band(band: Option<Band>) -> Result<()> {
    if let Some(b) = band {
        ensure!(
            b.center.abs() <= 0.5 && b.width > 0. && b.width <= 1.,
            "Invalid band"
        );
    }
    Ok(())
}

impl Source {
    fn annotations(&self) -> Vec<Annotation> {
        let Some(meta) = &self.meta else {
            return vec![];
        };
        meta.annotations()
            .iter()
            .enumerate()
            .filter_map(|(i, a)| {
                let start = a.sample_start.saturating_sub(self.offset);
                let end = match a.sample_count {
                    Some(n) => a
                        .sample_start
                        .saturating_add(n.max(1))
                        .saturating_sub(self.offset)
                        .min(self.len),
                    None => {
                        // An implicit duration ends with the capture containing this sample.
                        let index = self.captures.partition_point(|c| c.stored <= start);
                        self.captures.get(index).map_or(self.len, |c| c.stored)
                    }
                };
                if start >= end {
                    return None;
                }
                let frequencies = match (a.freq_lower_edge, a.freq_upper_edge) {
                    (Some(lo), Some(hi)) if lo <= hi => Some((lo, hi)),
                    (None, None) => None,
                    _ => return None,
                };
                let label = a
                    .label
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map_or_else(|| format!("Annotation {}", i + 1), str::to_owned);
                let comment = a
                    .comment
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or_else(|| a.extra_fields().get("core:description")?.as_str())
                    .unwrap_or_default()
                    .to_owned();
                Some(Annotation {
                    frames: start..end,
                    frequencies,
                    label,
                    comment,
                })
            })
            .collect()
    }
}

impl Session {
    pub fn describe(&self) -> Recording {
        let channels = self
            .channels
            .iter()
            .map(|&(index, lane)| {
                let s = &self.sources[index];
                Channel {
                    name: if self.key.is_empty() {
                        format!("{} CH{lane}", s.name)
                    } else if s.lanes > 1 {
                        format!("{} / {}", s.name, lane + 1)
                    } else {
                        s.name.clone()
                    },
                    datatype: s.datatype.clone(),
                    frame_size: s.frame_size(),
                    captures: s.captures.clone(),
                    len: s.len,
                    offset: s.offset,
                }
            })
            .collect();
        Recording {
            s3: self.source(0).remote(),
            name: self.name.clone(),
            key: self.key.clone(),
            rate: self.rate,
            channels,
            len: self.len,
            warning: self.warning.clone(),
        }
    }

    pub fn analyze(&self, job: Job) -> Result<Reply> {
        match job {
            Job::Delay(q) => self.delay(q, Method::Global, None),
            Job::DelayOverlap(q) => self.delay(q, Method::Overlap, None),
            Job::Calibration(q) => self.delay(q, Method::Calibration, None),
            Job::CalibrationResidual(q, pair) => self.delay(q, Method::Calibration, Some(pair)),
            Job::Direction(q) => Ok(Reply::Direction(self.direction(q)?)),
            Job::Annotations(mask) => {
                ensure!(
                    (1..=8).contains(&mask.count_ones())
                        && (self.channels.len() == 64 || mask >> self.channels.len() == 0),
                    "Invalid annotation channels"
                );
                let mut first = 0;
                let mut tracks = vec![];
                for source in &self.sources {
                    let channels = first..first + source.lanes;
                    first = channels.end;
                    if channels.clone().any(|ch| mask & (1 << ch) != 0) {
                        tracks.push(TrackAnnotations {
                            channels,
                            items: source.annotations(),
                        });
                    }
                }
                Ok(Reply::Annotations(tracks))
            }
            Job::Metadata(target) => {
                let document = match target {
                    MetadataTarget::Collection => self.collection.clone(),
                    MetadataTarget::Channel(ch) => {
                        let &(source, _) = self.channels.get(ch).context("Unknown channel")?;
                        let meta = self.sources[source]
                            .meta
                            .as_ref()
                            .context("Missing recording metadata")?;
                        // Preserve file metadata verbatim. Generated demos have no original file.
                        Some(match meta.original_bytes() {
                            Some(bytes) => std::str::from_utf8(bytes)?.to_owned(),
                            None => String::from_utf8(meta.to_vec()?)?,
                        })
                    }
                };
                Ok(Reply::Metadata {
                    document: document.context("No SigMF metadata for this selection")?,
                    lanes: self.sources.iter().map(|s| s.lanes).collect(),
                })
            }
            Job::Psd(request) => Ok(Reply::Psd(self.psd(request)?)),
            Job::Image(tile) => Ok(Reply::Image(tile, self.image(tile)?)),
            Job::Trace(p) => {
                validate(p.cfg)?;
                ensure!(
                    p.channel < self.channels.len()
                        && p.time >= 0
                        && Segment::at(&self.source(p.channel).captures, p.time as u64).is_some()
                        && p.span <= 16384,
                    "Invalid probe"
                );
                validate_band(p.band)?;
                let detail = Detail::read(p, self.source(p.channel), self.channels[p.channel].1)?;
                let traces = std::array::from_fn(|mode| detail.trace(mode, 1200));
                Ok(Reply::Trace {
                    probe: p,
                    traces,
                    spectrum: detail.spectrum,
                })
            }
        }
    }

    fn psd(&self, request: PsdRequest) -> Result<PsdBatch> {
        let PsdRequest {
            channel,
            start,
            end,
            cfg,
            band,
        } = request;
        validate(cfg)?;
        validate_band(band)?;
        ensure!(
            channel < self.channels.len() && start < end && end <= self.len,
            "Invalid PSD interval"
        );
        let s = self.source(channel);
        let lane = self.channels[channel].1;
        let (seg, cap) =
            Segment::first_in(&s.captures, start, end).context("No samples in PSD interval")?;
        let start = start.max(cap.start);
        let limit = cap.end.min(end);
        let taps = band.map(Band::kernel);
        let halo = taps.as_ref().map_or(0, |t| t.len() / 2);
        // Bound each job even for a very long selection or a narrow isolated band.
        let budget = (12_000_000 / (2 * halo + 1)).clamp(cfg.n, 262_144);
        let count = (limit - start).min(budget as u64) as usize;
        let first = start as i64 - halo as i64;
        let mut data = s
            .read(first, count + 2 * halo, &[lane], seg)?
            .pop()
            .unwrap();
        if let (Some(b), Some(taps)) = (band, taps) {
            data = b.apply(&mut data, first, &taps);
        }
        let (sum, windows) = Analyzer::new(cfg).welch_sum(&data, self.rate);
        // Resume at the next hop, including any overlap with the previous batch.
        // Never join samples across a capture boundary.
        let candidate = start + (windows * (cfg.n / cfg.overlap)) as u64;
        let next = if candidate + cfg.n as u64 <= limit {
            candidate
        } else {
            s.captures.get(seg + 1).map_or(end, |c| c.start.min(end))
        };
        Ok(PsdBatch {
            request,
            next,
            windows,
            sum,
        })
    }

    fn image(&self, tile: Tile) -> Result<Vec<u8>> {
        let Tile {
            channel,
            start,
            step,
            cfg,
            first_bin,
            bins,
        } = tile;
        validate(cfg)?;
        ensure!(
            channel < self.channels.len()
                && step > 0
                && step <= self.len
                && start < self.len
                && (HEIGHT..=cfg.n).contains(&bins)
                && bins.is_power_of_two()
                && first_bin <= cfg.n - bins,
            "Invalid tile"
        );
        let s = self.source(channel);
        let lane = self.channels[channel].1;
        let mut analyzer = Analyzer::new(cfg);
        let mut out = vec![0; WIDTH * HEIGHT];
        let mut data = vec![];
        let mut base = 0;
        let mut current = None;
        let hop = if tile.sparse() {
            step
        } else {
            (cfg.n / cfg.overlap) as u64
        };
        let end = start
            .saturating_add(step.saturating_mul(WIDTH as u64))
            .min(s.captures.last().unwrap().end);
        // Bound speculative reads even for wide, interleaved frames.
        let batch = (32 * 1024 * 1024 / (s.frame_size() * cfg.n)).clamp(1, WIDTH);
        for col in 0..WIDTH {
            if tile.sparse() && s.remote() && col % batch == 0 {
                s.prepare(
                    (col..(col + batch).min(WIDTH))
                        .map(|i| start.saturating_add(step.saturating_mul(i as u64)))
                        .take_while(|&t| t < end),
                    step,
                    cfg.n,
                )?;
            }
            let t0 = start.saturating_add(step.saturating_mul(col as u64));
            if t0 >= end {
                break;
            }
            let mut power = [0.; HEIGHT];
            let mut t = t0;
            let limit = t0.saturating_add(step).min(end);
            while let Some((seg, cap)) = Segment::first_in(&s.captures, t, limit) {
                t = t.max(cap.start);
                if current != Some(seg) || t - base + cfg.n as u64 > data.len() as u64 {
                    let ahead = if tile.sparse() {
                        0
                    } else {
                        (cap.end.min(end) - t).min(65536)
                    };
                    data = s
                        .read(
                            t as i64 - cfg.n as i64 / 2,
                            cfg.n + ahead as usize,
                            &[lane],
                            seg,
                        )?
                        .pop()
                        .unwrap();
                    base = t;
                    current = Some(seg);
                }
                analyzer.accumulate(
                    &data[(t - base) as usize..],
                    first_bin..first_bin + bins,
                    &mut power,
                );
                t = t.saturating_add(hop);
            }
            for (row, p) in power.into_iter().rev().enumerate() {
                out[row * WIDTH + col] = quantize(p);
            }
        }
        Ok(out)
    }
}
