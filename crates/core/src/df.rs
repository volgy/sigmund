//! Narrowband horizontal MUSIC. The worker returns spatial covariance and grouped pair phases.
//! Steering, source count and the display reference can change without another read.
use crate::{
    delay::{MAX_SAMPLES, MIN_SAMPLES, PHASE_GROUPS, Phase, phase_groups},
    dsp::Band,
    recording::{Segment, Session},
};
use Voltage as C;
use anyhow::{Context, Result, ensure};
pub use rustfft::num_complex::Complex64 as Voltage;
use rustfft::{FftPlanner, num_complex::Complex32};
use serde::{Deserialize, Serialize};
use std::f64::consts::TAU;

pub const MAX_CHANNELS: usize = 8;
pub const LIGHT_SPEED: f64 = 299_792_458.;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Offset {
    pub samples: f64,
    pub radians: f32,
    pub gain_db: f32,
}

impl Offset {
    /// Invert the receiver response on consecutive FFT-shifted bins.
    /// DF and residual calibration must use the same baseband phase convention.
    pub(crate) fn correct(self, bins: &mut [Complex32], start: usize, m: usize) -> Result<()> {
        ensure!(
            self.samples.abs() <= MAX_SAMPLES as f64
                && self.radians.is_finite()
                && self.gain_db.abs() <= 600.,
            "Invalid receiver correction"
        );
        let omega = TAU / m as f64;
        let first = start as f64 - (m / 2) as f64;
        let mut z = C::from_polar(
            10f64.powf(-f64::from(self.gain_db) / 20.),
            omega * first * self.samples - f64::from(self.radians),
        );
        let advance = C::from_polar(1., omega * self.samples);
        for sample in bins {
            *sample *= Complex32::new(z.re as f32, z.im as f32);
            z *= advance;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Selection {
    pub start: u64,
    pub end: u64,
    pub band: Band,
    pub mask: u64,
    /// Measured receiver errors, in ascending order of set channel bits.
    pub offsets: Option<[Offset; MAX_CHANNELS]>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Measurement {
    pub raw: Covariance,
    pub corrected: Option<Covariance>,
}

/// Lower triangle including the diagonal, row-major, [real, imaginary].
#[derive(Debug, Serialize, Deserialize)]
pub struct Covariance {
    values: Vec<[f64; 2]>,
    /// Angle and relative strength per frequency group, strict lower triangle.
    groups: Vec<Vec<[f32; 2]>>,
}

impl Session {
    pub(crate) fn direction(&self, q: Selection) -> Result<Measurement> {
        let n = q.end.saturating_sub(q.start);
        ensure!(
            (MIN_SAMPLES..=MAX_SAMPLES).contains(&n) && q.end <= self.len,
            "Invalid DF interval"
        );
        let n = n as usize;
        let m = (2 * n).next_power_of_two();
        let Band { center, width } = q.band;
        ensure!(
            width > 0. && center.abs() + width * 0.5 <= 0.5 + f64::EPSILON,
            "Invalid DF band"
        );
        let bin = |u: f64| ((u + 0.5) * m as f64).ceil().clamp(0., m as f64) as usize;
        let bins = bin(center - width * 0.5)..bin(center + width * 0.5);
        ensure!(!bins.is_empty(), "Select more time or bandwidth");
        let count = q.mask.count_ones() as usize;
        ensure!(
            (2..=MAX_CHANNELS).contains(&count)
                && (self.channels.len() >= 64 || q.mask >> self.channels.len() == 0),
            "Select two to eight channels"
        );
        // Decode interleaved lanes together. The channel mask need not be contiguous.
        let mut spectra = Vec::with_capacity(count);
        let mut pending = q.mask;
        let fft = FftPlanner::new().plan_fft_forward(m);
        while pending != 0 {
            let first = pending.trailing_zeros() as usize;
            let src = self.channels[first].0;
            let s = &self.sources[src];
            let (seg, _) = Segment::at(&s.captures, q.start)
                .filter(|(_, cap)| cap.end >= q.end)
                .context("Select one continuous capture per channel")?;
            let mut lanes = vec![];
            while pending != 0 {
                let ch = pending.trailing_zeros() as usize;
                if self.channels[ch].0 != src {
                    break;
                }
                lanes.push(self.channels[ch].1);
                pending &= pending - 1;
            }
            for mut data in s.read(q.start as i64, n, &lanes, seg)? {
                let mean = data.iter().copied().map(double).sum::<C>() / n as f64;
                let mean = Complex32::new(mean.re as f32, mean.im as f32);
                for z in &mut data {
                    *z -= mean;
                }
                data.resize(m, Complex32::default());
                fft.process(&mut data);
                data.rotate_left(m / 2);
                let power = |v: &[Complex32]| v.iter().map(|z| double(*z).norm_sqr()).sum::<f64>();
                ensure!(
                    power(&data[bins.clone()]) > 1e-12 * power(&data),
                    "No usable energy in one or more channels"
                );
                data.copy_within(bins.clone(), 0);
                data.truncate(bins.len());
                data.shrink_to_fit();
                spectra.push(data);
            }
        }
        let raw = covariance(&spectra);
        let corrected = if let Some(offsets) = q.offsets {
            for (data, offset) in spectra.iter_mut().zip(offsets) {
                offset.correct(data, bins.start, m)?;
            }
            Some(covariance(&spectra))
        } else {
            None
        };
        Ok(Measurement { raw, corrected })
    }
}

fn covariance(spectra: &[Vec<Complex32>]) -> Covariance {
    let mut values = Vec::new();
    let mut groups = Vec::new();
    for (i, x) in spectra.iter().enumerate() {
        for y in &spectra[..i] {
            let products = x.iter().zip(y).map(|(&a, &b)| double(a) * double(b).conj());
            let (z, pair) = phase_groups(x.len(), products);
            values.push([z.re, z.im]);
            groups.push(pair);
        }
        values.push([x.iter().map(|z| double(*z).norm_sqr()).sum(), 0.]);
    }
    Covariance { values, groups }
}

#[derive(Debug)]
pub struct Modes {
    /// Sorted largest first. The trace is one.
    pub power: Vec<f64>,
    pub vectors: Vec<Vec<C>>,
    pub covariance: Vec<Vec<C>>,
    groups: Vec<Vec<[f32; 2]>>,
}

impl Covariance {
    pub fn modes(self, n: usize) -> Result<Modes> {
        ensure!(
            (2..=MAX_CHANNELS).contains(&n)
                && self.values.len() == n * (n + 1) / 2
                && self.groups.len() == n * (n - 1) / 2
                && self
                    .groups
                    .iter()
                    .all(|g| (1..=PHASE_GROUPS).contains(&g.len())
                        && g.iter()
                            .all(|[a, w]| a.is_finite() && (0.0..=1.).contains(w))),
            "Invalid array measurement"
        );
        let mut r = vec![vec![C::default(); n]; n];
        let mut entries = self.values.iter();
        for i in 0..n {
            for j in 0..=i {
                let &[re, im] = entries.next().unwrap();
                ensure!(
                    re.is_finite() && im.is_finite() && (i != j || (re > 0. && im == 0.)),
                    "Invalid covariance"
                );
                r[i][j] = C::new(re, im);
                r[j][i] = r[i][j].conj();
            }
        }
        let trace: f64 = r.iter().enumerate().map(|(i, row)| row[i].re).sum();
        ensure!(trace.is_finite() && trace > 0., "Invalid array power");
        for z in r.iter_mut().flatten() {
            *z /= trace;
        }
        eigensystem(r, self.groups)
    }
}

// Cyclic complex Hermitian Jacobi diagonalization for 2–8 channels. Each
// plane rotation annihilates the (p,q) entry by a unitary similarity.
// Accumulate eigenvectors as rows here (ordinary transpose, no conjugation).
fn eigensystem(covariance: Vec<Vec<C>>, groups: Vec<Vec<[f32; 2]>>) -> Result<Modes> {
    let n = covariance.len();
    let mut a = covariance.clone();
    let mut v = vec![vec![C::default(); n]; n];
    for (i, row) in v.iter_mut().enumerate() {
        row[i] = C::ONE;
    }
    for _ in 0..40 {
        let mut done = true;
        for p in 0..n {
            for q in p + 1..n {
                let z = a[p][q];
                let mag = z.norm();
                if mag < 1e-14 {
                    continue;
                }
                done = false;
                let tau = (a[q][q].re - a[p][p].re) / (2. * mag);
                let t = tau.signum() / (tau.abs() + tau.hypot(1.));
                let c = 1. / (1. + t * t).sqrt();
                let s = z * (c * t / mag);
                for row in &mut a {
                    let (x, y) = (row[p], row[q]);
                    row[p] = c * x - s.conj() * y;
                    row[q] = s * x + c * y;
                }
                for i in 0..n {
                    let (x, y) = (a[p][i], a[q][i]);
                    a[p][i] = c * x - s * y;
                    a[q][i] = s.conj() * x + c * y;
                    let (x, y) = (v[p][i], v[q][i]);
                    v[p][i] = c * x - s.conj() * y;
                    v[q][i] = s * x + c * y;
                }
            }
        }
        if done {
            let mut order: Vec<_> = (0..n).collect();
            order.sort_by(|&i, &j| a[j][j].re.total_cmp(&a[i][i].re));
            ensure!(
                order.iter().all(|&i| a[i][i].re >= -1e-10),
                "Invalid spatial covariance"
            );
            let power = order.iter().map(|&i| a[i][i].re.max(0.)).collect();
            let vectors = order.iter().map(|&i| v[i].clone()).collect();
            return Ok(Modes {
                power,
                vectors,
                covariance,
                groups,
            });
        }
    }
    anyhow::bail!("Spatial eigendecomposition did not converge")
}

#[derive(Clone, Debug, PartialEq)]
pub enum Array {
    /// East and north offsets in meters in measurement channel order.
    Positions(Vec<[f64; 2]>),
    /// Complex receive vectors on a sorted clockwise grid in degrees.
    Responses {
        azimuths: Vec<f64>,
        rows: Vec<Vec<C>>,
    },
}

#[derive(Debug)]
pub struct Scan {
    azimuths: Vec<f64>,
    pub db: Vec<f64>,
    /// Local maxima, sorted by descending pseudospectrum.
    pub peaks: Vec<usize>,
}

impl Scan {
    pub fn angle(&self, i: usize) -> f64 {
        self.azimuths[i]
    }

    /// The two neighbors of north may lie on opposite sides of the wrap.
    pub fn nearest(&self, degrees: f64) -> usize {
        let a = degrees.rem_euclid(360.);
        let n = self.azimuths.len();
        let next = self.azimuths.partition_point(|&v| v < a) % n;
        let prev = (next + n - 1) % n;
        if (self.angle(next) - a).rem_euclid(360.) <= (a - self.angle(prev)).rem_euclid(360.) {
            next
        } else {
            prev
        }
    }
}

impl Modes {
    pub fn correlation(&self, target: usize, reference: usize) -> C {
        let r = &self.covariance;
        r[target][reference] / (r[target][target].re * r[reference][reference].re).sqrt()
    }

    /// Target minus reference. Swapping channels conjugates every cross-product.
    pub fn phase(&self, target: usize, reference: usize) -> Option<Phase> {
        if target == reference || target.max(reference) >= self.power.len() {
            return None;
        }
        let i = target.max(reference);
        let j = target.min(reference);
        let mut groups = self.groups[i * (i - 1) / 2 + j].clone();
        if target < reference {
            for [angle, _] in &mut groups {
                *angle = -*angle;
            }
        }
        let z = self.correlation(target, reference);
        Some(Phase {
            radians: z.arg(),
            magnitude: z.norm().min(1.),
            groups,
        })
    }

    pub fn music(&self, array: &Array, hz: f64, sources: usize) -> Result<Scan> {
        let n = self.power.len();
        ensure!(
            hz.is_finite() && hz > 0.,
            "A positive RF frequency is required"
        );
        ensure!(
            sources > 0 && sources < n,
            "Reserve at least one noise mode"
        );
        ensure!(
            self.power[sources - 1] - self.power[sources] > 1e-12,
            "Signal and noise modes are indistinguishable at this source count"
        );
        let mut db = Vec::new();
        let mut project = |a: &[C]| -> Result<()> {
            ensure!(
                a.len() == n,
                "Steering vector does not match visible channels"
            );
            let norm: f64 = a.iter().map(|z| z.norm_sqr()).sum();
            ensure!(
                norm.is_finite() && norm > 0.,
                "Empty or invalid steering vector"
            );
            let leakage: f64 = self.vectors[sources..]
                .iter()
                .map(|v| {
                    v.iter()
                        .zip(a)
                        .map(|(x, y)| x.conj() * y)
                        .sum::<C>()
                        .norm_sqr()
                })
                .sum();
            db.push(-10. * (leakage / norm).clamp(1e-12, 1.).log10());
            Ok(())
        };
        let azimuths = match array {
            Array::Positions(points) => {
                let mut a = vec![C::default(); n];
                ensure!(
                    points.len() == n && points.iter().any(|p| *p != points[0]),
                    "Use distinct antenna positions"
                );
                for i in 0..3600 {
                    let (east, north) = (TAU * i as f64 / 3600.).sin_cos();
                    for (z, [x, y]) in a.iter_mut().zip(points) {
                        *z = C::from_polar(1., TAU * hz / LIGHT_SPEED * (east * x + north * y));
                    }
                    project(&a)?;
                }
                (0..3600).map(|i| i as f64 / 10.).collect()
            }
            Array::Responses { azimuths, rows } => {
                ensure!(
                    (3..=36000).contains(&rows.len())
                        && rows.len() == azimuths.len()
                        && azimuths.iter().all(|a| (0.0..360.0).contains(a))
                        && azimuths.windows(2).all(|a| a[0] < a[1]),
                    "Expected 3–36000 increasing azimuths in [0°, 360°)"
                );
                for row in rows {
                    project(row)?;
                }
                azimuths.clone()
            }
        };
        let len = db.len();
        let mut peaks: Vec<_> = (0..len)
            .filter(|&i| db[i] > db[(i + len - 1) % len] && db[i] >= db[(i + 1) % len])
            .collect();
        peaks.sort_by(|&i, &j| db[j].total_cmp(&db[i]));
        ensure!(!peaks.is_empty(), "No distinct directional peak");
        Ok(Scan {
            azimuths,
            db,
            peaks,
        })
    }
}

fn double(z: Complex32) -> C {
    C::new(z.re.into(), z.im.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        analysis::{Job, Reply},
        delay::DelayRequest,
        recording::Demo,
    };

    #[test]
    fn measured_calibration_recovers_demo_bearings() {
        let session = Demo::Uca.generate();
        let mut corrections = [Offset::default(); 8];
        for (target, c) in corrections.iter_mut().enumerate().take(5).skip(1) {
            let q = DelayRequest {
                reference: 0,
                target,
                start: 20_000,
                end: 140_000,
                max_lag: 32,
                band: Band {
                    center: 0.,
                    width: 1.,
                },
            };
            let Reply::Calibration(d, cal) = session.analyze(Job::Calibration(q)).unwrap() else {
                panic!()
            };
            *c = Offset {
                samples: d.samples,
                radians: d.aligned.radians as f32,
                gain_db: cal.gain_db as f32,
            };
        }
        // Check on the second independent injection. Raw grouped phase
        // agrees with the pairwise measurement, including wrapped slopes.
        let q = Selection {
            start: 840_000,
            end: 960_000,
            mask: 31,
            band: Band {
                center: 0.,
                width: 1.,
            },
            offsets: Some(corrections),
        };
        let measurement = session.direction(q).unwrap();
        let raw = measurement.raw.modes(5).unwrap();
        let corrected = measurement.corrected.unwrap().modes(5).unwrap();
        let Reply::Delay(d) = session
            .analyze(Job::Delay(DelayRequest {
                reference: 0,
                target: 3,
                start: q.start,
                end: q.end,
                band: q.band,
                max_lag: 32,
            }))
            .unwrap()
        else {
            panic!()
        };
        let original = raw.phase(3, 0).unwrap();
        let reverse = raw.phase(0, 3).unwrap();
        assert!((original.magnitude - d.synced.magnitude).abs() < 1e-5);
        assert!((original.radians - d.synced.radians).abs() < 1e-5);
        assert_eq!(original.groups.len(), PHASE_GROUPS);
        for ((&[angle, w], &[a, b]), &[rev, strength]) in original
            .groups
            .iter()
            .zip(&d.synced.groups)
            .zip(&reverse.groups)
        {
            assert!((angle - a).abs() < 1e-5 && (w - b).abs() < 1e-5);
            assert_eq!((angle, w), (-rev, strength));
        }
        for i in 1..5 {
            let phase = corrected.phase(i, 0).unwrap();
            assert!(phase.magnitude > 0.999);
            let rms = (phase.groups.iter().map(|[a, _]| a * a).sum::<f32>()
                / phase.groups.len() as f32)
                .sqrt();
            assert!(rms.to_degrees() < 0.2);
        }
        // A different measurement reference still needs both original
        // channel corrections, even if the calibration reference is hidden.
        for (reference, target) in [(0, 1), (0, 2), (0, 3), (0, 4), (4, 2)] {
            let request = DelayRequest {
                reference,
                target,
                start: q.start,
                end: q.end,
                band: q.band,
                max_lag: 32,
            };
            let pair = [corrections[reference], corrections[target]];
            let Reply::Calibration(d, c) = session
                .analyze(Job::CalibrationResidual(request, pair))
                .unwrap()
            else {
                panic!()
            };
            assert!(d.samples.abs() < 0.001 && d.aligned.radians.to_degrees().abs() < 0.03);
            assert!(c.gain_db.abs() < 0.005);
            let fit = c.regression.unwrap();
            assert!(fit.samples.abs() < 0.001 && fit.phase.radians.to_degrees().abs() < 0.03);
            let z = corrected.correlation(target, reference);
            assert!((d.synced.radians - z.arg()).abs() < 1e-5);
            assert!((d.synced.magnitude - z.norm()).abs() < 1e-5);
        }
        let r = 0.4 * LIGHT_SPEED / 915e6;
        let layout = Array::Positions(
            (0..5)
                .map(|i| {
                    let (s, c) = (TAU * i as f64 / 5.).sin_cos();
                    [s * r, c * r]
                })
                .collect(),
        );
        for (start, end, center, width, expected) in [
            (16, 24, -0.25, 0.012, &[25.][..]),
            (28, 34, 0.08, 0.018, &[145.]),
            (35, 40, 0.32, 0.008, &[270.]),
            (71, 77, 0.08, 0.018, &[145., 270.]),
        ] {
            let q = Selection {
                start: start * 10000,
                end: end * 10000,
                band: Band { center, width },
                mask: 31,
                offsets: Some(corrections),
            };
            let Reply::Direction(m) = session.analyze(Job::Direction(q)).unwrap() else {
                panic!()
            };
            let modes = m.corrected.unwrap().modes(5).unwrap();
            let scan = modes
                .music(&layout, 915e6 + center * session.rate, expected.len())
                .unwrap();
            for angle in expected {
                assert!(
                    scan.peaks
                        .iter()
                        .take(expected.len())
                        .any(|&i| (scan.angle(i) - angle).abs() < 0.11),
                    "{scan:?}"
                );
            }
            if start == 71 {
                assert!((modes.power[1] - 0.2857).abs() < 0.001);
            }
        }
    }

    #[test]
    fn mirrored_linear_bearings_and_measured_steering() {
        // Two quarter-wavelength-spaced elements on a north-south axis.
        // Both 60° and 300° have a northward direction cosine of 1/2.
        let voltage = Complex32::from_polar(1., std::f32::consts::FRAC_PI_4);
        let m = covariance(&[vec![Complex32::ONE], vec![voltage]])
            .modes(2)
            .unwrap();
        let array = Array::Positions(vec![[0., 0.], [0., 0.25]]);
        let scan = m.music(&array, LIGHT_SPEED, 1).unwrap();
        assert!(scan.peaks.contains(&600) && scan.peaks.contains(&3000));
        assert!((scan.db[600] - scan.db[3000]).abs() < 1e-8);
        assert!(m.music(&array, LIGHT_SPEED, 2).is_err());

        // An arbitrary common complex scale on the matching row cancels.
        let array = Array::Responses {
            azimuths: vec![3., 72., 201., 350.],
            rows: vec![
                vec![2. * C::I, 2. * C::I * double(voltage)],
                vec![C::ONE, C::I],
                vec![C::ONE, -C::ONE],
                vec![C::ONE, -C::I],
            ],
        };
        let scan = m.music(&array, LIGHT_SPEED, 1).unwrap();
        assert_eq!(scan.peaks[0], 0);
        assert_eq!(scan.db[0], 120.);
        assert_eq!(scan.angle(scan.peaks[0]), 3.);
        assert_eq!(scan.nearest(359.), 0);
        assert_eq!(scan.nearest(-8.), 3);
        assert_eq!(scan.nearest(80.), 1);
        let white = covariance(&[
            vec![Complex32::ONE, Complex32::ZERO],
            vec![Complex32::ZERO, Complex32::ONE],
        ])
        .modes(2)
        .unwrap();
        assert!(white.music(&array, LIGHT_SPEED, 1).is_err());
    }

    #[test]
    fn complex_modes_reconstruct_covariance() {
        for n in 2..=8 {
            let spectra = (0..n)
                .map(|i| {
                    (0..19)
                        .map(|j| {
                            Complex32::from_polar(
                                (i + 1) as f32,
                                ((i * 17 + j * 29 + i * j * 7) as f32).cos(),
                            )
                        })
                        .collect()
                })
                .collect::<Vec<_>>();
            let m = covariance(&spectra).modes(n).unwrap();
            for i in 0..n {
                for j in 0..n {
                    let dot: C = m.vectors[i]
                        .iter()
                        .zip(&m.vectors[j])
                        .map(|(x, y)| x * y.conj())
                        .sum();
                    assert!((dot - C::from(f64::from(i == j))).norm() < 1e-11);
                    let z: C = m
                        .vectors
                        .iter()
                        .zip(&m.power)
                        .map(|(v, p)| v[i] * v[j].conj() * p)
                        .sum();
                    assert!((z - m.covariance[i][j]).norm() < 1e-11);
                }
            }
        }
    }
}
