//! Selection bounds and clipboard output use the shared recording timeline.
use super::*;

// Only captures overlapping [start, end) determine the RF reference.
pub(super) fn channel_center(channel: &Channel, start: u64, end: u64) -> Result<f64, &'static str> {
    let caps = &channel.captures;
    let (i, first) =
        sigmund_core::recording::Segment::first_in(caps, start, end).ok_or("No samples")?;
    if caps[i + 1..]
        .iter()
        .take_while(|c| c.start < end)
        .any(|c| c.freq != first.freq)
    {
        return Err("Varies");
    }
    first.freq.filter(|f| f.is_finite()).ok_or("Unknown")
}

pub(super) fn clipboard_text(info: &Recording, [a, b]: [Mark; 2]) -> String {
    let (start, end) = sample_interval([a, b]);
    let time = |t: u64| axis_units(t as f64 / info.rate, "s", (1. / info.rate).min(1e-9));
    let hz = |f| axis_units(f, "Hz", 0.001);
    let low = a.freq.min(b.freq) * info.rate;
    let high = a.freq.max(b.freq) * info.rate;
    let mut text = format!(
        "Sample rate  {}\nTime         {} to {}",
        axis_units(info.rate, "S/s", 0.001),
        time(start),
        time(end)
    );
    if full_time([a, b], info.len) {
        text.push_str(" (entire recording)");
    }

    let mut rows =
        vec![["Channel", "Center", "Freq start", "Freq stop", "Recording"].map(String::from)];
    let mut show_offsets = full_band([a, b]);
    let mut has_absolute = false;
    // Interleaved lanes share the same capture history and frequency bounds.
    let mut first = 0;
    for lanes in info.channels.chunk_by(|x, y| {
        (info.is_demo() || x.recording_stem() == y.recording_stem()) && x.captures == y.captures
    }) {
        let channel = &lanes[0];
        let (mut label, name) = if info.is_demo() {
            (format!("CH{first}"), info.name.as_str())
        } else {
            (format!("CH {:02}", first + 1), channel.recording_stem())
        };
        first += lanes.len();
        if lanes.len() > 1 {
            label.push_str(&if info.is_demo() {
                format!("–{}", first - 1)
            } else {
                format!("–{first:02}")
            });
        }

        let (center, from, to) = match channel_center(channel, start, end) {
            Ok(f) => {
                has_absolute = true;
                (hz(f), hz(f + low), hz(f + high))
            }
            Err(reason) => {
                show_offsets = true;
                (reason.into(), "—".into(), "—".into())
            }
        };
        rows.push([
            label,
            center,
            from,
            to,
            name.replace(['\n', '\r', '\t'], " "),
        ]);
    }
    if show_offsets {
        text.push_str(&format!("\nOffsets      {} to {}", hz(low), hz(high)));
        if full_band([a, b]) {
            text.push_str(" (full band)");
        }
    }

    // Keep long recording names in the last column so they never widen the table.
    let [ch, cf, lo, hi] =
        std::array::from_fn(|i| rows.iter().map(|row| row[i].chars().count()).max().unwrap());
    text.push('\n');
    for [label, center, from, to, name] in rows {
        text.push_str(&format!("\n{label:ch$}  {center:cf$}  "));
        if has_absolute {
            text.push_str(&format!("{from:lo$}  {to:hi$}  "));
        }
        text.push_str(&name);
    }
    text
}

#[derive(Clone, Copy, PartialEq)]
struct Unit(&'static str, i32);

const TIME: [Unit; 4] = [Unit("s", 0), Unit("ms", -3), Unit("µs", -6), Unit("ns", -9)];
const FREQUENCY: [Unit; 4] = [
    Unit("Hz", 0),
    Unit("kHz", 3),
    Unit("MHz", 6),
    Unit("GHz", 9),
];

impl Unit {
    // Shift the decimal representation so 1.001 s displays as 1001 ms.
    fn scale(value: f64, exponent: i32) -> f64 {
        if exponent == 0 || !value.is_finite() {
            return value;
        }
        format!("{value}e{exponent}")
            .parse()
            .expect("decimal with SI exponent")
    }

    fn format(self, value: f64) -> String {
        Self::scale(value, -self.1).to_string()
    }

    fn readout(self, value: f64) -> String {
        let scaled = Self::scale(value, -self.1);
        let precision = (7. - scaled.log10().floor()).clamp(1., 15.) as usize;
        let text = format!("{scaled:.precision$}");
        format!(
            "{} {}",
            text.trim_end_matches('0').trim_end_matches('.'),
            self.0
        )
    }

    fn parse(self, text: &str) -> Option<f64> {
        let value = Self::scale(text.trim().parse().ok()?, self.1);
        value.is_finite().then_some(value)
    }
}

struct Bounds {
    full: bool,
    limits: [f64; 2],
    unit: Unit,
    origin: Option<f64>,
    // Base values stay in seconds or Hz relative to the capture center.
    base: [Option<f64>; 2],
    text: [String; 2],
}

impl Bounds {
    fn new(
        full: bool,
        limits: [f64; 2],
        unit: Unit,
        values: [f64; 2],
        origin: Option<f64>,
    ) -> Self {
        Self {
            full,
            limits,
            unit,
            origin,
            base: values.map(Some),
            text: values.map(|v| unit.format(v + origin.unwrap_or_default())),
        }
    }

    fn displayed_limits(&self) -> [String; 2] {
        self.limits
            .map(|v| self.unit.format(v + self.origin.unwrap_or_default()))
    }

    fn set_unit(&mut self, unit: Unit) {
        self.unit = unit;
        for (text, value) in self.text.iter_mut().zip(self.base) {
            if let Some(value) = value {
                *text = self.unit.format(value + self.origin.unwrap_or_default());
            }
        }
    }

    fn update(&mut self, i: usize) {
        self.base[i] = self
            .unit
            .parse(&self.text[i])
            .map(|v| v - self.origin.unwrap_or_default());
    }

    fn values(&self) -> Option<[f64; 2]> {
        if self.full {
            return Some(self.limits);
        }
        let [a, b] = self.base;
        let (a, b) = (a?, b?);
        (self.limits[0] <= a && a < b && b <= self.limits[1]).then_some([a, b])
    }

    fn header(&mut self, ui: &mut Ui, title: &str, full: &str, units: &[Unit]) {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(title).strong().color(ICE));
            ComboBox::from_id_salt(title)
                .width(76.)
                .selected_text(self.unit.0)
                .show_ui(ui, |ui| {
                    for &unit in units {
                        if ui.selectable_label(self.unit == unit, unit.0).clicked() {
                            self.set_unit(unit);
                        }
                    }
                });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.checkbox(&mut self.full, full);
            });
        });
    }

    fn fields(&mut self, ui: &mut Ui, labels: [&str; 2]) -> bool {
        let mut submitted = false;
        // Show the full limits while retaining any narrower draft.
        let mut limits = self.full.then(|| self.displayed_limits());
        ui.add_enabled_ui(!self.full, |ui| {
            ui.columns(2, |cols| {
                for (i, col) in cols.iter_mut().enumerate() {
                    let label = col.label(format!("{} ({})", labels[i], self.unit.0));
                    let text = &mut limits.as_mut().unwrap_or(&mut self.text)[i];
                    let field = col
                        .add(
                            TextEdit::singleline(text)
                                .font(TextStyle::Monospace)
                                .desired_width(f32::INFINITY)
                                .margin(Margin::symmetric(8, 7)),
                        )
                        .labelled_by(label.id);
                    if field.changed() {
                        self.update(i);
                    }
                    submitted |= field.lost_focus() && col.input(|i| i.key_pressed(Key::Enter));
                }
            });
        });
        submitted
    }
}

pub(super) struct Editor {
    original: [Mark; 2],
    time: Bounds,
    frequency: Bounds,
}

impl Editor {
    pub(super) fn new([a, b]: [Mark; 2], info: &Recording, center: Option<f64>) -> Self {
        let (start, end) = sample_interval([a, b]);
        let rate = info.rate;
        Self {
            original: [a, b],
            time: Bounds::new(
                full_time([a, b], info.len),
                [0., info.len as f64 / rate],
                TIME[0],
                [start, end].map(|t| t as f64 / rate),
                None,
            ),
            frequency: Bounds::new(
                full_band([a, b]),
                [-rate / 2., rate / 2.],
                FREQUENCY[0],
                [a.freq.min(b.freq), a.freq.max(b.freq)].map(|f| f * rate),
                center,
            ),
        }
    }

    fn time_range(&self, info: &Recording) -> Result<[f64; 2], String> {
        let rate = info.rate;
        let seconds = self.time.values().ok_or_else(|| {
            format!(
                "Enter increasing times between 0 and {} {}.",
                self.time.unit.format(self.time.limits[1]),
                self.time.unit.0
            )
        })?;
        let times = if self.time.full {
            [0., info.len as f64]
        } else {
            seconds.map(|t| (t * rate).round())
        };
        if times[0] >= times[1] {
            return Err("Select at least one sample.".into());
        }
        Ok(times)
    }

    fn marks(&self, info: &Recording) -> Result<[Mark; 2], String> {
        let rate = info.rate;
        let [a, b] = self.original;
        let mut times = self.time_range(info)?;
        let mut offsets = self.frequency.values().ok_or_else(|| {
            let f = &self.frequency;
            let [low, high] = f.displayed_limits();
            format!(
                "Enter increasing frequencies between {low} and {high} {}.",
                f.unit.0
            )
        })?;
        // A and B can run in opposite directions on the two axes.
        let (start, end) = sample_interval(self.original);
        let mut original_times = [start as f64, end as f64];
        if a.time > b.time {
            times.reverse();
            original_times.reverse();
        }
        if a.freq > b.freq {
            offsets.reverse();
        }
        let mut marks = self.original;
        for (i, mark) in marks.iter_mut().enumerate() {
            // Preserve untouched edges, including fractional positions from a drag.
            if self.time.full || times[i] != original_times[i] {
                mark.time = times[i];
            }
            if offsets[i] != mark.freq * rate {
                mark.freq = offsets[i] / rate;
            }
        }
        if marks[0].freq == marks[1].freq {
            return Err("Choose a wider frequency interval.".into());
        }
        Ok(marks)
    }

    fn form(&mut self, ui: &mut Ui, info: &Recording) -> Option<[Mark; 2]> {
        ui.set_width((ui.ctx().content_rect().width() - 64.).clamp(240., 430.));
        ui.heading(RichText::new("Edit selection").strong().color(PAPER));
        ui.separator();
        self.time.header(ui, "Time", "Entire recording", &TIME);
        let mut enter = self.time.fields(ui, ["Start", "End"]);
        ui.add_space(8.);
        let title = if self.frequency.origin.is_some() {
            "Absolute frequency"
        } else {
            "Frequency offsets"
        };
        self.frequency
            .header(ui, title, "Full bandwidth", &FREQUENCY);
        enter |= self.frequency.fields(ui, ["Low", "High"]);
        ui.add_space(6.);
        let result = self.marks(info);
        match result {
            Ok([a, b]) => {
                let (start, end) = sample_interval([a, b]);
                let duration = self.time.unit.readout((end - start) as f64 / info.rate);
                let bandwidth = self
                    .frequency
                    .unit
                    .readout((a.freq - b.freq).abs() * info.rate);
                ui.colored_label(
                    MUTED,
                    format!(
                        "{duration}   ·   {} samples   ·   {bandwidth}",
                        sample_count(end - start)
                    ),
                );
            }
            Err(ref message) => {
                ui.colored_label(GOLD, message);
            }
        }
        ui.separator();
        let apply = ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let button = Button::new(RichText::new("Apply").strong().color(DARK))
                .min_size(vec2(88., 32.))
                .fill(GOLD);
            let apply = ui.add_enabled(result.is_ok(), button);
            if ui.button("Cancel").clicked() {
                ui.close();
            }
            apply.clicked()
        });
        result.ok().filter(|_| apply.inner || enter)
    }
}

impl Scope {
    pub(super) fn edit_selection(&mut self, ctx: &Context) {
        let Some(editor) = &mut self.selection_editor else {
            return;
        };
        let modal = Modal::new(Id::new("selection_editor"))
            .frame(Frame::window(&ctx.global_style()).inner_margin(20))
            .show(ctx, |ui| editor.form(ui, &self.info));
        if modal.should_close() {
            self.selection_editor = None;
        } else if let Some(marks) = modal.inner {
            self.selection = Some(marks);
            self.tuned &= self.band().is_some();
            self.selection_editor = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn type_values(bounds: &mut Bounds, pair: [&str; 2]) {
        bounds.text = pair.map(str::to_owned);
        bounds.update(0);
        bounds.update(1);
    }

    #[test]
    fn changing_units_keeps_the_selection_and_converts_drafts() {
        let info = recording();
        let a = Mark {
            time: 0.,
            freq: -0.123456789,
        };
        let b = Mark {
            time: 1001.,
            freq: 0.25,
        };
        let mut edit = Editor::new([a, b], &info, None);
        for (i, end) in ["1.001", "1001", "1001000", "1001000000"]
            .iter()
            .enumerate()
        {
            edit.time.set_unit(TIME[i]);
            edit.frequency.set_unit(FREQUENCY[i]);
            assert_eq!(edit.time.text[1], *end);
            let [x, y] = edit.marks(&info).unwrap();
            assert_eq!(
                (x.time, x.freq, y.time, y.freq),
                (a.time, a.freq, b.time, b.freq)
            );
        }
        type_values(&mut edit.time, ["250000000", "500000000"]);
        type_values(&mut edit.frequency, ["-0.0000001", "0.0000002"]);
        edit.time.set_unit(TIME[1]);
        edit.frequency.set_unit(FREQUENCY[1]);
        assert_eq!(edit.time.text, ["250", "500"]);
        assert_eq!(edit.frequency.text, ["-0.1", "0.2"]);
        assert_eq!(edit.time.unit.readout(0.25), "250 ms");
        assert_eq!(edit.frequency.unit.readout(300.), "0.3 kHz");
        let [x, y] = edit.marks(&info).unwrap();
        assert_eq!((x.time, x.freq, y.time, y.freq), (250., -0.1, 500., 0.2));
    }

    fn recording() -> Recording {
        Recording {
            rate: 1000.,
            len: 2000,
            s3: false,
            name: String::new(),
            key: String::new(),
            channels: vec![],
            warning: String::new(),
        }
    }

    #[test]
    fn clipboard_groups_lanes_and_uses_the_selected_captures() {
        let mut info = recording();
        info.key = "test".into();
        info.rate = 8e6;
        info.len = 16_000;
        let capture = |start, end, freq| sigmund_core::recording::Segment {
            start,
            end,
            freq,
            stored: start,
            utc: None,
            index: None,
        };
        let lane = Channel {
            name: "East / 1".into(),
            datatype: "ci8".into(),
            frame_size: 4,
            offset: 0,
            len: info.len,
            captures: vec![
                capture(0, 4000, Some(800e6)),
                capture(4000, 12000, Some(900e6)),
                capture(12000, 16000, Some(800e6)),
            ],
        };
        info.channels = vec![
            lane.clone(),
            Channel {
                name: "East / 2".into(),
                ..lane.clone()
            },
            Channel {
                name: "West".into(),
                captures: vec![capture(0, info.len, Some(915e6))],
                ..lane
            },
        ];
        let marks = [
            Mark {
                time: 11999.8,
                freq: 0.25,
            },
            Mark {
                time: 4000.2,
                freq: -0.125,
            },
        ];
        assert_eq!(
            clipboard_text(&info, marks),
            "Sample rate  8 MS/s
Time         500 µs to 1.5 ms

Channel   Center   Freq start  Freq stop  Recording
CH 01–02  900 MHz  899 MHz     902 MHz    East
CH 03     915 MHz  914 MHz     917 MHz    West"
        );

        info.channels[2].captures[0].freq = None;
        let full = [
            Mark {
                time: 0.,
                freq: -0.5,
            },
            Mark {
                time: 16000.,
                freq: 0.5,
            },
        ];
        assert_eq!(
            clipboard_text(&info, full),
            "Sample rate  8 MS/s
Time         0 s to 2 ms (entire recording)
Offsets      -4 MHz to 4 MHz (full band)

Channel   Center   Recording
CH 01–02  Varies   East
CH 03     Unknown  West"
        );
        info.channels[2].captures[0].start = 12000;
        assert_eq!(
            clipboard_text(&info, marks),
            "Sample rate  8 MS/s
Time         500 µs to 1.5 ms
Offsets      -1 MHz to 2 MHz

Channel   Center      Freq start  Freq stop  Recording
CH 01–02  900 MHz     899 MHz     902 MHz    East
CH 03     No samples  —           —          West"
        );

        info.channels[2].name = "West\tantenna\nrecording".into();
        info.channels[2].captures[0].start = 0;
        info.channels[2].captures[0].freq = Some(1_234_567_890.);
        let text = clipboard_text(&info, marks);
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 6);
        assert!(lines[5].contains("1.23356789 GHz"));
        let column = |line: &str, name: &str| line.strip_suffix(name).unwrap().chars().count();
        assert_eq!(
            column(lines[4], "East"),
            column(lines[5], "West antenna recording")
        );
    }

    #[test]
    fn absolute_bounds_convert_to_offsets_without_moving_untouched_edges() {
        let mut info = recording();
        info.rate = 8e6;
        let marks = [
            Mark {
                time: 0.,
                freq: 0.25,
            },
            Mark {
                time: 2000.,
                freq: -0.125,
            },
        ];
        let mut edit = Editor::new(marks, &info, Some(915e6));
        edit.frequency.set_unit(FREQUENCY[2]);
        assert_eq!(edit.frequency.text, ["914", "917"]);
        assert_eq!(edit.frequency.displayed_limits(), ["911", "919"]);
        type_values(&mut edit.frequency, ["914.25", "917"]);
        let [a, b] = edit.marks(&info).unwrap();
        assert_eq!((a.freq, b.freq), (0.25, -0.09375));
        edit.frequency.set_unit(FREQUENCY[3]);
        assert_eq!(edit.frequency.text, ["0.91425", "0.917"]);
        type_values(&mut edit.frequency, ["0.910", "0.917"]);
        assert!(edit.marks(&info).is_err());
        edit.frequency.full = true;
        assert!(full_band(edit.marks(&info).unwrap()));
    }

    #[test]
    fn edits_preserve_marker_order_and_untouched_edges() {
        let info = recording();
        let a = Mark {
            time: 840.25,
            freq: -0.125,
        };
        let b = Mark {
            time: 205.75,
            freq: 0.23,
        };
        let mut edit = Editor::new([a, b], &info, None);
        assert_eq!(edit.time.text, ["0.205", "0.841"]);
        type_values(&mut edit.time, ["0.3006", "0.841"]);
        type_values(&mut edit.frequency, ["-125", "400"]);
        let [first, second] = edit.marks(&info).unwrap();
        assert_eq!((first.time, first.freq), (a.time, a.freq));
        assert_eq!((second.time, second.freq), (301., 0.4));
    }

    #[test]
    fn open_axes_ignore_drafts_and_can_be_bounded_again() {
        let info = recording();
        let mut edit = Editor::new(
            [
                Mark {
                    time: 0.,
                    freq: 0.25,
                },
                Mark {
                    time: 2000.,
                    freq: -0.125,
                },
            ],
            &info,
            None,
        );
        assert!(edit.time.full && !edit.frequency.full);
        edit.time.full = false;
        type_values(&mut edit.time, ["0.2", "1.5"]);
        type_values(&mut edit.frequency, ["", "250"]);
        edit.frequency.full = true;
        let ab = edit.marks(&info).unwrap();
        assert_eq!(sample_interval(ab), (200, 1500));
        assert_eq!([ab[0].freq, ab[1].freq], [0.5, -0.5]);
        let mut edit = Editor::new(ab, &info, None);
        assert!(!edit.time.full && edit.frequency.full);
        edit.time.full = true;
        assert!(full_time(edit.marks(&info).unwrap(), info.len));
        edit.frequency.full = false;
        type_values(&mut edit.frequency, ["-200", "100"]);
        let [a, b] = edit.marks(&info).unwrap();
        assert_eq!((a.freq, b.freq), (0.1, -0.2));
    }

    #[test]
    fn rejects_invalid_and_empty_intervals() {
        let info = recording();
        let mut edit = Editor::new(
            [
                Mark::default(),
                Mark {
                    time: 1000.,
                    freq: 0.2,
                },
            ],
            &info,
            None,
        );
        for pair in [
            ["-1", "1"],
            ["0", "2.1"],
            ["0", "0.0001"],
            ["0.2", "0.1"],
            ["0", "inf"],
        ] {
            type_values(&mut edit.time, pair);
            assert!(edit.marks(&info).is_err());
        }
        edit.time.full = true;
        for pair in [
            ["-501", "0"],
            ["0", "501"],
            ["1", "1"],
            ["100", "-100"],
            ["NaN", "2"],
            ["", "0"],
        ] {
            type_values(&mut edit.frequency, pair);
            assert!(edit.marks(&info).is_err());
        }
    }
}
