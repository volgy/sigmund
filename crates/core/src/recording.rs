//! A frame contains one complex sample per lane. Session coordinates include
//! collection start delays and gaps. File reads use stored frame positions.
mod timeline;
use crate::storage::Input;
use anyhow::{Context, Result, bail, ensure};
use rustfft::num_complex::Complex32 as C;
use sha2::{Digest, Sha256, Sha512};
use sigmf::{collection::Collection, global::ExtensionDeclaration, meta::Metadata};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

pub const DEMO_NAME: &str = "Array Demo";

#[derive(Clone, Copy, Debug)]
pub struct Format {
    pub width: usize,
    kind: u8,
    be: bool,
}
impl Format {
    pub fn parse(s: &str) -> Result<Self> {
        let (base, end) = s.split_once('_').unwrap_or((s, ""));
        ensure!(
            matches!(
                base,
                "ci8" | "cu8" | "ci16" | "cu16" | "ci32" | "cu32" | "cf32" | "cf64"
            ),
            "Unsupported I/Q type {s}"
        );
        let width = base[2..].parse::<usize>()? / 8;
        ensure!(
            if width == 1 {
                end.is_empty()
            } else {
                matches!(end, "be" | "le")
            },
            "Invalid byte order in {s}"
        );
        Ok(Self {
            width,
            kind: base.as_bytes()[1],
            be: end == "be",
        })
    }
    fn scalar(self, x: &[u8]) -> f32 {
        let a = match self.width {
            1 => x[0] as u64,
            2 => {
                let v = u16::from_le_bytes(x[..2].try_into().unwrap());
                (if self.be { v.swap_bytes() } else { v }) as u64
            }
            4 => {
                let v = u32::from_le_bytes(x[..4].try_into().unwrap());
                (if self.be { v.swap_bytes() } else { v }) as u64
            }
            _ => {
                let v = u64::from_le_bytes(x[..8].try_into().unwrap());
                if self.be { v.swap_bytes() } else { v }
            }
        };
        let val = match self.kind {
            b'f' if self.width == 4 => f32::from_bits(a as u32),
            b'f' => f64::from_bits(a) as f32,
            _ => {
                let mid = 1u64 << (8 * self.width - 1);
                let centered = if self.kind == b'i' { a ^ mid } else { a };
                (centered as i64 - mid as i64) as f32 / mid as f32
            }
        };
        if val.is_finite() { val } else { 0. }
    }
    fn sample(self, x: &[u8]) -> C {
        C::new(self.scalar(x), self.scalar(&x[self.width..]))
    }
}

pub struct Source {
    data: Data,
    fmt: Format,
    pub lanes: usize,
    pub len: u64,
    pub name: String,
    pub datatype: String,
    pub offset: u64,
    pub captures: Vec<Segment>,
    pub meta: Option<Metadata>,
}
enum Data {
    File(Input),
    Synthetic(Vec<Vec<C>>),
}
#[derive(PartialEq, Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Segment {
    /// Half-open interval on the session timeline.
    pub start: u64,
    pub end: u64,
    /// Frame in the dataset that corresponds to `start` (excluding core:offset).
    pub stored: u64,
    pub freq: Option<f64>,
    pub utc: Option<String>,
    pub index: Option<u64>,
}
impl Segment {
    pub fn frame(&self, t: u64) -> u64 {
        self.stored + (t - self.start)
    }

    /// First capture intersecting the half-open interval, skipping gaps.
    pub fn first_in(captures: &[Self], start: u64, end: u64) -> Option<(usize, &Self)> {
        let i = captures.partition_point(|c| c.end <= start);
        captures
            .get(i)
            .filter(|c| c.start < end && start < end)
            .map(|c| (i, c))
    }

    pub fn at(captures: &[Self], t: u64) -> Option<(usize, &Self)> {
        Self::first_in(captures, t, t.saturating_add(1))
    }
}

impl Source {
    pub fn frame_size(&self) -> usize {
        self.fmt.width * 2 * self.lanes
    }

    pub fn remote(&self) -> bool {
        matches!(&self.data, Data::File(f) if f.remote())
    }

    // Warm independent FFT windows together, clipping each at its capture.
    pub(crate) fn prepare(
        &self,
        times: impl Iterator<Item = u64>,
        step: u64,
        n: usize,
    ) -> Result<()> {
        if let Data::File(file) = &self.data
            && file.remote()
        {
            let stride = self.frame_size() as u64;
            let ranges = times
                .filter_map(|t| {
                    let (_, seg) = Segment::first_in(&self.captures, t, t.saturating_add(step))?;
                    let t = t.max(seg.start);
                    let lo = t.saturating_sub(n as u64 / 2).max(seg.start);
                    let hi = (t + n as u64 / 2).min(seg.end);
                    Some(seg.frame(lo) * stride..seg.frame(hi) * stride)
                })
                .collect::<Vec<_>>();
            file.prepare(&ranges)?;
        }
        Ok(())
    }

    /// Fetch an interval once, even for interleaved recordings. Pad outside
    /// the current capture with zeros rather than joining unrelated captures.
    pub fn read(
        &self,
        first: i64,
        count: usize,
        lanes: &[usize],
        segment: usize,
    ) -> Result<Vec<Vec<C>>> {
        let mut out = vec![vec![C::default(); count]; lanes.len()];
        let cap = &self.captures[segment];
        let lo = first.max(cap.start as i64);
        let hi = first.saturating_add(count as i64).min(cap.end as i64);
        if hi <= lo {
            return Ok(out);
        }
        let dest = (lo - first) as usize;
        let n = (hi - lo) as usize;
        let lo = cap.frame(lo as u64);
        match &self.data {
            Data::Synthetic(data) => {
                for (&lane, v) in lanes.iter().zip(&mut out) {
                    v[dest..dest + n].copy_from_slice(&data[lane][lo as usize..lo as usize + n]);
                }
            }
            Data::File(file) => {
                let stride = self.fmt.width * 2 * self.lanes;
                let step = (4 * 1024 * 1024 / stride).max(1);
                let mut bytes = vec![0; step.min(n) * stride];
                for base in (0..n).step_by(step) {
                    let block = &mut bytes[..step.min(n - base) * stride];
                    file.read_exact_at(block, (lo + base as u64) * stride as u64)
                        .map_err(|e| anyhow::anyhow!("Recording read failed. {e}"))?;
                    for (&lane, v) in lanes.iter().zip(&mut out) {
                        let start = lane * self.fmt.width * 2;
                        for (dst, b) in v[dest + base..].iter_mut().zip(block.chunks_exact(stride))
                        {
                            *dst = self.fmt.sample(&b[start..]);
                        }
                    }
                }
            }
        }
        Ok(out)
    }
}
pub struct Session {
    pub name: String,
    pub sources: Vec<Source>,
    pub channels: Vec<(usize, usize)>,
    pub rate: f64,
    pub len: u64,
    pub key: String,
    pub warning: String,
    pub collection: Option<String>,
    pub group_sizes: Vec<usize>,
}

fn extensions(list: Option<&[ExtensionDeclaration]>) -> Result<()> {
    for e in list.unwrap_or_default() {
        ensure!(e.optional, "Required extension '{}' is unsupported", e.name)
    }
    Ok(())
}
fn sibling(parent: &Path, name: &str) -> Result<PathBuf> {
    ensure!(
        !name.contains(['/', '\\', ':']) && Path::new(name).file_name().is_some_and(|n| n == name),
        "Invalid recording basename {name}"
    );
    Ok(parent.join(name))
}
pub fn is_sigmf(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|x| x.to_str()),
        Some("sigmf-meta" | "sigmf-data" | "sigmf-collection")
    )
}
/// Report the companions we can identify from an incomplete browser selection.
pub fn missing_files(path: &Path, get: impl Fn(&Path) -> Option<Input>) -> Vec<String> {
    let mut missing = Vec::new();
    let mut metadata = Vec::new();
    match path.extension().and_then(|s| s.to_str()) {
        Some("sigmf-collection") => {
            if let Some(collection) = get(path)
                .and_then(|f| f.metadata_bytes().ok())
                .and_then(|b| Collection::from_slice(&b).ok())
            {
                for r in collection.collection.streams.into_iter().take(64) {
                    if let Ok(p) = sibling(Path::new(""), r.get_name()) {
                        metadata.push(p.with_added_extension("sigmf-meta"));
                    }
                }
            }
        }
        Some("sigmf-meta" | "sigmf-data") => metadata.push(path.with_extension("sigmf-meta")),
        _ => {}
    }
    for p in metadata {
        let Some(f) = get(&p) else {
            missing.push(p.display().to_string());
            continue;
        };
        if let Some(m) = f
            .metadata_bytes()
            .ok()
            .and_then(|b| Metadata::from_slice(&b).ok())
        {
            let data = m
                .global()
                .dataset
                .clone()
                .unwrap_or_else(|| p.with_extension("sigmf-data").display().to_string());
            if sibling(Path::new(""), &data).is_ok() && get(Path::new(&data)).is_none() {
                missing.push(data);
            }
        }
    }
    missing
}

enum OpenMode {
    Original,
    Temporary { require_utc: bool },
}

impl Session {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open(p: &Path) -> Result<Arc<Self>> {
        Self::resolve(p, Input::disk)
    }

    pub fn resolve(p: &Path, open: impl Fn(&Path) -> Result<Input>) -> Result<Arc<Self>> {
        Self::resolve_inputs(&[p], OpenMode::Original, open)
    }

    pub fn resolve_set(
        paths: &[String],
        require_utc: bool,
        open: impl Fn(&Path) -> Result<Input>,
    ) -> Result<Arc<Self>> {
        ensure!(
            (1..=64).contains(&paths.len()),
            "Choose between 1 and 64 inputs"
        );
        let paths: Vec<_> = paths.iter().map(Path::new).collect();
        Self::resolve_inputs(&paths, OpenMode::Temporary { require_utc }, open)
    }

    fn resolve_inputs(
        paths: &[&Path],
        mode: OpenMode,
        open: impl Fn(&Path) -> Result<Input>,
    ) -> Result<Arc<Self>> {
        let mut sources = Vec::new();
        let mut digest = Sha256::new();
        digest.update(b"sigmund-overview-v1");
        let mut files = Vec::new();
        let mut collection = None;
        let mut group_sizes = vec![0; paths.len()];
        if matches!(mode, OpenMode::Temporary { .. }) {
            digest.update(b"temporary");
        }
        for (group, &p) in paths.iter().enumerate() {
            match p.extension().and_then(|x| x.to_str()) {
                Some("sigmf-collection") => {
                    ensure!(
                        collection.is_none(),
                        "Open only one SigMF collection at a time"
                    );
                    let bytes = open(p)?.metadata_bytes()?;
                    let col = Collection::from_slice(&bytes)?.collection;
                    extensions(col.extensions.as_deref())?;
                    digest.update(&bytes);
                    collection = Some(String::from_utf8(bytes)?);
                    ensure!(!col.streams.is_empty(), "Empty Collection");
                    for r in col.streams {
                        files.push((
                            group,
                            sibling(p.parent().unwrap(), r.get_name())?
                                .with_added_extension("sigmf-meta"),
                            Some(r.get_hash().to_owned()),
                        ))
                    }
                }
                Some("sigmf") => bail!("Extract the SigMF archive first"),
                Some("sigmf-data" | "sigmf-meta") => {
                    files.push((group, p.with_extension("sigmf-meta"), None))
                }
                _ => bail!("Choose SigMF metadata, data or a collection"),
            }
            ensure!(files.len() <= 64, "Too many collection members");
        }
        let mut rate = None;
        let mut channels = Vec::new();
        let mut seen = std::collections::HashMap::new();
        for (group, path, hash) in files {
            let p = paths[group];
            if let Some(previous) = seen.insert(path.clone(), group) {
                ensure!(
                    previous == group,
                    "{} is already in the view",
                    path.display()
                );
            }
            let bytes = open(&path)?.metadata_bytes()?;
            if let Some(hash) = hash {
                ensure!(
                    format!("{:x}", Sha512::digest(&bytes)).eq_ignore_ascii_case(&hash),
                    "Metadata hash mismatch for {}",
                    path.display()
                )
            }
            digest.update(&bytes);
            let m = Metadata::from_slice(&bytes)?;
            let g = m.global();
            extensions(g.extensions.as_deref())?;
            ensure!(g.metadata_only != Some(true), "Metadata-only recording");
            ensure!(
                g.trailing_bytes.unwrap_or(0) == 0
                    && m.captures()
                        .iter()
                        .all(|c| c.header_bytes.unwrap_or(0) == 0),
                "Embedded headers or trailing bytes are unsupported"
            );
            let data = match &g.dataset {
                Some(n) => sibling(path.parent().unwrap(), n)?,
                None => path.with_extension("sigmf-data"),
            };
            if p.extension().is_some_and(|ext| ext == "sigmf-data") {
                ensure!(data == p, "Metadata references a different dataset");
            }
            let sample_rate = g.sample_rate.context("Missing core:sample_rate")?;
            ensure!(
                sample_rate.is_finite() && sample_rate > 0.,
                "Invalid sample rate"
            );
            ensure!(
                *rate.get_or_insert(sample_rate) == sample_rate,
                "Different sample rates cannot share a timeline"
            );
            let lanes = g.num_channels.unwrap_or(1) as usize;
            ensure!(
                lanes > 0 && lanes <= 64 - channels.len(),
                "Choose between 1 and 64 channels in total"
            );
            let datatype = g.datatype.as_str().to_string();
            let fmt = Format::parse(&datatype)?;
            let file = open(&data)?;
            digest.update(&file.identity);
            let stride = (fmt.width * 2 * lanes) as u64;
            let len = file.size / stride;
            ensure!(
                len > 0 && file.size % stride == 0,
                "Empty recording or truncated I/Q frame"
            );
            let offset = g.offset.unwrap_or(0);
            offset.checked_add(len).context("Sample index overflow")?;
            let mut captures = vec![];
            for cap in m.captures() {
                let start = cap
                    .sample_start
                    .checked_sub(offset)
                    .context("Capture before core:offset")?;
                ensure!(
                    start < len && captures.last().is_none_or(|s: &Segment| s.start < start),
                    "Invalid capture boundaries"
                );
                if let Some(prev) = captures.last_mut() {
                    prev.end = start;
                }
                captures.push(Segment {
                    start,
                    stored: start,
                    end: len,
                    freq: cap.frequency,
                    utc: cap.datetime.clone(),
                    index: cap.global_index,
                });
            }
            if captures.first().is_none_or(|s| s.start > 0) {
                captures.insert(
                    0,
                    Segment {
                        start: 0,
                        stored: 0,
                        end: captures.first().map_or(len, |c| c.start),
                        freq: None,
                        utc: None,
                        index: None,
                    },
                );
            }
            group_sizes[group] += lanes;
            channels.extend((0..lanes).map(|lane| (sources.len(), lane)));
            sources.push(Source {
                data: Data::File(file),
                fmt,
                lanes,
                len,
                name: path.file_stem().unwrap().to_string_lossy().into(),
                datatype,
                offset,
                captures,
                meta: Some(m),
            });
        }
        let rate = rate.unwrap();
        let warning = match mode {
            OpenMode::Original if sources.len() == 1 => String::new(),
            OpenMode::Original => timeline::align(&mut sources, rate, false)?,
            OpenMode::Temporary { require_utc } => {
                timeline::align(&mut sources, rate, require_utc)?
            }
        };
        let len = sources
            .iter()
            .map(|s| s.captures.last().unwrap().end)
            .max()
            .unwrap();
        Ok(Arc::new(Self {
            name: if paths.len() > 1 {
                format!("{} recordings", sources.len())
            } else {
                paths[0]
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into()
            },
            group_sizes,
            sources,
            channels,
            rate,
            len,
            key: format!("{:x}", digest.finalize()),
            warning,
            collection,
        }))
    }
    pub fn source(&self, ch: usize) -> &Source {
        &self.sources[self.channels[ch].0]
    }
    pub fn demo() -> Arc<Self> {
        use sigmf::{annotation::Annotation, capture::Capture, global::Global};

        let len = 1 << 20;
        let rate = 10e6;
        let center = 915e6;
        let mut rng = 173u32;
        let mut noise = || {
            rng ^= rng << 13;
            rng ^= rng >> 17;
            rng ^= rng << 5;
            rng as i32 as f32 / i32::MAX as f32
        };
        let mut data = (0..8).map(|_| Vec::with_capacity(len)).collect::<Vec<_>>();
        for i in 0..len {
            let t = i as f64 / len as f64;
            let tone = |f: f64| {
                C::from_polar(
                    1.,
                    (std::f64::consts::TAU * f).rem_euclid(std::f64::consts::TAU) as f32,
                )
            };
            let packet = (t * 12.).fract();
            let chirp = (t * 3. + 0.31).fract();
            let sweep = if chirp < 0.62 {
                tone((0.48 * chirp - 0.44) * chirp * len as f64 / 3.) * 0.13
            } else {
                C::default()
            };
            let mut pulse = C::default();
            if packet < 0.72 && (t * 69.).fract() < 0.84 {
                let f = if (t * 47.).fract() < 0.5 {
                    0.245
                } else {
                    0.205
                };
                pulse = tone(f * i as f64) * 0.16;
            }
            let carrier = tone(i as f64 * -0.075 + (t * 58.).sin() * 130.) * 0.017;
            let wide = if (t * 5.).fract() > 0.77 {
                tone(i as f64 * 0.35) * C::new(noise(), noise()) * 0.005
            } else {
                C::default()
            };
            for (ch, v) in data.iter_mut().enumerate() {
                let a = ch as f32;
                let z = sweep * C::from_polar(0.55 + 0.43 * a.cos(), a)
                    + pulse * C::from_polar(0.63 + 0.33 * a.sin(), -a)
                    + carrier
                    + wide;
                v.push(z + C::new(noise(), noise()) * (0.0012 + a * 0.0003));
            }
        }
        // Mark one example of each event, using the same fractional time
        // and frequency coordinates as the generator above.
        let frame = |t: f64| (t * len as f64).ceil() as u64;
        let event =
            |start, end| Annotation::builder(frame(start)).sample_count(frame(end) - frame(start));
        let annotations = vec![
            event(1. / 12., 1.72 / 12.)
                .frequency_range(center + 0.20 * rate, center + 0.25 * rate)
                .label("FSK packet")
                .comment("The signal switches between two tones, 2.05 and 2.45 MHz above center.")
                .build()
                .unwrap(),
            event((1. - 0.31) / 3., (1.62 - 0.31) / 3.)
                .frequency_range(center - 0.44 * rate, center + 0.16 * rate)
                .label("Up-chirp")
                .comment(
                    "The frequency rises linearly. Compare the sweep strength across channels.",
                )
                .build()
                .unwrap(),
            event(3.77 / 5., 4. / 5.)
                .label("Noise burst")
                .comment("A short burst of broadband noise reaches all eight channels together.")
                .build()
                .unwrap(),
        ];
        let mut global = Global::new("1.2.6", "cf32_le".parse().unwrap());
        global.set_sample_rate(rate);
        global.set_num_channels(data.len() as u64);
        let mut capture = Capture::new(0);
        capture.set_frequency(center);
        let source = Source {
            data: Data::Synthetic(data),
            fmt: Format::parse("cf32_le").unwrap(),
            lanes: 8,
            len: len as u64,
            name: DEMO_NAME.into(),
            datatype: "cf32_le".into(),
            offset: 0,
            captures: vec![Segment {
                start: 0,
                stored: 0,
                end: len as u64,
                freq: Some(center),
                utc: None,
                index: None,
            }],
            meta: Some(Metadata::new(global, annotations, vec![capture])),
        };
        Arc::new(Self {
            name: DEMO_NAME.into(),
            sources: vec![source],
            channels: (0..8).map(|i| (0, i)).collect(),
            len: len as u64,
            rate,
            key: String::new(),
            warning: String::new(),
            collection: None,
            group_sizes: vec![8],
        })
    }
}
