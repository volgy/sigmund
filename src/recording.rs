//! A frame contains one complex sample per lane. Session coordinates are relative
//! to the first stored frame. Metadata indices retain their original offset.
use anyhow::{Context, Result, bail, ensure};
use rustfft::num_complex::Complex32 as C;
use sha2::{Digest, Sha256, Sha512};
use sigmf::{collection::Collection, global::ExtensionDeclaration, meta::Metadata};
use std::{
    fs::{self, File},
    os::unix::fs::FileExt,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Debug)]
pub struct Raw {
    pub datatype: String,
    pub rate: f64,
    pub center: f64,
    pub lanes: usize,
}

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
    File(File),
    Synthetic(Vec<Vec<C>>),
}
#[derive(PartialEq, Clone)]
pub struct Segment {
    pub start: u64,
    pub freq: Option<f64>,
    pub utc: Option<String>,
    pub index: u64,
}
impl Source {
    pub fn segment(&self, t: u64) -> (usize, &Segment) {
        let i = self
            .captures
            .partition_point(|c| c.start <= t)
            .saturating_sub(1);
        (i, &self.captures[i])
    }
    pub fn end(&self, i: usize) -> u64 {
        self.captures.get(i + 1).map_or(self.len, |s| s.start)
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
        let lo = first.max(self.captures[segment].start as i64);
        let hi = first
            .saturating_add(count as i64)
            .min(self.end(segment) as i64);
        if hi <= lo {
            return Ok(out);
        }
        let dest = (lo - first) as usize;
        let n = (hi - lo) as usize;
        match &self.data {
            Data::Synthetic(data) => {
                for (&lane, v) in lanes.iter().zip(&mut out) {
                    v[dest..dest + n].copy_from_slice(&data[lane][lo as usize..hi as usize]);
                }
            }
            Data::File(file) => {
                let stride = self.fmt.width * 2 * self.lanes;
                let step = (4 * 1024 * 1024 / stride).max(1);
                let mut bytes = vec![0; step.min(n) * stride];
                for base in (0..n).step_by(step) {
                    let block = &mut bytes[..step.min(n - base) * stride];
                    file.read_exact_at(block, (lo as u64 + base as u64) * stride as u64)
                        .context("Recording changed or read failed")?;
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
}

fn extensions(list: Option<&[ExtensionDeclaration]>) -> Result<()> {
    for e in list.unwrap_or_default() {
        ensure!(e.optional, "Required extension '{}' is unsupported", e.name)
    }
    Ok(())
}
fn sibling(parent: &Path, name: &str) -> Result<PathBuf> {
    ensure!(
        Path::new(name).file_name().is_some_and(|n| n == name),
        "Invalid recording basename {name}"
    );
    Ok(parent.join(name))
}
pub fn is_sigmf(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|x| x.to_str()),
        Some("sigmf-meta" | "sigmf-data" | "sigmf-collection" | "sigmf")
    )
}
fn read_metadata(p: &Path) -> Result<Vec<u8>> {
    let info = fs::metadata(p).with_context(|| format!("Cannot read {}", p.display()))?;
    ensure!(
        info.is_file() && info.len() <= 64 * 1024 * 1024,
        "Expected a metadata file up to 64 MiB"
    );
    Ok(fs::read(p)?)
}
impl Session {
    pub fn open(p: &Path, raw: Option<Raw>) -> Result<Arc<Self>> {
        let mut sources = Vec::new();
        let mut digest = Sha256::new();
        digest.update(b"sigmund-overview-v1");
        let mut files = Vec::new();
        let mut collection = None;
        match p.extension().and_then(|x| x.to_str()) {
            Some("sigmf-collection") => {
                let bytes = read_metadata(p)?;
                let col = Collection::from_slice(&bytes)?.collection;
                extensions(col.extensions.as_deref())?;
                digest.update(&bytes);
                collection = Some(String::from_utf8(bytes)?);
                for r in col.streams {
                    files.push((
                        sibling(p.parent().unwrap(), r.get_name())?
                            .with_added_extension("sigmf-meta"),
                        Some(r.get_hash().to_owned()),
                    ))
                }
                ensure!(!files.is_empty(), "Empty Collection");
            }
            Some("sigmf") => bail!("Extract the SigMF archive first"),
            Some("sigmf-data" | "sigmf-meta") => files.push((p.with_extension("sigmf-meta"), None)),
            _ => {
                ensure!(raw.is_some(), "Specify raw I/Q parameters");
                files.push((p.to_owned(), None))
            }
        }
        let mut rate = None;
        let mut channels = Vec::new();
        for (path, hash) in files {
            let (data, desc, meta) = if let Some(r) = &raw {
                digest.update(format!("{r:?}"));
                (path.clone(), r.clone(), None)
            } else {
                let bytes = read_metadata(&path)?;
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
                let r = Raw {
                    datatype: g.datatype.as_str().into(),
                    rate: g.sample_rate.context("Missing core:sample_rate")?,
                    center: 0.,
                    lanes: g.num_channels.unwrap_or(1) as usize,
                };
                (data, r, Some(m))
            };
            ensure!(
                desc.rate.is_finite() && desc.rate > 0. && desc.center.is_finite(),
                "Invalid sample rate or frequency"
            );
            ensure!(
                *rate.get_or_insert(desc.rate) == desc.rate,
                "Different sample rates cannot share a timeline"
            );
            ensure!(
                desc.lanes > 0 && desc.lanes <= 64 - channels.len(),
                "Choose between 1 and 64 channels in total"
            );
            let fmt = Format::parse(&desc.datatype)?;
            let file =
                File::open(&data).with_context(|| format!("Cannot open {}", data.display()))?;
            let info = file.metadata()?;
            ensure!(info.is_file(), "Expected a regular file");
            digest.update(format!(
                "{:?} {} {:?}",
                data.canonicalize()?,
                info.len(),
                info.modified()?
            ));
            let stride = (fmt.width * 2 * desc.lanes) as u64;
            let len = info.len() / stride;
            ensure!(
                len > 0 && info.len() % stride == 0,
                "Empty recording or truncated I/Q frame"
            );
            let offset = meta.as_ref().and_then(|m| m.global().offset).unwrap_or(0);
            offset.checked_add(len).context("Sample index overflow")?;
            let mut captures = vec![];
            if let Some(m) = &meta {
                for cap in m.captures() {
                    let start = cap
                        .sample_start
                        .checked_sub(offset)
                        .context("Capture before core:offset")?;
                    ensure!(
                        start < len && captures.last().is_none_or(|s: &Segment| s.start < start),
                        "Invalid capture boundaries"
                    );
                    captures.push(Segment {
                        start,
                        freq: cap.frequency,
                        utc: cap.datetime.clone(),
                        index: cap.global_index.unwrap_or(cap.sample_start),
                    });
                }
            }
            if captures.first().is_none_or(|s| s.start > 0) {
                captures.insert(
                    0,
                    Segment {
                        start: 0,
                        freq: raw.as_ref().map(|r| r.center),
                        utc: None,
                        index: offset,
                    },
                );
            }
            channels.extend((0..desc.lanes).map(|lane| (sources.len(), lane)));
            sources.push(Source {
                data: Data::File(file),
                fmt,
                lanes: desc.lanes,
                len,
                name: path.file_stem().unwrap().to_string_lossy().into(),
                datatype: desc.datatype,
                offset,
                captures,
                meta,
            });
        }
        let len = sources.iter().map(|s| s.len).max().unwrap();
        let warning = if sources.iter().any(|s| {
            s.captures != sources[0].captures || s.len != len || s.offset != sources[0].offset
        }) {
            "Timing or tuning differs · check alignment"
        } else if sources.len() > 1 {
            "Collection · aligned by sample"
        } else {
            ""
        };
        Ok(Arc::new(Self {
            name: p.file_name().unwrap_or_default().to_string_lossy().into(),
            sources,
            channels,
            rate: rate.unwrap(),
            len,
            key: format!("{:x}", digest.finalize()),
            warning: warning.into(),
            collection,
        }))
    }
    pub fn source(&self, ch: usize) -> &Source {
        &self.sources[self.channels[ch].0]
    }
    pub fn demo() -> Arc<Self> {
        let len = 1 << 20;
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
        let source = Source {
            data: Data::Synthetic(data),
            fmt: Format::parse("cf32_le").unwrap(),
            lanes: 8,
            len: len as u64,
            name: "Array demo".into(),
            datatype: "cf32_le".into(),
            offset: 0,
            captures: vec![Segment {
                start: 0,
                freq: Some(915e6),
                utc: None,
                index: 0,
            }],
            meta: None,
        };
        Arc::new(Self {
            name: "Array study  /  Demo".into(),
            sources: vec![source],
            channels: (0..8).map(|i| (0, i)).collect(),
            len: len as u64,
            rate: 10e6,
            key: String::new(),
            warning: String::new(),
            collection: None,
        })
    }
}
