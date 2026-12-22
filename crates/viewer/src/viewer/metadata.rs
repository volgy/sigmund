//! Read-only SigMF documents. Inspecting a file never selects a different trace.
use super::*;
use MetadataTarget::{Channel as Lane, Collection};
use serde_json::Value;

type Groups = [(String, usize)];

struct Entry {
    target: MetadataTarget,
    name: String,
    channels: String,
    member: bool,
}

// The input boundaries tell us which recordings belong to the saved collection.
// The source boundaries come from the session, independent of filenames.
fn entries(info: &Recording, groups: &Groups, lanes: &[usize]) -> Result<Vec<Entry>, String> {
    let mut result = vec![];
    let mut first = 0;
    let mut sizes = lanes.iter().copied();
    for (path, count) in groups {
        let collection = path.ends_with(".sigmf-collection");
        if collection {
            result.push(Entry {
                target: Collection,
                name: std::path::Path::new(path)
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                channels: String::new(),
                member: false,
            });
        }
        if *count == 0 || *count > info.channels.len() - first {
            return Err("Invalid input boundaries".into());
        }
        let end = first + count;
        while first < end {
            let Some(n) = sizes.next().filter(|&n| n > 0 && n <= end - first) else {
                return Err("Invalid recording boundaries".into());
            };
            result.push(Entry {
                target: Lane(first),
                name: if info.is_demo() {
                    info.name.clone()
                } else {
                    info.channels[first].recording_stem().to_owned()
                },
                channels: if info.is_demo() {
                    if n == 1 {
                        "CH0".into()
                    } else {
                        format!("CH0–{}", n - 1)
                    }
                } else if n == 1 {
                    format!("CH {:02}", first + 1)
                } else {
                    format!("CH {:02}–{:02}", first + 1, first + n)
                },
                member: collection,
            });
            first += n;
        }
    }
    if first != info.channels.len() || sizes.next().is_some() {
        return Err("Invalid recording boundaries".into());
    }
    Ok(result)
}

pub(super) struct Dialog {
    entries: Vec<Entry>,
    target: MetadataTarget,
    pending: Option<MetadataTarget>,
    document: Option<Result<Value, String>>,
    tab: &'static str,
    reveal: bool,
}

impl Dialog {
    pub fn new(channel: usize) -> Self {
        Self {
            entries: vec![],
            target: Lane(channel),
            pending: None,
            document: None,
            tab: "Overview",
            reveal: true,
        }
    }

    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }

    pub fn request(&mut self, backend: &mut Backend, key: &str) {
        if self.document.is_none() {
            match backend.request(Request::Analyze {
                key: key.into(),
                job: Job::Metadata(self.target),
            }) {
                Ok(()) => self.pending = Some(self.target),
                Err(e) => self.document = Some(Err(e)),
            }
        }
    }

    pub fn receive(
        &mut self,
        reply: Option<sigmund_core::analysis::Response>,
        info: &Recording,
        groups: &Groups,
    ) {
        // A different row may have been selected while this job was running.
        if self.pending.take() != Some(self.target) {
            return;
        }
        self.document = reply.map(|result| {
            let Reply::Metadata { document, lanes } = result? else {
                return Err("Invalid metadata response".into());
            };
            if self.entries.is_empty() {
                self.entries = entries(info, groups, &lanes)?;
                if let Lane(ch) = self.target {
                    // Normalize the active lane to the first channel of its recording.
                    if let Some(entry) = self
                        .entries
                        .iter()
                        .rev()
                        .find(|e| matches!(e.target, Lane(start) if start <= ch))
                    {
                        self.target = entry.target;
                    }
                }
            }
            serde_json::from_str(&document).map_err(|e| e.to_string())
        });
    }

    fn navigation(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 3.;
        let mut in_collection = true;
        for entry in &self.entries {
            let selected = self.target == entry.target;
            let icon = if entry.target == Collection {
                section(ui, "SAVED COLLECTION");
                Icon::Array
            } else {
                if !entry.member && in_collection {
                    section(ui, "RECORDINGS");
                }
                Icon::Spectrum
            };
            in_collection = entry.member || entry.target == Collection;
            let margin = Margin {
                left: if entry.member { 12 } else { 0 },
                ..Margin::ZERO
            };
            let row = Frame::new()
                .inner_margin(margin)
                .show(ui, |ui| {
                    crate::library::row(ui, icon, &entry.name, &entry.channels, selected)
                        .on_hover_text(&entry.name)
                })
                .inner;
            if selected && self.reveal {
                row.scroll_to_me(Some(Align::Center));
                self.reveal = false;
            }
            if row.clicked() && !selected {
                self.target = entry.target;
                self.document = None;
                self.tab = "Overview";
            }
        }
    }

    fn content(&mut self, ui: &mut Ui, info: &Recording) {
        ui.set_width(ui.available_width());
        match &self.document {
            None => {
                ui.spinner();
            }
            Some(Err(e)) => {
                ui.colored_label(GOLD, e);
                if ui.button("Retry").clicked() {
                    self.document = None;
                }
            }
            Some(Ok(doc)) => {
                if let Some(entry) = self.entries.iter().find(|e| e.target == self.target) {
                    ui.push_id((&info.key, &entry.name, &entry.channels), |ui| {
                        details(ui, entry, info, doc, &mut self.tab);
                    });
                }
            }
        }
    }

    pub fn show(&mut self, ctx: &Context, info: &Recording, groups: &Groups) -> bool {
        let size = (ctx.content_rect().size() - Vec2::splat(64.)).min(vec2(890., 556.));
        let mut close = false;
        let modal = Modal::new(Id::new("metadata"))
            .frame(Frame::window(&ctx.style_of(Theme::Dark)))
            .show(ctx, |ui| {
                ui.set_width(size.x);
                ui.set_height(size.y);
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(16.), Sense::hover());
                    Icon::Info.paint(ui.painter(), r, ICE);
                    ui.label(RichText::new("Metadata").strong().size(19.));
                    ui.separator();
                    let kind = if info.is_demo() {
                        "Generated demo"
                    } else if groups.len() > 1 {
                        "Temporary set"
                    } else if groups
                        .first()
                        .is_some_and(|(p, _)| p.ends_with(".sigmf-collection"))
                    {
                        "SigMF collection"
                    } else {
                        "SigMF recording"
                    };
                    ui.colored_label(MUTED, kind);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        close = ui.button("×").on_hover_text("Close (Esc)").clicked();
                    });
                });
                ui.separator();
                if self.entries.len() <= 1 {
                    self.content(ui, info);
                } else if size.x < 650. {
                    ComboBox::from_id_salt("sources")
                        .width(ui.available_width())
                        .selected_text("Choose recording or collection…")
                        .show_ui(ui, |ui| self.navigation(ui));
                    self.content(ui, info);
                } else {
                    ui.horizontal_top(|ui| {
                        let width = (size.x * 0.30).min(252.);
                        ui.allocate_ui_with_layout(
                            vec2(width, ui.available_height()),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.set_width(width);
                                ScrollArea::vertical()
                                    .id_salt("sources")
                                    .show(ui, |ui| self.navigation(ui));
                            },
                        );
                        ui.separator();
                        ui.vertical(|ui| self.content(ui, info));
                    });
                }
            });
        close || modal.should_close()
    }
}

fn section(ui: &mut Ui, title: &str) {
    ui.add_space(4.);
    ui.add(
        Label::new(RichText::new(title).monospace().size(12.).color(ICE))
            .wrap()
            .selectable(true),
    );
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn details(ui: &mut Ui, entry: &Entry, info: &Recording, doc: &Value, tab: &mut &'static str) {
    let collection = entry.target == Collection;
    let root = if collection { "collection" } else { "global" };
    let fields = &doc[root];
    let ext = if collection {
        "sigmf-collection"
    } else {
        "sigmf-meta"
    };
    let name = if info.is_demo() {
        entry.name.clone()
    } else {
        format!("{}.{ext}", entry.name)
    };
    ui.add(Label::new(RichText::new(&name).size(17.).color(PAPER)).truncate())
        .on_hover_text(name);
    if let Lane(first) = entry.target {
        let samples = info.channels[first].len;
        ui.horizontal_wrapped(|ui| {
            ui.set_height(15.);
            ui.spacing_mut().interact_size.y = 15.;
            ui.colored_label(ICE, &entry.channels);
            ui.colored_label(
                MUTED,
                format!(
                    "·   {} samples per channel   ·   {} stored",
                    sample_count(samples),
                    units(samples as f64 / info.rate, "s")
                ),
            );
        });
    }
    let sections = if collection {
        vec![("Streams", list(&fields["core:streams"]))]
    } else {
        vec![
            ("Captures", list(&doc["captures"])),
            ("Annotations", list(&doc["annotations"])),
        ]
    };
    ui.horizontal_wrapped(|ui| {
        controls::segment(ui, tab, "Overview", "Overview");
        for &(name, rows) in &sections {
            controls::segment(ui, tab, name, &format!("{name}  {}", rows.len()));
        }
    });
    ui.separator();
    ScrollArea::vertical()
        .id_salt(*tab)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(ui.available_width() - 10.);
            if let Some(&(name, rows)) = sections.iter().find(|(name, _)| name == tab) {
                records(ui, name, rows);
            } else {
                if let Some(text) = fields["core:description"].as_str() {
                    ui.add(
                        Label::new(RichText::new(text).size(14.))
                            .wrap()
                            .selectable(true),
                    );
                }
                section(
                    ui,
                    if collection {
                        "COLLECTION"
                    } else {
                        "RECORDING"
                    },
                );
                card(ui, |ui| {
                    fields_table(
                        ui,
                        fields,
                        if collection {
                            &["core:description", "core:streams", "core:extensions"]
                        } else {
                            &["core:description", "core:extensions"]
                        },
                    );
                });
                if let Some(extensions) = fields
                    .get("core:extensions")
                    .filter(|v| !list(v).is_empty())
                {
                    section(ui, "DECLARED EXTENSIONS");
                    card(ui, |ui| {
                        nested(ui, extensions);
                    });
                }
                let known: &[&str] = if collection {
                    &["collection"]
                } else {
                    &["global", "captures", "annotations"]
                };
                if doc
                    .as_object()
                    .is_some_and(|obj| obj.keys().any(|k| !known.contains(&k.as_str())))
                {
                    section(ui, "ADDITIONAL FIELDS");
                    card(ui, |ui| fields_table(ui, doc, known));
                }
            }
        });
}

fn records(ui: &mut Ui, name: &str, rows: &[Value]) {
    if rows.is_empty() {
        ui.weak(format!("No {} in this recording.", name.to_lowercase()));
    }
    for i in page(ui, rows.len()) {
        let item = &rows[i];
        let (label, skip) = match name {
            "Streams" => (
                item["name"].as_str().or_else(|| item[0].as_str()),
                &["name"][..],
            ),
            "Annotations" => (item["core:label"].as_str(), &["core:label"][..]),
            _ => (None, &[][..]),
        };
        let heading = format!(
            "{} {:02}   {}",
            name.trim_end_matches('s'),
            i + 1,
            label.unwrap_or("")
        );
        section(ui, &heading);
        ui.push_id(i, |ui| {
            card(ui, |ui| {
                if name == "Streams" && item.is_array() {
                    // Older collections store a [name, hash] pair for each stream.
                    field(ui, "hash", &item[1]);
                } else {
                    fields_table(ui, item, skip);
                }
            })
        });
    }
}

fn card(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    controls::inset().inner_margin(12).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 7.;
        body(ui);
    });
}

// Bound the number of widgets created for long annotation lists and extension arrays.
fn page(ui: &mut Ui, len: usize) -> std::ops::Range<usize> {
    const PAGE: usize = 12;
    if len <= PAGE {
        return 0..len;
    }
    let id = ui.next_auto_id().with(len);
    let mut number = ui.data_mut(|d| d.get_temp::<usize>(id)).unwrap_or(1);
    let total = len.div_ceil(PAGE);
    ui.horizontal(|ui| {
        if ui.add_enabled(number > 1, Button::new("‹")).clicked() {
            number -= 1;
        }
        ui.label("Page");
        ui.add(DragValue::new(&mut number).range(1..=total));
        ui.label(format!("of {total}"));
        if ui.add_enabled(number < total, Button::new("›")).clicked() {
            number += 1;
        }
    });
    ui.data_mut(|d| d.insert_temp(id, number));
    (number - 1) * PAGE..len.min(number * PAGE)
}

fn fields_table(ui: &mut Ui, object: &Value, skip: &[&str]) {
    let Some(map) = object.as_object() else {
        return;
    };
    let mut rows: Vec<_> = map
        .iter()
        .filter(|(key, _)| !skip.contains(&key.as_str()))
        .collect();
    rows.sort_by_key(|(key, _)| match key.as_str() {
        "core:datatype" | "core:sample_start" | "name" => 0,
        "core:sample_rate" | "core:sample_count" => 1,
        "core:num_channels" | "core:datetime" => 2,
        "core:frequency" => 3,
        "core:sha512" | "hash" => 6,
        k if k.starts_with("core:") => 4,
        _ => 5,
    });
    for i in page(ui, rows.len()) {
        let (key, value) = rows[i];
        field(ui, key, value);
    }
}

fn nested(ui: &mut Ui, value: &Value) {
    if let Some(items) = value.as_array() {
        for i in page(ui, items.len()) {
            if i > 0 {
                ui.separator();
            }
            if items[i].is_object() {
                fields_table(ui, &items[i], &[]);
            } else {
                field(ui, &format!("#{}", i + 1), &items[i]);
            }
        }
    } else {
        fields_table(ui, value, &[]);
    }
}

fn title(key: &str) -> String {
    match key {
        "core:hw" => "Hardware",
        "core:version" => "SigMF version",
        "core:datetime" => "Timestamp",
        "core:frequency" => "Center frequency",
        "core:freq_lower_edge" => "Lower frequency",
        "core:freq_upper_edge" => "Upper frequency",
        "core:num_channels" => "Channels",
        "core:datatype" => "Data type",
        "core:sha512" => "Data SHA-512",
        "core:meta_doi" => "Metadata DOI",
        "core:collection_doi" => "Collection DOI",
        "core:data_doi" => "Data DOI",
        "core:uuid" => "UUID",
        "hash" => "Metadata SHA-512",
        _ if key.contains(':') && !key.starts_with("core:") => return key.into(),
        _ => {
            let mut label = key.strip_prefix("core:").unwrap_or(key).replace('_', " ");
            if let Some(first) = label.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            return label;
        }
    }
    .into()
}

fn number(key: &str, n: &serde_json::Number) -> String {
    match key {
        "core:sample_count" | "core:sample_start" | "core:offset" | "core:global_index" => {
            n.as_u64().map_or_else(|| n.to_string(), sample_count)
        }
        _ => n.to_string(),
    }
}

fn display(key: &str, value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => match key {
            "core:sample_rate" => axis_units(n.as_f64().unwrap(), "S/s", 0.001),
            "core:frequency" | "core:freq_upper_edge" | "core:freq_lower_edge" => {
                axis_units(n.as_f64().unwrap(), "Hz", 0.001)
            }
            _ => number(key, n),
        },
        Value::Bool(v) => if *v { "Yes" } else { "No" }.into(),
        Value::Null => "Not specified".into(),
        _ => "Empty".into(),
    }
}

fn field(ui: &mut Ui, key: &str, value: &Value) {
    let len = match value {
        Value::Object(map) => map.len(),
        Value::Array(items) => items.len(),
        _ => 0,
    };
    let label = title(key);
    if len > 0 {
        CollapsingHeader::new(RichText::new(format!("{label}   ·   {len}")).color(ICE))
            .id_salt(ui.next_auto_id().with(key))
            .show(ui, |ui| nested(ui, value));
        return;
    }
    ui.horizontal_top(|ui| {
        let width = (ui.available_width() * 0.34).min(155.);
        let color = if key.contains(':') && !key.starts_with("core:") {
            ICE
        } else {
            MUTED
        };
        ui.allocate_ui_with_layout(vec2(width, 14.), Layout::top_down(Align::Min), |ui| {
            ui.set_width(width);
            ui.add(Label::new(RichText::new(label).color(color)).wrap())
                .on_hover_text(key);
        });
        let mut text = RichText::new(display(key, value)).color(PAPER);
        if value.is_number()
            || matches!(
                key,
                "core:datatype" | "core:datetime" | "core:sha512" | "hash"
            )
        {
            text = text.monospace();
        }
        let response = ui.add(Label::new(text).wrap().selectable(true));
        if let Some(n) = value.as_number() {
            response.on_hover_text(number(key, n));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_counts_and_indices_use_grouped_integers() {
        assert_eq!(sample_count(0), "0");
        assert_eq!(sample_count(999), "999");
        assert_eq!(sample_count(1000), "1,000");
        assert_eq!(sample_count(u64::MAX), "18,446,744,073,709,551,615");
        let n = Value::from(12_345_678);
        for key in [
            "core:sample_count",
            "core:sample_start",
            "core:offset",
            "core:global_index",
        ] {
            assert_eq!(display(key, &n), "12,345,678");
        }
        assert_eq!(display("custom:id", &n), "12345678");
    }

    #[test]
    fn active_lane_opens_its_recording_and_late_replies_do_not_replace_it() {
        let mut info = demo_recording();
        info.key = "files".into();
        info.channels.truncate(4);
        let groups = [
            ("array.sigmf-collection".into(), 3),
            ("extra.sigmf-meta".into(), 1),
        ];
        let mut dialog = Dialog::new(1);
        dialog.pending = Some(Lane(1));
        dialog.receive(
            Some(Ok(Reply::Metadata {
                document: r#"{"global":{"lab:gain":42}}"#.into(),
                lanes: vec![2, 1, 1],
            })),
            &info,
            &groups,
        );
        assert_eq!(dialog.target, Lane(0));
        let rows: Vec<_> = dialog
            .entries
            .iter()
            .map(|e| (e.target, e.channels.as_str(), e.member))
            .collect();
        assert_eq!(
            rows,
            [
                (Collection, "", false),
                (Lane(0), "CH 01–02", true),
                (Lane(2), "CH 03", true),
                (Lane(3), "CH 04", false),
            ]
        );
        dialog.pending = Some(Collection);
        dialog.receive(Some(Err("stale".into())), &info, &groups);
        assert_eq!(dialog.document.unwrap().unwrap()["global"]["lab:gain"], 42);
        assert!(entries(&info, &groups, &[2, 2]).is_err());
    }
}
