//! The same requests run in-process, on a browser worker, or on a Sigmund server.
use crate::{
    dsp::*,
    recording::{Segment, Session},
};
use anyhow::{Result, ensure};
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
    pub len: u64,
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

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Request {
    Libraries,
    List(Location, Option<String>),
    OpenLibrary(Location),
    Open(String),
    Analyze { key: String, job: Job },
    BuildInfo,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Job {
    Image(Tile),
    Trace(Probe),
    Psd(PsdRequest),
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

impl Session {
    pub fn describe(&self) -> Recording {
        let channels = self
            .channels
            .iter()
            .map(|&(index, lane)| {
                let s = &self.sources[index];
                Channel {
                    name: if s.lanes > 1 {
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
            Job::Psd(request) => Ok(Reply::Psd(self.psd(request)?)),
            Job::Image(tile) => Ok(Reply::Image(tile, self.image(tile)?)),
            Job::Trace(p) => {
                validate(p.cfg)?;
                ensure!(
                    p.channel < self.channels.len()
                        && p.time >= 0
                        && (p.time as u64) < self.source(p.channel).len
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
            channel < self.channels.len() && start < end && end <= self.source(channel).len,
            "Invalid PSD interval"
        );
        let s = self.source(channel);
        let lane = self.channels[channel].1;
        let (seg, _) = s.segment(start);
        let limit = s.end(seg).min(end);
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
            limit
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
            .min(s.len);
        // Bound speculative reads even for wide, interleaved frames.
        let batch = (32 * 1024 * 1024 / (s.frame_size() * cfg.n)).clamp(1, WIDTH);
        for col in 0..WIDTH {
            if tile.sparse() && s.remote() && col % batch == 0 {
                s.prepare(
                    (col..(col + batch).min(WIDTH))
                        .map(|i| start.saturating_add(step.saturating_mul(i as u64)))
                        .take_while(|&t| t < end),
                    cfg.n,
                )?;
            }
            let t0 = start.saturating_add(step.saturating_mul(col as u64));
            if t0 >= end {
                break;
            }
            let mut power = [0.; HEIGHT];
            let mut t = t0;
            while t < t0.saturating_add(step).min(end) {
                let (seg, _) = s.segment(t);
                if current != Some(seg) || t - base + cfg.n as u64 > data.len() as u64 {
                    let ahead = if tile.sparse() {
                        0
                    } else {
                        (end - t).min(65536)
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
