//! Pairwise delay and constant complex rotation on the shared sample timeline.
use crate::{
    analysis::Reply,
    df::Offset,
    dsp::Band,
    recording::{Segment, Session},
};
use anyhow::{Context, Result, ensure};
use rustfft::{
    FftPlanner,
    num_complex::{Complex32 as C, Complex64},
};
use serde::{Deserialize, Serialize};
use std::f64::consts::TAU;

// Bound the padded FFTs and scratch space per request, including in Wasm.
pub const MAX_SAMPLES: u64 = 1 << 20;
pub const MIN_SAMPLES: u64 = 64;
/// Shorter matches are flagged in Global and excluded in Overlap.
pub const MIN_OVERLAP: usize = 32;

#[derive(Clone, Copy, PartialEq)]
pub enum Method {
    Global,
    Overlap,
    Calibration,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DelayRequest {
    pub reference: usize,
    pub target: usize,
    pub start: u64,
    pub end: u64,
    pub band: Band,
    /// Symmetric search radius in samples, before the overlap guard.
    pub max_lag: usize,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Delay {
    /// Positive when the target arrives later.
    pub samples: f64,
    /// Target minus reference after removing the fitted delay.
    pub aligned: Phase,
    /// Direct measurement with no lag correction.
    pub synced: Phase,
    /// Strongest sampled lag outside the guard interval and its magnitude.
    pub rival: Option<[f32; 2]>,
    pub peak_to_rms: f64,
    pub quality: Quality,
    /// Display magnitudes at half-sample intervals, zero lag in the middle.
    /// Two bytes per lag bound the largest plot to 8 MiB, including on the wire.
    pub curve: Vec<[u8; 2]>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Phase {
    pub radians: f64,
    pub magnitude: f64,
    /// Angle and relative magnitude of the cross-spectrum summed in each frequency group.
    pub groups: Vec<[f32; 2]>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Fit {
    pub samples: f64,
    pub phase: Phase,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Calibration {
    /// Target / reference in-band RMS before energy normalization.
    pub gain_db: f64,
    pub coarse: Fit,
    /// None when the slope is unidentifiable or outside the search range.
    pub regression: Option<Fit>,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub enum Quality {
    Unresolved,
    Ambiguous,
    Weak,
    LimitedOverlap,
    AtLimit,
    Isolated,
}

impl Session {
    pub(crate) fn delay(
        &self,
        q: DelayRequest,
        method: Method,
        offsets: Option<[Offset; 2]>,
    ) -> Result<Reply> {
        ensure!(q.reference != q.target, "Choose two different channels");
        let n = q.end.saturating_sub(q.start);
        ensure!(
            (MIN_SAMPLES..=MAX_SAMPLES).contains(&n) && q.end <= self.len,
            "Select {MIN_SAMPLES} to {MAX_SAMPLES} samples"
        );
        ensure!(
            q.max_lag > 0 && q.max_lag < n as usize,
            "Invalid maximum delay"
        );
        let band = q.band;
        ensure!(
            band.width > 0.
                && band.width <= 1.
                && band.center.abs() + band.width / 2. <= 0.5 + f64::EPSILON,
            "Invalid frequency bounds"
        );
        let locate = |ch: usize| -> Result<_> {
            let &(source, lane) = self.channels.get(ch).context("Unknown channel")?;
            let src = &self.sources[source];
            let (segment, _) = Segment::at(&src.captures, q.start)
                .filter(|(_, c)| c.end >= q.end)
                .context("Select one continuous capture in both channels")?;
            Ok((src, lane, segment))
        };
        let (a, x, i) = locate(q.reference)?;
        let (b, y, j) = locate(q.target)?;
        let read = |src: &crate::recording::Source, lanes: &[usize], segment| {
            src.read(q.start as i64, n as usize, lanes, segment)
        };
        let (reference, target) = if std::ptr::eq(a, b) {
            let mut pair = read(a, &[x, y], i)?;
            let target = pair.pop().unwrap();
            (pair.pop().unwrap(), target)
        } else {
            (
                read(a, &[x], i)?.pop().unwrap(),
                read(b, &[y], j)?.pop().unwrap(),
            )
        };
        analyze_pair(reference, target, band, method, q.max_lag, offsets)
    }
}

fn energy(x: &[C]) -> f64 {
    x.iter().map(|v| f64::from(v.norm_sqr())).sum()
}

// Fraction of each channel's energy inside the overlapping interval.
// For positive lag k compare x[..N-k] with y[k..], reversed for negative lag.
struct Energy {
    cumulative: Vec<f64>,
    leading_constant: usize,
    trailing_constant: usize,
}

impl Energy {
    fn new(samples: &[C]) -> Self {
        let mut cumulative = Vec::with_capacity(samples.len() + 1);
        cumulative.push(0.);
        let mut total = 0.;
        for z in samples {
            total += f64::from(z.re).powi(2) + f64::from(z.im).powi(2);
            cumulative.push(total);
        }
        if total > 0. {
            for s in &mut cumulative {
                *s /= total;
            }
        }
        // Removing the whole selection's mean turns silence into a constant
        // nonzero vector. Two such tails would give a perfect spurious match.
        Self {
            cumulative,
            leading_constant: samples.iter().take_while(|&&z| z == samples[0]).count(),
            trailing_constant: samples
                .iter()
                .rev()
                .take_while(|&&z| z == samples[samples.len() - 1])
                .count(),
        }
    }

    // Normalize at integer lags *before* interpolating. Otherwise the
    // interpolated numerator can ring into a silent tail with tiny energy.
    fn normalize(&self, target: &Self, curve: &mut [C]) {
        let n = self.cumulative.len() - 1;
        let m = curve.len();
        for (i, v) in curve.iter_mut().enumerate() {
            let (a, b, k) = if i <= m / 2 {
                (self, target, i)
            } else {
                (target, self, m - i)
            };
            if k > n - MIN_OVERLAP || n - k <= a.leading_constant.max(b.trailing_constant) {
                *v = C::default();
                continue;
            }
            let product = a.cumulative[n - k] * (b.cumulative[n] - b.cumulative[k]);
            // Avoid amplifying FFT roundoff at effectively silent lags.
            if product > 1e-12 {
                *v /= (product.sqrt() as f32).max(v.norm());
            } else {
                *v = C::default();
            }
        }
    }
}

fn analyze_pair(
    mut x: Vec<C>,
    mut y: Vec<C>,
    band: Band,
    method: Method,
    max_lag: usize,
    offsets: Option<[Offset; 2]>,
) -> Result<Reply> {
    let overlap = method == Method::Overlap;
    let n = x.len();
    // Padding to at least 2N-1 prevents a large delay wrapping to the other side.
    let m = (2 * n).next_power_of_two();
    let mut planner = FftPlanner::new();
    let fft = planner.plan_fft_forward(m);
    let bin = |f: f64| ((f + 0.5) * m as f64).ceil().clamp(0., m as f64) as usize;
    let bins = bin(band.center - band.width / 2.)..bin(band.center + band.width / 2.);
    ensure!(
        bins.len() >= 2,
        "Select more time or bandwidth to resolve the signal"
    );
    let mut weights = [None, None];
    let mut powers = [0.; 2];
    for (i, data) in [&mut x, &mut y].into_iter().enumerate() {
        let mean = data
            .iter()
            .map(|&v| Complex64::new(v.re.into(), v.im.into()))
            .sum::<Complex64>()
            / n as f64;
        let mean = C::new(mean.re as f32, mean.im as f32);
        for v in data.iter_mut() {
            *v -= mean;
        }
        data.resize(m, C::default());
        if overlap {
            // The numerator and both energy sums must use the same finite
            // records. Project onto the selected band, then clip back to A–B.
            if bins.len() != m {
                fft.process(data);
                data.rotate_left(m / 2);
                ensure!(
                    energy(&data[bins.clone()]) > 1e-12 * energy(data),
                    "No usable energy in this band"
                );
                data[..bins.start].fill(C::default());
                data[bins.end..].fill(C::default());
                data.rotate_right(m / 2);
                planner.plan_fft_inverse(m).process(data);
                for v in &mut data[..n] {
                    *v /= m as f32;
                }
                data[n..].fill(C::default());
            }
            weights[i] = Some(Energy::new(&data[..n]));
        }
        fft.process(data);
        data.rotate_left(m / 2);
        let used = if overlap { 0..m } else { bins.clone() };
        let power = energy(&data[used.clone()]);
        ensure!(
            power.is_finite() && power > 1e-12 * energy(data),
            "No usable energy in this band"
        );
        // Check band coverage on the original data. Estimate gain and
        // normalize using corrected power so Δ gain is also a residual.
        let power = if let Some(pair) = offsets {
            pair[i].correct(&mut data[used.clone()], used.start, m)?;
            let corrected = energy(&data[used.clone()]);
            ensure!(
                corrected.is_finite() && corrected > 0.,
                "Invalid corrected power"
            );
            corrected
        } else {
            power
        };
        powers[i] = power;
        let scale = (1. / power.sqrt()) as f32;
        for v in &mut data[used] {
            *v *= scale;
        }
    }
    // With unit in-band energies, |sum Y conj(X) exp(j 2π f d)| <= 1.
    let bins = if overlap { 0..m } else { bins };
    let cross = &mut y[bins.clone()];
    for (v, r) in cross.iter_mut().zip(&x[bins.clone()]) {
        *v *= r.conj();
    }
    let spectral_norm = energy(cross).sqrt();
    ensure!(spectral_norm > 0., "No shared spectral energy");
    // Participation ratio in unpadded bins. A near-single line cannot
    // distinguish an arbitrary rotation from a delay, even at high SNR.
    let effective_bins =
        (cross.iter().map(|v| v.norm() as f64).sum::<f64>() / spectral_norm).powi(2) * n as f64
            / m as f64;
    if let [Some(reference), Some(target)] = weights {
        cross.rotate_right(m / 2);
        planner.plan_fft_inverse(m).process(cross);
        reference.normalize(&target, cross);
        fft.process(cross);
        cross.rotate_left(m / 2);
        for z in cross.iter_mut() {
            *z /= m as f32;
        }
    }
    // Sample the lag axis at half-sample spacing. Shifting the entire band
    // to bin zero changes only the angle, which we recompute below.
    x.resize(2 * m, C::default());
    x[..cross.len()].copy_from_slice(cross);
    x[cross.len()..].fill(C::default());
    planner.plan_fft_inverse(2 * m).process(&mut x);
    // Limit the search only after interpolation. Changing the search range
    // must not change the correlation or its normalization at any shared lag.
    let available = n - if overlap { MIN_OVERLAP } else { 1 };
    let limit = max_lag.min(available);
    x.rotate_right(2 * available);
    let all = &mut x[..4 * available + 1];
    if overlap {
        // A bandlimited interpolant may slightly overshoot the unit bound.
        for z in all.iter_mut() {
            *z /= z.norm().max(1.);
        }
    }
    // Keep a fixed contrast reference. A very narrow search can contain
    // only the main lobe, making even a perfect copy look weak.
    let rms = (energy(all) / all.len() as f64).sqrt();
    let start = 2 * (available - limit);
    let curve = &all[start..start + 4 * limit + 1];
    let lag = |i: usize| i as f64 * 0.5 - limit as f64;
    let strongest = |slice: &[C]| {
        slice
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| a.norm_sqr().total_cmp(&b.norm_sqr()))
            .unwrap()
            .0
    };
    let best = strongest(curve);
    ensure!(
        curve[best].norm_sqr() > 0.,
        "No correlation at the selected lags"
    );
    let guard = (2. / band.width).floor() as usize;
    let rival = curve
        .iter()
        .enumerate()
        .filter(|(i, _)| i.abs_diff(best) > guard)
        .max_by(|(_, a), (_, b)| a.norm_sqr().total_cmp(&b.norm_sqr()))
        .map(|(i, v)| [lag(i) as f32, v.norm()]);
    let spectrum = CrossSpectrum {
        data: cross,
        first: bins.start as i64 - (m / 2) as i64,
        m,
    };
    let samples = spectrum.refine(lag(best), limit as f64);
    let aligned = spectrum.phase(samples);
    let synced = spectrum.phase(0.);
    let peak = aligned.magnitude;
    let peak_to_rms = peak / rms;
    let quality = if effective_bins < 6. {
        Quality::Unresolved
    } else if limit < available && samples.abs() >= limit as f64 - 1e-7 {
        Quality::AtLimit
    } else if rival.is_some_and(|[_, v]| v as f64 >= 0.9 * peak) {
        Quality::Ambiguous
    } else if peak_to_rms < 6. {
        Quality::Weak
    } else if n as f64 - samples.abs() < MIN_OVERLAP as f64
        || (overlap && samples.abs() > 0.9 * n as f64)
    {
        Quality::LimitedOverlap
    } else {
        Quality::Isolated
    };
    let delay = Delay {
        samples,
        aligned,
        synced,
        rival,
        peak_to_rms,
        quality,
        curve: curve
            .iter()
            .map(|z| ((z.norm() * u16::MAX as f32).round() as u16).to_be_bytes())
            .collect(),
    };
    if method != Method::Calibration {
        return Ok(Reply::Delay(delay));
    }
    let coarse = Fit {
        samples: lag(best),
        phase: spectrum.phase(lag(best)),
    };
    let regression = if delay.quality == Quality::Unresolved {
        None
    } else {
        spectrum.regress(&coarse, limit as f64)
    };
    Ok(Reply::Calibration(
        delay,
        Box::new(Calibration {
            gain_db: 10. * (powers[1] / powers[0]).log10(),
            coarse,
            regression,
        }),
    ))
}

struct CrossSpectrum<'a> {
    data: &'a [C],
    first: i64,
    m: usize,
}

impl CrossSpectrum<'_> {
    // After coarse alignment Y conj(X) has phase Δφ − ω Δd. Fit the
    // small principal-angle residuals with equal weight per strong bin.
    fn regress(&self, coarse: &Fit, limit: f64) -> Option<Fit> {
        let threshold =
            self.data.iter().map(|v| v.norm() as f64).sum::<f64>() / self.data.len() as f64;
        let rotate = Complex64::from_polar(1., -coarse.phase.radians);
        let (mut count, mut mean_w, mut mean_angle) = (0., 0., 0.);
        let (mut variance, mut covariance) = (0., 0.);
        for ((w, z), raw) in self.aligned(coarse.samples).zip(self.data) {
            if f64::from(raw.norm()) < threshold {
                continue;
            }
            let angle = (z * rotate).arg();
            // Center online to retain precision for narrow off-center bands.
            count += 1.;
            let dw = w - mean_w;
            mean_w += dw / count;
            mean_angle += (angle - mean_angle) / count;
            variance += dw * (w - mean_w);
            covariance += dw * (angle - mean_angle);
        }
        if count < 2. || variance <= 0. {
            return None;
        }
        let slope = covariance / variance;
        let samples = coarse.samples - slope;
        if !samples.is_finite() || samples.abs() > limit {
            return None;
        }
        let intercept = coarse.phase.radians + mean_angle - slope * mean_w;
        // Evaluate correlation and grouped spectrum at the fitted lag, but
        // retain the regression intercept instead of the complex mean angle.
        let mut phase = self.phase(samples);
        phase.radians = intercept.sin().atan2(intercept.cos());
        Some(Fit { samples, phase })
    }

    // Restore signed baseband frequencies, including for off-center selections.
    fn aligned(&self, delay: f64) -> impl Iterator<Item = (f64, Complex64)> {
        let step = TAU / self.m as f64;
        let mut rotation = Complex64::from_polar(1., step * self.first as f64 * delay);
        let advance = Complex64::from_polar(1., step * delay);
        self.data.iter().enumerate().map(move |(i, &v)| {
            let z = Complex64::new(v.re.into(), v.im.into()) * rotation;
            rotation *= advance;
            ((self.first + i as i64) as f64 * step, z)
        })
    }

    // Newton steps on |R(d)|² using analytic derivatives. Stay in the
    // winning half-sample cell. No unwrapping across weak or missing bins.
    fn refine(&self, coarse: f64, limit: f64) -> f64 {
        let mut d = coarse;
        for _ in 0..4 {
            let [mut r, mut a, mut b] = [Complex64::default(); 3];
            for (w, z) in self.aligned(d) {
                r += z;
                a += z * w;
                b += z * (w * w);
            }
            let curvature = a.norm_sqr() - (r.conj() * b).re;
            if curvature >= 0. {
                break;
            }
            let step = (r.conj() * a).im / curvature;
            d = (d + step)
                .clamp(coarse - 0.25, coarse + 0.25)
                .clamp(-limit, limit);
            if step.abs() < 1e-7 {
                break;
            }
        }
        d
    }

    fn phase(&self, d: f64) -> Phase {
        let (total, groups) = phase_groups(self.data.len(), self.aligned(d).map(|(_, z)| z));
        Phase {
            magnitude: total.norm().min(1.),
            radians: total.arg(),
            groups,
        }
    }
}

pub(crate) const PHASE_GROUPS: usize = 192;

// Sum complex cross-products before taking angles. Group boundaries are
// identical for the pairwise calibration and all-channel array views.
pub(crate) fn phase_groups(
    bins: usize,
    mut products: impl Iterator<Item = Complex64>,
) -> (Complex64, Vec<[f32; 2]>) {
    let count = bins.min(PHASE_GROUPS);
    let mut sums = Vec::with_capacity(count);
    let mut start = 0;
    for i in 1..=count {
        let end = (i * bins).div_ceil(count);
        sums.push(products.by_ref().take(end - start).sum::<Complex64>());
        start = end;
    }
    let total = sums.iter().sum();
    let max = sums
        .iter()
        .map(|z| z.norm())
        .fold(f64::MIN_POSITIVE, f64::max);
    let groups = sums
        .into_iter()
        .map(|z| [z.arg() as f32, (z.norm() / max) as f32])
        .collect();
    (total, groups)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limited(x: Vec<C>, y: Vec<C>, band: Band, overlap: bool, limit: usize) -> Result<Delay> {
        let method = if overlap {
            Method::Overlap
        } else {
            Method::Global
        };
        let Reply::Delay(d) = analyze_pair(x, y, band, method, limit, None)? else {
            unreachable!()
        };
        Ok(d)
    }

    fn estimate(x: Vec<C>, y: Vec<C>, band: Band, overlap: bool) -> Result<Delay> {
        let max_lag = x.len() - 1;
        limited(x, y, band, overlap, max_lag)
    }

    fn global(x: Vec<C>, y: Vec<C>, band: Band) -> Result<Delay> {
        estimate(x, y, band, false)
    }

    const FULL: Band = Band {
        center: 0.,
        width: 1.,
    };

    // Evaluate a continuous multitone waveform at arbitrary sampling instants.
    fn signal(t: f64) -> C {
        (0..80)
            .map(|i| {
                let f = (i as f64 * 0.61803398875).fract() * 0.91 - 0.455;
                let phase = (i * i * 73 % 101) as f64 / 101.;
                C::from_polar(0.1, (TAU * (f * t + phase).fract()) as f32)
            })
            .sum()
    }

    #[test]
    fn fractional_delay_and_baseband_intercept() {
        for (delay, phase) in [(3.375, 3.13), (-0.47, -3.12), (0.125, 0.8)] {
            let x: Vec<_> = (0..8192).map(|i| signal(i as f64)).collect();
            let y: Vec<_> = (0..8192)
                .map(|i| signal(i as f64 - delay) * C::from_polar(0.4, phase))
                .collect();
            for band in [
                FULL,
                Band {
                    center: -0.225,
                    width: 0.4,
                },
            ] {
                let d = global(x.clone(), y.clone(), band).unwrap();
                assert!((d.samples - delay).abs() < 0.01, "{}", d.samples);
                assert!((d.aligned.radians - phase as f64).abs() < 0.02);
                assert!(d.aligned.magnitude > 0.99);
                // This comb has many nearly equivalent alignments when
                // shorter overlaps carry as much weight as the whole record.
                let local = estimate(x.clone(), y.clone(), band, true).unwrap();
                assert_eq!(local.quality, Quality::Ambiguous);
                assert!(local.rival.unwrap()[1] > 0.99);
            }
        }
    }

    fn noise(mut seed: u32) -> Vec<C> {
        let mut random = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as i32 as f32 / i32::MAX as f32
        };
        (0..5000).map(|_| C::new(random(), random())).collect()
    }

    #[test]
    fn regression_limits_the_influence_of_a_conflicting_tone() {
        let mut x = noise(57);
        let mut y = x.clone();
        for (i, (a, b)) in x.iter_mut().zip(&mut y).enumerate() {
            let tone = C::from_polar(0.4, (TAU * (i % 4) as f64 / 4.) as f32);
            *a += tone;
            *b += tone * C::from_polar(1., 1.);
        }
        let Reply::Calibration(d, c) =
            analyze_pair(x, y, FULL, Method::Calibration, 32, None).unwrap()
        else {
            panic!()
        };
        let fit = c.regression.unwrap();
        assert!(d.samples.abs() > 0.04);
        assert!(fit.samples.abs() < 0.005);
        assert!(fit.phase.radians.abs() < 0.01);
        assert!(fit.phase.magnitude < d.aligned.magnitude);
        assert!((c.gain_db).abs() < 0.1);
    }

    #[test]
    fn regression_preserves_dc_intercept_and_honors_lag_limit() {
        let x: Vec<_> = (0..8192).map(|i| signal(i as f64)).collect();
        let y: Vec<_> = (0..8192)
            .map(|i| signal(i as f64 - 3.125) * C::from_polar(0.5, 3.12))
            .collect();
        let band = Band {
            center: -0.2,
            width: 0.4,
        };
        for (a, b, sign) in [(&x, &y, 1.), (&y, &x, -1.)] {
            for limit in [3, 32] {
                let Reply::Calibration(_, c) =
                    analyze_pair(a.clone(), b.clone(), band, Method::Calibration, limit, None)
                        .unwrap()
                else {
                    panic!()
                };
                if limit == 3 {
                    assert!(c.regression.is_none());
                    continue;
                }
                let fit = c.regression.unwrap();
                assert!((c.gain_db + sign * 6.0206).abs() < 0.03);
                assert!((fit.samples - sign * 3.125).abs() < 0.01);
                assert!((fit.phase.radians - sign * 3.12).abs() < 0.02);
            }
        }
    }

    #[test]
    fn overlap_matches_direct_local_energy_at_every_integer_lag() {
        let n = 175;
        let mut x = noise(16)[..n].to_vec();
        let mut y = noise(89)[..n].to_vec();
        // Nonstationary power makes simple sample-count scaling incorrect.
        for z in &mut x[..37] {
            *z *= 5.;
        }
        let d = estimate(x.clone(), y.clone(), FULL, true).unwrap();
        for data in [&mut x, &mut y] {
            let mean = data.iter().copied().sum::<C>() / n as f32;
            for v in data {
                *v -= mean;
            }
        }
        assert_eq!(d.curve.len(), 4 * (n - MIN_OVERLAP) + 1);
        for (i, &value) in d.curve.iter().enumerate() {
            let score = u16::from_be_bytes(value) as f32 / u16::MAX as f32;
            let lag = (i as f32 - (d.curve.len() / 2) as f32) / 2.;
            assert!((0. ..=1.).contains(&score));
            if lag.fract() != 0. {
                continue;
            }
            let size = n - lag.abs() as usize;
            let a = &x[(-lag) as usize..][..size];
            let b = &y[lag as usize..][..size];
            let sum: C = a.iter().zip(b).map(|(v, w)| v.conj() * w).sum();
            let expected = sum.norm() as f64 / (energy(a) * energy(b)).sqrt();
            assert!(
                (score as f64 - expected).abs() < 1e-5,
                "{lag} {score} {expected}"
            );
        }
    }

    #[test]
    fn limiting_lags_selects_the_in_range_echo_and_preserves_the_curve() {
        let x = noise(57);
        let mut y = vec![C::default(); x.len()];
        for i in 0..x.len() - 600 {
            y[i + 600] += x[i];
            y[i + 23] += x[i] * 0.65;
        }
        for overlap in [false, true] {
            let wide = limited(x.clone(), y.clone(), FULL, overlap, 900).unwrap();
            let narrow = limited(x.clone(), y.clone(), FULL, overlap, 80).unwrap();
            assert!((wide.samples - 600.).abs() < 0.05);
            assert!((narrow.samples - 23.).abs() < 0.05);
            assert!(narrow.rival.is_none_or(|r| r[0].abs() <= 80.));
            assert_eq!(narrow.curve, wide.curve[1640..=1960]);
            let tiny = limited(x.clone(), y.clone(), FULL, overlap, 1).unwrap();
            assert!(tiny.samples.abs() <= 1.);
            assert_eq!(tiny.curve.len(), 5);
        }
    }

    #[test]
    fn narrow_search_keeps_full_range_contrast_and_marks_clipped_peaks() {
        let x = noise(21);
        for overlap in [false, true] {
            let wide = estimate(x.clone(), x.clone(), FULL, overlap).unwrap();
            let tight = limited(x.clone(), x.clone(), FULL, overlap, 1).unwrap();
            assert_eq!(wide.peak_to_rms, tight.peak_to_rms);
            assert_eq!(tight.quality, Quality::Isolated);
            let mut y = x.clone();
            // Two adjacent arrivals pull the fitted peak past either boundary.
            for sign in [-1isize, 1] {
                y.fill(C::default());
                for i in 12..x.len() - 12 {
                    y[i] = x[i.wrapping_add_signed(-10 * sign)]
                        + x[i.wrapping_add_signed(-11 * sign)] * 0.25;
                }
                let d = limited(x.clone(), y.clone(), FULL, overlap, 10).unwrap();
                assert_eq!(d.samples, sign as f64 * 10.);
                assert_eq!(d.quality, Quality::AtLimit);
            }
        }
    }

    #[test]
    fn stationary_overlap_reaches_unity_in_both_directions() {
        let data = noise(79);
        let x = data[400..1400].to_vec();
        let y = data[..1000].to_vec();
        for (a, b, sign) in [(x.clone(), y.clone(), 1.), (y, x, -1.)] {
            let global = global(a.clone(), b.clone(), FULL).unwrap();
            let local = estimate(a, b, FULL, true).unwrap();
            assert!((global.aligned.magnitude - 0.6).abs() < 0.05);
            assert!((local.samples - 400. * sign).abs() < 0.01);
            assert!(local.aligned.magnitude > 0.998);
            assert!(local.rival.unwrap()[1] < 0.6);
        }
    }

    #[test]
    fn shared_broadband_noise_with_independent_receiver_noise() {
        // Fractional shift generated independently in the time domain.
        let raw = noise(73);
        let x = raw[64..raw.len() - 64].to_vec();
        let mut y: Vec<_> = raw
            .windows(129)
            .map(|w| {
                w.iter()
                    .enumerate()
                    .map(|(i, &v)| {
                        let t = i as f64 - 64. + 0.36;
                        let a = std::f64::consts::PI * t;
                        v * (a.sin() / a * (0.5 + 0.5 * (a / 64.).cos())) as f32
                    })
                    .sum::<C>()
                    * C::from_polar(1., 1.25)
            })
            .collect();
        for (v, z) in y.iter_mut().zip(noise(11)) {
            *v += z * 0.23;
        }
        for overlap in [false, true] {
            let d = estimate(x.clone(), y.clone(), FULL, overlap).unwrap();
            assert_eq!(d.quality, Quality::Isolated);
            assert!((d.samples - 0.36).abs() < 0.01);
            assert!((d.aligned.radians - 1.25).abs() < 0.01);
            assert!(d.aligned.magnitude > d.synced.magnitude + 0.1);
        }
        // A strong unrelated out-of-band line must not set the in-band phase.
        let mut x = x;
        for (i, (a, b)) in x.iter_mut().zip(&mut y).enumerate() {
            let z = C::from_polar(5., (TAU * (i % 4) as f64 / 4.) as f32);
            *a += z;
            *b -= z;
        }
        for overlap in [false, true] {
            let d = estimate(
                x.clone(),
                y.clone(),
                Band {
                    center: -0.25,
                    width: 0.45,
                },
                overlap,
            )
            .unwrap();
            assert!((d.samples - 0.36).abs() < 0.03, "{}", d.samples);
            assert!((d.aligned.radians - 1.25).abs() < 0.05);
        }
    }

    #[test]
    fn a_late_burst_does_not_wrap_and_reversing_the_pair_negates_both_offsets() {
        let mut x = noise(23);
        x[1450..].fill(C::default());
        let mut y = x
            .iter()
            .map(|v| v * C::from_polar(0.75, -1.2))
            .collect::<Vec<_>>();
        y.rotate_right(3401);
        for (a, b, sign) in [(x.clone(), y.clone(), 1.), (y, x, -1.)] {
            let local = estimate(a.clone(), b.clone(), FULL, true).unwrap();
            assert!(
                (local.samples - 3401. * sign).abs() < 0.01,
                "{}",
                local.samples
            );
            let d = global(a, b, FULL).unwrap();
            assert!((d.samples - 3401. * sign).abs() < 0.001);
            assert!((d.aligned.radians + 1.2 * sign).abs() < 0.001);
            assert_eq!(d.quality, Quality::Isolated);
            let i = (d.curve.len() as f64 / 2. + sign * 6802.) as usize;
            assert!(u16::from_be_bytes(d.curve[i]) > 64879);
        }
    }

    #[test]
    fn reject_silence_and_flag_unidentifiable_delays() {
        let tone: Vec<_> = (0..5000)
            .map(|i| C::from_polar(1., (TAU * 0.17 * i as f64) as f32))
            .collect();
        let rotated = tone
            .iter()
            .map(|z| z * C::from_polar(0.8, -1.375))
            .collect();
        let d = global(tone, rotated, FULL).unwrap();
        assert_eq!(d.quality, Quality::Unresolved);
        assert!((d.synced.radians + 1.375).abs() < 1e-5);
        assert!(d.synced.magnitude > 0.99999);
        let train: Vec<_> = noise(5)[..100].iter().copied().cycle().take(5000).collect();
        assert_eq!(
            global(train.clone(), train, FULL).unwrap().quality,
            Quality::Ambiguous
        );
        assert!(global(noise(1), vec![C::default(); 5000], FULL).is_err());
        assert!(matches!(
            global(noise(1), noise(2), FULL).unwrap().quality,
            Quality::Weak | Quality::Ambiguous
        ));
    }
}
