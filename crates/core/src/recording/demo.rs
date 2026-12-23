//! Generated recordings use the ordinary SigMF annotation and analysis paths.
use super::{C, Session};
use rustfft::FftPlanner;
use sigmf::annotation::Annotation;
use std::{f64::consts::TAU, ops::Range, sync::Arc};

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub enum Demo {
    Signals,
    Tdoa,
    Uca,
}

impl Demo {
    pub fn name(self) -> &'static str {
        match self {
            Self::Signals => "Signal Mix / Single Channel",
            Self::Tdoa => "TDoA / Receiver Network",
            Self::Uca => "DF / Circular Array",
        }
    }

    pub(super) fn description(self) -> &'static str {
        match self {
            Self::Signals => {
                "Follow the signals from left to right. Each example has its own time interval, with receiver noise in the gaps. See Annotations for the bit pattern, sweep rates and hop timing."
            }
            Self::Tdoa => {
                "Four synchronized receivers at (0, 0), (4800, 0), (4800, 3600) and (0, 3600) m east and north. Sources A, B and C at (600, 800), (5600, 1500) and (2200, 5200) m transmit alone first, then in pairs. Use CH0 as the time reference."
            }
            Self::Uca => {
                "Five elements on a circle of radius 0.4 wavelengths at 915 MHz. CH0 is north, with CH1–4 spaced 72° clockwise. The two common noise injections bypass antenna geometry. Compare isolated emitters with the two overlaps. Fixed receiver errors affect all intervals."
            }
        }
    }

    pub fn channels(self) -> usize {
        match self {
            Self::Signals => 1,
            Self::Tdoa => 4,
            Self::Uca => 5,
        }
    }

    pub fn generate(self) -> Arc<Session> {
        let mut rng = Noise(0xace5_318b);
        let mut data: Vec<Vec<C>> = (0..self.channels())
            .map(|_| (0..100 * MS).map(|_| rng.iq() * 0.003).collect())
            .collect();
        let mut notes = Vec::new();
        match self {
            Self::Signals => signals(&mut data[0], &mut notes, &mut rng),
            Self::Tdoa => tdoa(&mut data, &mut notes, &mut rng),
            Self::Uca => uca(&mut data, &mut notes, &mut rng),
        }
        notes.sort_by_key(|a| a.sample_start);
        Session::synthetic(self, RATE, CENTER, data, notes)
    }
}

const MS: usize = 10_000;
const RATE: f64 = MS as f64 * 1000.;
const CENTER: f64 = 915e6;
const LIGHT_SPEED: f64 = 299_792_458.;

// A repeatable stream for independent receiver noise and fresh burst payloads.
struct Noise(u32);

impl Noise {
    fn sample(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as i32 as f32 / i32::MAX as f32
    }

    fn iq(&mut self) -> C {
        C::new(self.sample(), self.sample())
    }
}

fn tone(cycles: f64) -> C {
    C::from_polar(1., (TAU * cycles.fract()) as f32)
}

// Frequency bounds are baseband offsets in Hz. A missing band means full bandwidth.
fn note(
    time: Range<usize>,
    band: Option<(f64, f64)>,
    label: impl Into<String>,
    comment: impl Into<String>,
) -> Annotation {
    let mut item = Annotation::builder(time.start as u64)
        .sample_count(time.len() as u64)
        .label(label)
        .comment(comment);
    if let Some((lo, hi)) = band {
        item = item.frequency_range(CENTER + lo, CENTER + hi);
    }
    item.build().unwrap()
}

fn signals(data: &mut [C], notes: &mut Vec<Annotation>, rng: &mut Noise) {
    let bits = "1011001010";
    let dwell = 2 * MS;
    let packet = 2 * MS..2 * MS + bits.len() * dwell;
    let mut phase = 0.;
    for (bit, symbol) in bits.bytes().zip(data[packet.clone()].chunks_mut(dwell)) {
        let hz = if bit == b'1' { 2.95e6 } else { 1.65e6 };
        for v in symbol {
            *v += tone(phase) * 0.12;
            phase += hz / RATE;
        }
    }
    notes.push(note(
        packet,
        Some((1.59e6, 3.01e6)),
        "2-FSK",
        format!("Read one bit every 2 ms. Low tone = 0, high tone = 1. Consecutive equal bits form a longer line. Payload {bits}."),
    ));

    for (time, from, to, label) in [
        (25 * MS..40 * MS, -4.1e6, 4.1e6, "Up-chirp"),
        (86 * MS..98 * MS, 3.6e6, -3.6e6, "Down-chirp"),
    ] {
        let slope = (to - from) / time.len() as f64;
        for (i, v) in data[time.clone()].iter_mut().enumerate() {
            let t = i as f64;
            *v += tone((from + 0.5 * slope * t) * t / RATE) * 0.11;
        }
        let comment = format!(
            "Linear sweep from {:+.1} to {:+.1} MHz relative to center. The slope is {:+.1} kHz/ms.",
            from / 1e6,
            to / 1e6,
            slope * MS as f64 / 1e3
        );
        notes.push(note(
            time,
            Some((from.min(to), from.max(to))),
            label,
            comment,
        ));
    }

    // Smooth each sign change over half a symbol to reduce spectral sidelobes.
    let time = 43 * MS..57 * MS;
    let hz = -1.6e6;
    let period = 16;
    let baud = RATE / period as f64;
    let mut previous = 0.;
    for (symbol, chunk) in data[time.clone()].chunks_mut(period).enumerate() {
        let sign = rng.sample().signum();
        for (i, v) in chunk.iter_mut().enumerate() {
            let t = (i as f64 / (period / 2) as f64).min(1.);
            let weight = (0.5 - 0.5 * (TAU * 0.5 * t).cos()) as f32;
            let amplitude = previous + weight * (sign - previous);
            *v += tone((symbol * period + i) as f64 * hz / RATE) * (amplitude * 0.09);
        }
        previous = sign;
    }
    notes.push(note(time, Some((hz - baud, hz + baud)), "BPSK",
        "625 kBd with smoothed transitions. Tune to the carrier at −1.6 MHz and zoom in on the phase trace to see 180° reversals."));

    for (hop, mhz) in [3.7, -0.8, 1.5, -3.9, 0.4, 3.1].into_iter().enumerate() {
        let start = (60 + 4 * hop) * MS;
        let time = start..start + 3 * MS;
        let hz = mhz * 1e6;
        for (i, v) in data[time.clone()].iter_mut().enumerate() {
            *v += tone(i as f64 * hz / RATE) * 0.075;
        }
        let comment = format!(
            "Hop at {mhz:+.1} MHz offset. The transmitter dwells for 3 ms, then pauses for 1 ms."
        );
        notes.push(note(
            time,
            Some((hz - 60e3, hz + 60e3)),
            format!("Hop {}", hop + 1),
            comment,
        ));
    }
}

// The complex response at baseband f is exp(j 2π (turns - f * samples / RATE)).
// Keeping carrier rotation separate from envelope delay also models baseband skew.
#[derive(Clone, Copy)]
struct Path {
    samples: f64,
    turns: f64,
}

impl Path {
    fn arrival(seconds: f64) -> Self {
        Self {
            samples: seconds * RATE,
            turns: -CENTER * seconds,
        }
    }
}

// Each occupied bin carries an independent complex coefficient. Apply each
// channel's fractional delay to the same realization before the inverse FFT.
// A delayed gate with silent margins prevents the periodic extension from wrapping.
fn burst(
    data: &mut [Vec<C>],
    time: Range<usize>,
    band: (f64, f64),
    paths: &[Path],
    rng: &mut Noise,
    planner: &mut FftPlanner<f32>,
) {
    let len = time.len();
    let bin = |hz: f64| (hz * len as f64 / RATE).round() as isize;
    let bins = bin(band.0)..bin(band.1);
    let gain = 0.15 / (bins.len() as f32).sqrt();
    let spectrum: Vec<_> = bins.map(|k| (k, rng.iq() * gain)).collect();
    let inverse = planner.plan_fft_inverse(len);
    let mut block = vec![C::default(); len];
    for (channel, path) in data.iter_mut().zip(paths) {
        block.fill(C::default());
        for &(k, z) in &spectrum {
            let index = k.rem_euclid(len as isize) as usize;
            block[index] = z * tone(path.turns - k as f64 * path.samples / len as f64);
        }
        inverse.process(&mut block);
        for (i, (v, &signal)) in channel[time.clone()].iter_mut().zip(&block).enumerate() {
            let t = i as f64 - path.samples;
            let edge = t.min(len as f64 - t);
            *v += signal * ((edge - 256.) / 256.).clamp(0., 1.) as f32;
        }
    }
}

// Start with individual sources, then overlap A and B on separate bands.
// Finally C retunes to B's band. Generate each complete waveform only once
// so both signals continue uninterrupted through the shared interval.
struct Schedule {
    solo: [Range<usize>; 3],
    separate: [Range<usize>; 2],
    shared: [Range<usize>; 2],
}

impl Schedule {
    fn render(
        self,
        notes: &mut Vec<Annotation>,
        bands: [(f64, f64); 3],
        collision_hint: &str,
        mut transmit: impl FnMut(usize, Range<usize>, (f64, f64)) -> (String, String),
    ) {
        let frames = |ms: Range<usize>| ms.start * MS..ms.end * MS;
        for (source, ms) in self.solo.into_iter().enumerate() {
            let time = frames(ms);
            let band = bands[source];
            let (label, comment) = transmit(source, time.clone(), band);
            notes.push(note(time, Some(band), label, comment));
        }
        let overlap = format!(
            "A and B overlap at {}–{} ms. Select just this frequency band.",
            self.separate[1].start, self.separate[0].end
        );
        for (source, ms) in self.separate.into_iter().enumerate() {
            let time = frames(ms);
            let band = bands[source];
            let (label, comment) = transmit(source, time.clone(), band);
            notes.push(note(
                time,
                Some(band),
                label,
                format!("{overlap} {comment}"),
            ));
        }
        let [b, c] = self.shared.map(frames);
        let band = bands[1];
        let (b_label, b_comment) = transmit(1, b.clone(), band);
        let (c_label, c_comment) = transmit(2, c.clone(), band);
        notes.push(note(b.start..c.start, Some(band), b_label, b_comment));
        let comment = format!(
            "B and C share this band at {}–{} ms. {collision_hint}",
            c.start / MS,
            b.end / MS
        );
        notes.push(note(c.start..b.end, Some(band), "B + C", comment));
        notes.push(note(
            b.end..c.end,
            Some(band),
            c_label,
            format!("C is now on B’s frequency. {c_comment}"),
        ));
    }
}

fn tdoa(data: &mut [Vec<C>], notes: &mut Vec<Annotation>, rng: &mut Noise) {
    // East and north in meters. Synchronized receivers, one direct path per source.
    let stations = [(0., 0.), (4800., 0.), (4800., 3600.), (0., 3600.)];
    let sources = [("A", 600., 800.), ("B", 5600., 1500.), ("C", 2200., 5200.)];
    let bands = [(-4.2e6, -1.4e6), (0.6e6, 4.2e6), (-1.6e6, 0.8e6)];
    let schedule = Schedule {
        solo: [2..12, 16..31, 35..42],
        separate: [47..60, 54..65],
        shared: [73..89, 84..97],
    };
    let mut planner = FftPlanner::new();
    let hint = "In TDoA, compare the two correlation peaks with the bursts on either side.";
    schedule.render(notes, bands, hint, |id, time, band| {
        let (name, x, y) = sources[id];
        let ranges = stations.map(|(east, north)| f64::hypot(x - east, y - north));
        let paths = ranges.map(|r| Path::arrival((r - ranges[0]) / LIGHT_SPEED));
        burst(data, time, band, &paths, rng, &mut planner);
        let comment = format!(
            "In TDoA with CH0 as reference, expect {:+.2}, {:+.2}, {:+.2} samples on CH1, CH2, CH3.",
            paths[1].samples, paths[2].samples, paths[3].samples
        );
        (format!("Source {name}"), comment)
    });
}

// Receiver delay (samples), phase (degrees) and gain (dB) relative to CH0.
const RECEIVERS: [(f64, f64, f64); 5] = [
    (0., 0., 0.),
    (1.25, 32., 0.35),
    (-0.625, -48., -0.60),
    (2.5, 105., 0.80),
    (-1.75, -76., -0.25),
];

fn uca(data: &mut [Vec<C>], notes: &mut Vec<Annotation>, rng: &mut Noise) {
    let mut planner = FftPlanner::new();
    let errors = RECEIVERS.map(|(samples, degrees, _)| Path {
        samples,
        turns: degrees / 360.,
    });
    let mut calibration = String::from(
        "Shared noise bypasses the antennas. Select the full band in Calibration with CH0 as reference, then choose Establish calibration. To measure residuals, select the second injection and choose Corrected IQ.",
    );
    for (ch, (lag, degrees, gain_db)) in RECEIVERS.iter().enumerate().skip(1) {
        calibration.push_str(&format!(
            "\nCH{ch}    {lag:+} samples    {degrees:+}°    {gain_db:+.2} dB"
        ));
    }
    for time in [2 * MS..14 * MS, 84 * MS..96 * MS] {
        burst(
            data,
            time.clone(),
            (-RATE / 2., RATE / 2.),
            &errors,
            rng,
            &mut planner,
        );
        notes.push(note(time, None, "Calibration", &calibration));
    }
    // Horizontal plane waves. CH0 is north, elements and bearings run clockwise.
    // A sensor closer to the source receives the wave earlier (negative delay).
    let radius = 0.4 * LIGHT_SPEED / CENTER;
    let sources = [("A", 25.), ("B", 145.), ("C", 270.)];
    let bands = [(-2.56e6, -2.44e6), (0.71e6, 0.89e6), (3.16e6, 3.24e6)];
    let schedule = Schedule {
        solo: [16..24, 28..34, 35..40],
        separate: [43..55, 50..58],
        shared: [63..77, 71..82],
    };
    let hint = "After calibration, select the overlap in DF / Array → MUSIC. Set Sources to 2 to separate the 145° and 270° arrivals.";
    schedule.render(notes, bands, hint, |id, time, band| {
        let (name, bearing) = sources[id];
        let hz = (band.0 + band.1) * 0.5;
        let az = f64::to_radians(bearing);
        let mut paths = errors;
        for (ch, path) in paths.iter_mut().enumerate() {
            let angle = TAU * ch as f64 / errors.len() as f64;
            let geometry = Path::arrival(radius * (az.cos() - (az - angle).cos()) / LIGHT_SPEED);
            path.samples += geometry.samples;
            path.turns += geometry.turns;
        }
        burst(data, time, band, &paths, rng, &mut planner);
        // Predict the narrowband phases at the emitter center, before calibration.
        let degrees = paths.map(|path| {
            let turns = path.turns - hz * path.samples / RATE;
            (360. * turns + 180.).rem_euclid(360.) - 180.
        });
        let comment = format!(
            "Emitter {name} at {bearing}° clockwise from north. With CH0 as reference and Apply calibration off, DF / Array → Phasors should show about {:+.0}°, {:+.0}°, {:+.0}°, {:+.0}° for CH1–4, including receiver errors.",
            degrees[1], degrees[2], degrees[3], degrees[4]
        );
        (format!("{name} · {bearing}°"), comment)
    });
    // Scale the entire channel, including receiver noise, to preserve its SNR.
    for (channel, (_, _, gain_db)) in data.iter_mut().zip(RECEIVERS).skip(1) {
        let amplitude = 10_f64.powf(gain_db / 20.) as f32;
        for sample in channel {
            *sample *= amplitude;
        }
    }
}
