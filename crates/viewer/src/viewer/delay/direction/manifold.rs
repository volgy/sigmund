//! Manifolds stay with the recording. Slice selection follows the current signal RF.
mod inspect;
mod npz;

use super::*;
use df::Voltage;
use std::sync::mpsc::{self, Receiver, TryRecvError};

struct Pattern {
    names: Vec<String>,
    frequencies: Vec<f64>,
    elevations: Vec<f64>,
    // Clockwise angle and original index in the file, in clockwise order.
    bearings: Vec<(f64, usize)>,
    width: usize,
    data: Vec<Voltage>,
    // JSON specifies one table valid throughout an interval.
    range: Option<(f64, f64)>,
}

impl Pattern {
    fn json(text: &str) -> anyhow::Result<Self> {
        let mut doc: serde_json::Value = serde_json::from_str(text)?;
        let low = doc["min_hz"]
            .as_f64()
            .ok_or_else(|| anyhow::anyhow!("Expected min_hz"))?;
        let high = doc["max_hz"]
            .as_f64()
            .ok_or_else(|| anyhow::anyhow!("Expected max_hz"))?;
        anyhow::ensure!(low > 0. && high >= low, "Invalid RF frequency range");
        let raw: Vec<Vec<[f64; 2]>> = serde_json::from_value(doc["responses"].take())?;
        let width = raw.len();
        anyhow::ensure!(
            (3..=36000).contains(&width),
            "Provide 3–36000 evenly spaced azimuths."
        );
        let n = raw[0].len();
        anyhow::ensure!(
            (2..=64).contains(&n)
                && raw
                    .iter()
                    .all(|r| r.len() == n && r.iter().any(|v| *v != [0., 0.])),
            "Each direction needs the same 2–64 element voltages and nonzero energy."
        );
        Ok(Self {
            names: (1..=n).map(|i| format!("E{i}")).collect(),
            range: Some((low, high)),
            frequencies: vec![],
            elevations: vec![0.],
            bearings: (0..width)
                .map(|i| (360. * i as f64 / width as f64, i))
                .collect(),
            width,
            data: raw
                .into_iter()
                .flatten()
                .map(|[re, im]| Voltage::new(re, im))
                .collect(),
        })
    }

    fn row(&self, plane: usize, i: usize) -> &[Voltage] {
        let n = self.names.len();
        let start = (plane * self.width + self.bearings[i].1) * n;
        &self.data[start..start + n]
    }
}

fn nearest(axis: &[f64], value: f64) -> usize {
    axis.iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| (*a - value).abs().total_cmp(&(*b - value).abs()))
        .map_or(0, |(i, _)| i)
}

type Loaded = anyhow::Result<(String, Pattern)>;
const MAX_FILE: u64 = 64 * 1024 * 1024;

fn decode(name: String, bytes: &[u8]) -> Loaded {
    anyhow::ensure!(bytes.len() as u64 <= MAX_FILE, "Model exceeds 64 MiB");
    let pattern = if bytes.starts_with(b"PK") {
        npz::parse(bytes)?
    } else {
        Pattern::json(std::str::from_utf8(bytes)?)?
    };
    Ok((name, pattern))
}

#[cfg(not(target_arch = "wasm32"))]
fn pick(ctx: Context, tx: mpsc::Sender<Loaded>) {
    use std::io::Read;
    let Some(path) = rfd::FileDialog::new()
        .add_filter("Antenna manifold", &["npz", "json"])
        .pick_file()
    else {
        return;
    };
    std::thread::spawn(move || {
        let result = (|| {
            let mut bytes = Vec::new();
            std::fs::File::open(&path)?
                .take(MAX_FILE + 1)
                .read_to_end(&mut bytes)?;
            decode(
                path.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                &bytes,
            )
        })();
        let _ = tx.send(result);
        ctx.request_repaint();
    });
}

#[cfg(target_arch = "wasm32")]
fn pick(ctx: Context, tx: mpsc::Sender<Loaded>) {
    use wasm_bindgen_futures::{JsFuture, spawn_local};
    spawn_local(async move {
        if let Some(file) = rfd::AsyncFileDialog::new()
            .add_filter("Antenna manifold", &["npz", "json"])
            .pick_file()
            .await
        {
            let result = async {
                anyhow::ensure!(
                    file.inner().size() <= MAX_FILE as f64,
                    "Model exceeds 64 MiB"
                );
                let buf = JsFuture::from(file.inner().array_buffer())
                    .await
                    .map_err(|_| anyhow::anyhow!("Could not read model"))?;
                decode(file.file_name(), &js_sys::Uint8Array::new(&buf).to_vec())
            }
            .await;
            let _ = tx.send(result);
        }
        drop(tx);
        ctx.request_repaint();
    });
}

#[derive(Default)]
pub(super) struct Manifold {
    pending: Option<Receiver<Loaded>>,
    model: Option<Pattern>,
    name: String,
    error: Option<String>,
    text: String,
    fixed: Option<usize>,
    elevation: usize,
    inspect: bool,
    plot: inspect::Plot,
}

impl Manifold {
    fn replace(&mut self, result: Loaded) {
        *self = Self::default();
        match result {
            Ok((name, pattern)) => {
                self.elevation = nearest(&pattern.elevations, 0.);
                self.name = name;
                self.model = Some(pattern);
            }
            Err(e) => self.error = Some(format!("Could not load manifold. {e:#}")),
        }
    }

    fn frequency(&self, p: &Pattern, hz: Option<f64>) -> usize {
        self.fixed
            .unwrap_or_else(|| nearest(&p.frequencies, hz.unwrap_or_default()))
    }

    fn plane(&self, p: &Pattern, hz: Option<f64>) -> usize {
        self.frequency(p, hz) * p.elevations.len() + self.elevation
    }

    pub(super) fn toolbar(&mut self, ui: &mut Ui, open: &mut bool) -> bool {
        let mut dirty = false;
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(result) => {
                    self.replace(result);
                    dirty = true;
                    *open = true;
                }
                Err(TryRecvError::Disconnected) => self.pending = None,
                Err(TryRecvError::Empty) => {
                    ui.spinner();
                }
            }
        }
        if ui
            .add_enabled(self.pending.is_none(), Button::new("Load…"))
            .on_hover_text("Open a generic or Alaris NPZ file, or a JSON steering model.")
            .clicked()
        {
            let (tx, rx) = mpsc::channel();
            self.pending = Some(rx);
            pick(ui.ctx().clone(), tx);
            ui.ctx().request_repaint();
        }
        if self.model.is_some()
            && ui
                .selectable_label(self.inspect && *open, "Inspect")
                .on_hover_text("Inspect element voltages and angular ambiguity.")
                .clicked()
        {
            self.inspect = !(self.inspect && *open);
            *open = true;
        }
        dirty
    }

    pub(super) fn status(&self, ui: &mut Ui, hz: Option<f64>) {
        let Some(p) = &self.model else { return };
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(ICE, &self.name);
            ui.colored_label(
                MUTED,
                format!("{} elements · {} bearings", p.names.len(), p.bearings.len()),
            );
            if let Some((lo, hi)) = p.range {
                ui.label(format!("{} – {}", units(lo, "Hz"), units(hi, "Hz")));
            } else {
                ui.colored_label(MUTED, format!("· {} frequencies", p.frequencies.len()));
                let f = p.frequencies[self.frequency(p, hz)];
                ui.label(format!(
                    "Model {} · El {}°",
                    axis_units(f, "Hz", 1.),
                    p.elevations[self.elevation]
                ));
                if let Some(hz) = hz {
                    let delta = f - hz;
                    let outside = p.frequencies.iter().all(|&v| v < hz)
                        || p.frequencies.iter().all(|&v| v > hz);
                    let color = if outside || (self.fixed.is_some() && delta != 0.) {
                        GOLD
                    } else {
                        MUTED
                    };
                    ui.colored_label(color, format!("Δ {}", units(delta, "Hz")))
                        .on_hover_text(
                            "Model frequency minus signal RF. No frequency interpolation.",
                        );
                    if outside {
                        ui.colored_label(GOLD, "Signal outside sampled frequencies.");
                    }
                }
            }
        });
    }

    pub(super) fn loaded(&self) -> bool {
        self.model.is_some()
    }

    pub(super) fn edit(&mut self, ui: &mut Ui) -> bool {
        let mut dirty = false;
        ui.collapsing("Paste JSON", |ui| {
            ScrollArea::vertical().id_salt("model_input").max_height(94.).show(ui, |ui| {
                ui.add(TextEdit::multiline(&mut self.text).desired_width(f32::INFINITY).desired_rows(3).code_editor()
                    .hint_text(r#"{"min_hz":900000000,"max_hz":930000000,"responses":[[[1,0],[0,1]], …]}"#));
            });
            if ui.add_enabled(!self.text.trim().is_empty() && self.pending.is_none(), Button::new("Load model")).clicked() {
                let result = Pattern::json(&self.text).map(|p| ("Pasted JSON".to_owned(), p));
                let text = std::mem::take(&mut self.text);
                self.replace(result);
                if self.error.is_some() { self.text = text; }
                dirty = true;
            }
        });
        if let Some(p) = &self.model
            && p.range.is_none()
        {
            ui.horizontal_wrapped(|ui| {
                ui.label("Frequency").on_hover_text(
                    "Follow the nearest sampled RF or choose a fixed model frequency.",
                );
                let mut index = self.fixed.map_or(0, |i| i + 1);
                let label = |i: usize| {
                    if i == 0 {
                        "Nearest".to_owned()
                    } else {
                        axis_units(p.frequencies[i - 1], "Hz", 1.)
                    }
                };
                if ComboBox::from_id_salt("model_rf")
                    .width(135.)
                    .show_index(ui, &mut index, p.frequencies.len() + 1, label)
                    .changed()
                {
                    self.fixed = index.checked_sub(1);
                    dirty = true;
                }
                if p.elevations.len() > 1 {
                    ui.label("Elevation")
                        .on_hover_text("Choose one elevation cut for the azimuth scan.");
                    dirty |= ComboBox::from_id_salt("model_el")
                        .width(75.)
                        .show_index(ui, &mut self.elevation, p.elevations.len(), |i| {
                            format!("{}°", p.elevations[i])
                        })
                        .changed();
                }
            });
        }
        dirty
    }

    pub(super) fn map(&self, ui: &mut Ui, ch: usize, slot: &mut usize) -> bool {
        let Some(p) = &self.model else { return false };
        let mut changed = false;
        ComboBox::from_id_salt(("element", ch))
            .width(64.)
            .selected_text(p.names.get(*slot).map_or("—", String::as_str))
            .show_ui(ui, |ui| {
                for (i, name) in p.names.iter().enumerate() {
                    changed |= ui.selectable_value(slot, i, name).changed();
                }
            });
        changed
    }

    pub(super) fn inspect(&mut self, ui: &mut Ui, hz: Option<f64>, slots: &[usize]) {
        if self.inspect
            && let Some(p) = &self.model
        {
            self.plot.show(ui, p, self.plane(p, hz), slots);
        }
    }

    pub(super) fn build(&self, slots: &[usize], hz: f64) -> Result<Array, String> {
        let p = self.model.as_ref().ok_or_else(|| {
            self.error
                .clone()
                .unwrap_or_else(|| "Load an NPZ manifold or a JSON steering model.".into())
        })?;
        if let Some((lo, hi)) = p.range
            && !(lo..=hi).contains(&hz)
        {
            return Err("Selected RF center is outside the model range.".into());
        }
        if slots.iter().any(|&i| i >= p.names.len()) {
            return Err("Check element mapping against the loaded model.".into());
        }
        let plane = self.plane(p, Some(hz));
        Ok(Array::Responses {
            azimuths: p.bearings.iter().map(|b| b.0).collect(),
            rows: (0..p.bearings.len())
                .map(|i| {
                    let row = p.row(plane, i);
                    slots.iter().map(|&j| row[j]).collect()
                })
                .collect(),
        })
    }
}

#[cfg(test)]
fn test_archive() -> anyhow::Result<Vec<u8>> {
    use npyz::{WriterBuilder, num_complex::Complex32};
    use std::io::Cursor;
    use zip::{ZipWriter, write::SimpleFileOptions};

    fn array<T: npyz::AutoSerialize>(
        zip: &mut ZipWriter<Cursor<Vec<u8>>>,
        name: &str,
        shape: &[u64],
        values: impl IntoIterator<Item = T>,
    ) -> anyhow::Result<()> {
        zip.start_file(
            format!("{name}.npy"),
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
        )?;
        let mut writer = npyz::WriteOptions::new()
            .default_dtype()
            .shape(shape)
            .writer(zip)
            .begin_nd()?;
        writer.extend(values)?;
        writer.finish()?;
        Ok(())
    }

    // The demo's five-element UCA, including a repeated endpoint and a non-horizontal cut.
    let frequencies = [912.5e6, 915.8e6, 918.2e6];
    let elevations = [30_f64, 0.];
    let mut responses = Vec::new();
    for f in frequencies {
        for el in elevations {
            let k = std::f64::consts::TAU * 0.4 * f / 915e6 * el.to_radians().cos();
            for az in -180..=180 {
                for i in 0..5 {
                    let phase = k * f64::from(az - 72 * i).to_radians().cos();
                    responses.push(Complex32::from_polar(1., phase as f32));
                }
            }
        }
    }
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    array(&mut zip, "frequencies", &[3], frequencies)?;
    array(&mut zip, "elevations", &[2], elevations)?;
    array(&mut zip, "azimuths", &[361], -180..=180)?;
    array(&mut zip, "responses", &[3, 2, 361, 5], responses)?;
    Ok(zip.finish()?.into_inner())
}

#[cfg(test)]
impl Manifold {
    pub(super) fn demo(&mut self) {
        self.replace(decode("test.npz".into(), &test_archive().unwrap()));
        self.inspect = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numpy_grids_and_frequency_selection() {
        let mut m = Manifold::default();
        m.demo();
        let p = m.model.as_ref().unwrap();
        assert_eq!(p.bearings.len(), 360);
        assert_eq!(m.elevation, 1);
        assert_eq!(m.plane(p, Some(915e6)), 3);
        assert_eq!(m.plane(p, Some(918e6)), 5);
        let Array::Responses { azimuths, rows } = m.build(&[4, 0], 915e6).unwrap() else {
            panic!()
        };
        assert_eq!(azimuths[270], 270.);
        let phase = std::f64::consts::TAU * 0.4 * 915.8 / 915.;
        assert!((rows[0][1] - Voltage::from_polar(1., phase)).norm() < 1e-6);
        m.fixed = Some(0);
        m.elevation = 0;
        let Array::Responses { rows, .. } = m.build(&[0, 1], 915e6).unwrap() else {
            panic!()
        };
        assert!((rows[0][0].arg() - phase * 912.5 / 915.8 * 30f64.to_radians().cos()).abs() < 1e-6);
        let archive = test_archive().unwrap();
        m.replace(decode("invalid".into(), &archive[..archive.len() / 2]));
        assert!(m.build(&[0, 1], 915e6).is_err());
    }

    #[test]
    fn alaris_fortran_voltages_and_named_mapping() {
        // Synthetic complex128 columns. NS = arange(8).reshape(2,4) + 1j,
        // EW = NS + 10, OMNI = NS + 20, each saved by NumPy in Fortran order.
        let p = npz::parse(include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/alaris.npz"
        )))
        .unwrap();
        assert_eq!(p.names, ["NS", "EW", "OMNI"]);
        assert_eq!(nearest(&p.frequencies, 905e6), 0);
        let m = Manifold {
            model: Some(p),
            ..Default::default()
        };
        let Array::Responses { azimuths, rows } = m.build(&[2, 0, 1], 908e6).unwrap() else {
            panic!()
        };
        assert_eq!(azimuths, [3., 72., 201., 350.]);
        assert_eq!(rows[2], [26., 6., 16.].map(|re| Voltage::new(re, 1.)));
    }

    #[test]
    fn steering_model_follows_mapping_and_rf_range() {
        let mut g = Manifold::default();
        let text = r#"{"min_hz":900000000,"max_hz":930000000,"responses":[
            [[1,0],[1,0]],[[1,0],[0,1]],[[1,0],[1,0]],[[1,0],[0,-1]]
        ]}"#;
        g.model = Some(Pattern::json(text).unwrap());
        assert!(g.build(&[0, 2], 915e6).is_err());
        assert!(g.build(&[1, 0], 890e6).is_err());
        let Array::Responses { rows, .. } = g.build(&[1, 0], 915e6).unwrap() else {
            panic!()
        };
        assert_eq!(rows[1], [Voltage::I, Voltage::ONE]);
        assert!(Pattern::json(&text.replace("[0,1]", "[0,1],[1,0]")).is_err());
        assert!(Pattern::json("{}").is_err());
    }
}
