//! Only numeric arrays are accepted. Never extract ZIP paths or deserialize Python objects.
use super::{Pattern, Voltage};
use anyhow::{Context, Result, bail, ensure};
use npyz::{DType, NpyFile, NpyHeader, TypeChar, num_complex::Complex32};
use std::io::{Cursor, Read};
use zip::ZipArchive;

const MAX_VOLTAGES: usize = 8 * 1024 * 1024;

struct Archive<'a> {
    zip: ZipArchive<Cursor<&'a [u8]>>,
}

impl Archive<'_> {
    fn member(&mut self, name: &str, limit: usize) -> Result<Vec<u8>> {
        let file = self
            .zip
            .by_name(&format!("{name}.npy"))
            .with_context(|| format!("Missing array {name}"))?;
        let size = file.size();
        ensure!(size <= (limit + 4096) as u64, "{name} is too large");
        let mut bytes = Vec::new();
        file.take(size + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 == size, "Invalid size for {name}");
        Ok(bytes)
    }

    fn axis(&mut self, name: &str, max: usize) -> Result<Vec<f64>> {
        let bytes = self.member(name, max * 8)?;
        let file = numeric(&bytes).with_context(|| format!("Invalid {name}"))?;
        ensure!(
            file.shape().len() == 1 && file.len() <= max as u64,
            "Expected a vector of at most {max} entries for {name}"
        );
        let DType::Plain(t) = file.dtype() else {
            bail!("Expected numeric {name}")
        };
        macro_rules! read {
            ($ty:ty) => {
                file.data::<$ty>()?
                    .map(|n| n.map(|x| x as f64))
                    .collect::<std::io::Result<Vec<_>>>()?
            };
        }
        let values = match (t.type_char(), t.size_field()) {
            (TypeChar::Float, 8) => file.into_vec::<f64>()?,
            (TypeChar::Float, 4) => read!(f32),
            (TypeChar::Int, 8) => read!(i64),
            (TypeChar::Int, 4) => read!(i32),
            (TypeChar::Int, 2) => read!(i16),
            (TypeChar::Int, 1) => read!(i8),
            (TypeChar::Uint, 8) => read!(u64),
            (TypeChar::Uint, 4) => read!(u32),
            (TypeChar::Uint, 2) => read!(u16),
            (TypeChar::Uint, 1) => read!(u8),
            _ => bail!("Expected real numbers in {name}"),
        };
        ensure!(values.iter().all(|x| x.is_finite()), "Nonfinite {name}");
        Ok(values)
    }

    fn voltages(
        &mut self,
        name: &str,
        grid: [usize; 3],
        port: Option<usize>,
        out: &mut Vec<Voltage>,
    ) -> Result<()> {
        let [nf, ne, na] = grid;
        let bytes = self.member(name, MAX_VOLTAGES * 16)?;
        let file = numeric(&bytes).with_context(|| format!("Invalid {name}"))?;
        let shape = file.shape();
        let n = if port.is_some() {
            ensure!(
                shape == [nf as u64, na as u64],
                "Expected {name} shaped [{nf}, {na}]"
            );
            3
        } else {
            ensure!(
                shape.len() == 4
                    && shape[..3] == [nf as u64, ne as u64, na as u64]
                    && (2..=64).contains(&shape[3]),
                "Expected responses shaped [{nf}, {ne}, {na}, 2–64]"
            );
            shape[3] as usize
        };
        let count = grid
            .iter()
            .try_fold(n, |x, &y| x.checked_mul(y))
            .context("Oversized manifold")?;
        ensure!(
            count <= MAX_VOLTAGES,
            "Manifold exceeds {MAX_VOLTAGES} complex voltages"
        );
        let stride: Vec<_> = file.strides().iter().map(|&v| v as usize).collect();
        let DType::Plain(t) = file.dtype() else {
            bail!("Expected complex {name}")
        };
        let data = match (t.type_char(), t.size_field()) {
            (TypeChar::Complex, 16) => file.into_vec::<Voltage>()?,
            (TypeChar::Complex, 8) => file
                .data::<Complex32>()?
                .map(|z| z.map(|v| Voltage::new(v.re.into(), v.im.into())))
                .collect::<std::io::Result<_>>()?,
            _ => bail!("Expected complex64 or complex128 in {name}"),
        };
        // A contiguous last dimension already has the generic table's desired order.
        if port.is_none() && stride[3] == 1 {
            *out = data;
            return Ok(());
        }
        // NumPy stores MATLAB-derived arrays in column-major order in some exports.
        out.resize(count, Voltage::default());
        for f in 0..nf {
            for e in 0..ne {
                for a in 0..na {
                    let start = ((f * ne + e) * na + a) * n;
                    if let Some(p) = port {
                        out[start + p] = data[f * stride[0] + a * stride[1]];
                    } else {
                        let base = f * stride[0] + e * stride[1] + a * stride[2];
                        for i in 0..n {
                            out[start + i] = data[base + i * stride[3]];
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

// Bound the header allocation and dimension product before npyz computes strides.
fn numeric(bytes: &[u8]) -> Result<NpyFile<&[u8]>> {
    ensure!(
        bytes.len() >= 12 && bytes.starts_with(b"\x93NUMPY"),
        "Invalid NPY header"
    );
    let (start, size) = match bytes[6] {
        1 => (10, u16::from_le_bytes([bytes[8], bytes[9]]) as usize),
        2 | 3 => (12, u32::from_le_bytes(bytes[8..12].try_into()?) as usize),
        _ => bail!("Unsupported NPY version"),
    };
    ensure!(
        size <= 4096 && start + size <= bytes.len(),
        "Invalid NPY header size"
    );
    let header = std::str::from_utf8(&bytes[start..start + size])?;
    ensure!(
        header.matches('(').count() == 1
            && !header.contains(['[', '\\'])
            && header.matches('{').count() == 1,
        "Expected a simple numeric array"
    );
    let (_, dims) = header.split_once('(').context("Missing shape")?;
    let (dims, _) = dims.split_once(')').context("Invalid shape")?;
    let mut count = 1usize;
    for d in dims.trim().trim_end_matches(',').split(',') {
        let dim = d.trim().parse::<usize>()?;
        count = count.checked_mul(dim).context("Oversized dimensions")?;
        ensure!(dim > 0 && count <= MAX_VOLTAGES, "Empty or oversized array");
    }
    let mut data = bytes;
    let h = NpyHeader::from_reader(&mut data)?;
    let DType::Plain(t) = h.dtype() else {
        bail!("Expected simple numeric data")
    };
    ensure!(
        h.len() == count as u64
            && count.checked_mul(usize::try_from(t.size_field())?) == Some(data.len()),
        "Invalid NPY payload size"
    );
    Ok(NpyFile::with_header(h, data))
}

pub(super) fn parse(bytes: &[u8]) -> Result<Pattern> {
    let mut archive = Archive {
        zip: ZipArchive::new(Cursor::new(bytes))?,
    };
    let alaris = archive
        .zip
        .file_names()
        .any(|s| s == "ns_voltages_theta.npy");
    let frequencies = archive.axis(if alaris { "freqs" } else { "frequencies" }, 65536)?;
    let angles = archive.axis(if alaris { "phis" } else { "azimuths" }, 36001)?;
    let elevations = if alaris {
        vec![0.]
    } else {
        archive.axis("elevations", 1801)?
    };
    ensure!(
        frequencies.iter().all(|&v| v > 0.),
        "Expected positive frequencies in Hz"
    );
    ensure!(
        elevations.iter().all(|v| (-90.0..=90.).contains(v)),
        "Expected elevations in ±90°"
    );
    for axis in [&frequencies, &elevations] {
        let mut sorted = axis.clone();
        sorted.sort_by(f64::total_cmp);
        ensure!(
            sorted.windows(2).all(|w| w[0] != w[1]),
            "Duplicate frequency or elevation"
        );
    }
    let grid = [frequencies.len(), elevations.len(), angles.len()];
    let mut data = Vec::new();
    let names = if alaris {
        for (port, key) in [
            "ns_voltages_theta",
            "ew_voltages_theta",
            "omni_voltages_theta",
        ]
        .into_iter()
        .enumerate()
        {
            archive.voltages(key, grid, Some(port), &mut data)?;
        }
        vec!["NS".into(), "EW".into(), "OMNI".into()]
    } else {
        archive.voltages("responses", grid, None, &mut data)?;
        (1..=data.len() / grid.iter().product::<usize>())
            .map(|i| format!("E{i}"))
            .collect()
    };
    let mut p = Pattern {
        frequencies,
        elevations,
        names,
        data,
        bearings: vec![],
        width: angles.len(),
        range: None,
    };
    for (i, &a) in angles.iter().enumerate() {
        p.bearings.push((a.rem_euclid(360.), i));
    }
    p.bearings.sort_by(|a, b| a.0.total_cmp(&b.0));
    // Accept a single repeated endpoint, e.g. -180..180 or 0..360.
    if let Some(i) = p.bearings.windows(2).position(|w| w[0].0 == w[1].0) {
        let a = p.bearings[i].1;
        let b = p.bearings[i + 1].1;
        ensure!(
            a == 0 && b + 1 == angles.len() && (angles[a] - angles[b]).abs() == 360.,
            "Duplicate azimuth"
        );
        p.bearings.remove(i + 1);
    }
    ensure!(
        (3..=36000).contains(&p.bearings.len()) && p.bearings.windows(2).all(|w| w[0].0 < w[1].0),
        "Expected 3–36000 distinct bearings"
    );
    ensure!(
        p.data.chunks_exact(p.names.len()).all(|r| {
            let energy: f64 = r.iter().map(|v| v.norm_sqr()).sum();
            energy.is_finite() && energy > 0.
        }),
        "Each bearing requires finite voltages with nonzero energy"
    );
    Ok(p)
}
