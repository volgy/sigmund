use crate::recording::Source;
use anyhow::Result;
use rustfft::{Fft, FftPlanner, num_complex::Complex32 as C};
use std::{f64::consts::TAU, sync::Arc};

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Hash, PartialEq, Eq, Debug)]
pub struct Settings {
    pub n: usize,
    pub window: usize,
    pub overlap: usize,
}
pub const WINDOWS: [&str; 4] = ["Hann", "Blackman", "Hamming", "Rectangular"];
impl Default for Settings {
    fn default() -> Self {
        Self {
            n: 2048,
            window: 0,
            overlap: 2,
        }
    }
}

pub struct Analyzer {
    pub cfg: Settings,
    fft: Arc<dyn Fft<f32>>,
    buf: Vec<C>,
    scratch: Vec<C>,
    taper: Vec<f32>,
}
fn window_weights(window: usize, n: usize) -> Vec<f32> {
    let mut taper: Vec<_> = (0..n)
        .map(|i| {
            let a = (TAU * i as f64 / n as f64) as f32;
            if n == 1 {
                return 1.;
            }
            match window {
                0 => 0.5 - 0.5 * a.cos(),
                1 => 0.42 - 0.5 * a.cos() + 0.08 * (2. * a).cos(),
                2 => 0.54 - 0.46 * a.cos(),
                _ => 1.,
            }
        })
        .collect();
    let norm = 1. / taper.iter().sum::<f32>();
    for w in &mut taper {
        *w *= norm
    }
    taper
}

impl Analyzer {
    pub fn new(cfg: Settings) -> Self {
        let n = cfg.n;
        let fft = FftPlanner::new().plan_fft_forward(n);
        let taper = window_weights(cfg.window, n);
        Self {
            cfg,
            scratch: vec![C::default(); fft.get_inplace_scratch_len()],
            fft,
            buf: vec![C::default(); n],
            taper,
        }
    }
    fn transform(&mut self, x: &[C]) {
        for ((dst, &sample), &w) in self.buf.iter_mut().zip(x).zip(&self.taper) {
            *dst = sample * w
        }
        self.fft
            .process_with_scratch(&mut self.buf, &mut self.scratch);
        self.buf.rotate_left(self.cfg.n / 2);
    }
    pub fn spectrum(&mut self, x: &[C]) -> Vec<f32> {
        self.transform(x);
        self.buf
            .iter()
            .map(|z| 10. * z.norm_sqr().max(1e-20).log10())
            .collect()
    }
    /// Sum two-sided periodograms. The existing FFT normalizes tone amplitude,
    /// so the density divisor is the equivalent noise bandwidth in Hz.
    pub(crate) fn welch_sum(mut self, samples: &[C], rate: f64) -> (Vec<f64>, usize) {
        let n = self.cfg.n;
        let mut sum = vec![0.; n];
        let mut count = 0;
        let mut padded;
        let samples = if samples.len() < n {
            // Taper only the observed samples, then zero-pad to the selected bin grid.
            self.taper = window_weights(self.cfg.window, samples.len());
            self.taper.resize(n, 0.);
            padded = samples.to_vec();
            padded.resize(n, C::default());
            &padded
        } else {
            samples
        };
        let enbw = rate
            * self
                .taper
                .iter()
                .map(|&w| f64::from(w).powi(2))
                .sum::<f64>();
        for frame in samples.windows(n).step_by(n / self.cfg.overlap) {
            self.transform(frame);
            for (v, z) in sum.iter_mut().zip(&self.buf) {
                *v += f64::from(z.re).powi(2) + f64::from(z.im).powi(2);
            }
            count += 1;
        }
        for v in &mut sum {
            *v /= enbw;
        }
        (sum, count)
    }

    // Keep peaks in linear power until the final display quantization.
    pub fn accumulate(&mut self, x: &[C], band: std::ops::Range<usize>, out: &mut [f32]) {
        self.transform(x);
        let group = band.len() / out.len();
        for (dst, bins) in out.iter_mut().zip(self.buf[band].chunks_exact(group)) {
            for z in bins {
                *dst = dst.max(z.norm_sqr())
            }
        }
    }
}
pub fn quantize(power: f32) -> u8 {
    (240. + 15. * power.log10()).round() as u8
}
pub fn db(q: u8) -> f32 {
    (q as f32 - 240.) / 1.5
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, PartialEq, Debug)]
pub struct Band {
    pub center: f64,
    pub width: f64,
} // cycles per sample
impl Band {
    pub(crate) fn kernel(self) -> Vec<f32> {
        let radius = (4. / self.width).ceil().min(4096.) as i32;
        let mut taps: Vec<_> = (-radius..=radius)
            .map(|i| {
                let a = std::f64::consts::PI * i as f64;
                let sinc = if i == 0 {
                    self.width
                } else {
                    (a * self.width).sin() / a
                };
                (sinc * (0.5 + 0.5 * (a / radius as f64).cos())) as f32
            })
            .collect();
        let gain = taps.iter().sum::<f32>();
        for t in &mut taps {
            *t /= gain
        }
        taps
    }
    // A centered FIR with halos keeps the output on the original timebase.
    pub(crate) fn apply(self, x: &mut [C], first: i64, taps: &[f32]) -> Vec<C> {
        let phase = (self.center * first as f64).rem_euclid(1.);
        for (i, z) in x.iter_mut().enumerate() {
            *z *= C::from_polar(1., (-TAU * (phase + self.center * i as f64).fract()) as f32);
        }
        x.windows(taps.len())
            .map(|w| w.iter().zip(taps).fold(C::default(), |s, (z, t)| s + z * t))
            .collect()
    }
}
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, PartialEq, Debug)]
pub struct Probe {
    pub channel: usize,
    pub time: i64,
    pub cfg: Settings,
    pub band: Option<Band>,
    pub span: usize,
}
pub struct Detail {
    pub probe: Probe,
    pub spectrum: Vec<f32>,
    pub iq: Vec<C>,
    pub first: i64,
}
impl Detail {
    pub fn read(probe: Probe, s: &Source, lane: usize) -> Result<Self> {
        let t = probe.time;
        if t < 0 || t as u64 >= s.len {
            return Ok(Self {
                probe,
                spectrum: vec![],
                iq: vec![],
                first: t,
            });
        }
        let (seg, cap) = s.segment(t as u64);
        let n = probe.cfg.n;
        let mut fft = Analyzer::new(probe.cfg);
        let raw = s.read(t - n as i64 / 2, n, &[lane], seg)?;
        let spectrum = fft.spectrum(&raw[0]);
        let taps = probe.band.map(Band::kernel);
        let halo = taps.as_ref().map_or(0, |v| v.len() / 2);
        let count = probe.span.min((8_000_000 / (halo * 2 + 1)).max(512));
        let first = (t - count as i64 / 2).max(cap.start as i64);
        let count = count.min((s.end(seg) as i64 - first).max(0) as usize);
        let from = first - halo as i64;
        let mut iq = s.read(from, count + 2 * halo, &[lane], seg)?.pop().unwrap();
        if let (Some(b), Some(h)) = (probe.band, taps) {
            iq = b.apply(&mut iq, from, &h)
        }
        Ok(Self {
            probe,
            spectrum,
            iq,
            first,
        })
    }
    pub fn level(&self, f: f64) -> f32 {
        let n = self.spectrum.len();
        self.spectrum[(((f + 0.5) * n as f64).round() as usize).min(n - 1)]
    }
    pub fn trace(&self, mode: usize, width: usize) -> Vec<f32> {
        let step = self.iq.len().div_ceil(width.max(1)).max(1);
        let mut prev = None;
        let mut out: Vec<f32> = self
            .iq
            .chunks(step)
            .map(|chunk| {
                let mut peak = 0f32;
                for &z in chunk {
                    let value = match mode {
                        0 => z.re,
                        1 => z.im,
                        2 => z.norm(),
                        3 => z.arg() / std::f32::consts::PI,
                        _ => prev.map_or(0., |p: C| (z * p.conj()).arg() / std::f32::consts::PI),
                    };
                    if value.abs() > peak.abs() {
                        peak = value
                    }
                    prev = Some(z);
                }
                peak
            })
            .collect();
        let peak = if mode >= 3 {
            1.
        } else {
            out.iter().map(|v| v.abs()).fold(1e-15, f32::max)
        };
        for v in &mut out {
            *v = if mode == 2 {
                *v / peak
            } else {
                0.5 + 0.48 * *v / peak
            }
        }
        out
    }
}
