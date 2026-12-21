use super::*;

pub(super) fn alert(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    let accent = Color32::from_rgb(255, 139, 124);
    Frame::new()
        .fill(Color32::from_rgb(60, 31, 37))
        .stroke(Stroke::new(1., Color32::from_rgb(196, 83, 78)))
        .corner_radius(8.)
        .inner_margin(11)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(18.), Sense::hover());
                ui.painter().circle_filled(rect.center(), 8.5, accent);
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    "!",
                    FontId::monospace(15.),
                    Color32::from_rgb(48, 15, 21),
                );
                ui.label(RichText::new(title).size(16.).strong().color(accent));
            });
            body(ui);
        });
    ui.add_space(3.);
}

pub(super) fn section(ui: &mut Ui, text: &str) {
    ui.add_space(5.);
    ui.label(RichText::new(text).monospace().size(11.).color(ICE));
}

pub(super) fn tool(ui: &mut Ui, icon: Icon, tip: &str) -> Response {
    let r = ui
        .add_sized([26., 26.], Button::new("").frame(false))
        .on_hover_text(tip);
    icon.paint(
        ui.painter(),
        Rect::from_center_size(r.rect.center(), Vec2::splat(15.)),
        if r.hovered() || icon == Icon::Loaded {
            ICE
        } else {
            PAPER
        },
    );
    r
}

pub(crate) fn row(ui: &mut Ui, icon: Icon, name: &str, tag: &str, active: bool) -> Response {
    let (r, res) = ui.allocate_exact_size(vec2(ui.available_width(), 31.), Sense::click());
    res.widget_info(|| WidgetInfo::selected(WidgetType::Button, ui.is_enabled(), active, name));
    let res = res.on_hover_cursor(CursorIcon::PointingHand);
    if ui.is_rect_visible(r) {
        let p = ui.painter();
        if active || res.hovered() || res.has_focus() {
            p.rect_filled(
                r,
                6.,
                if active {
                    Color32::from_rgb(24, 67, 79)
                } else {
                    Color32::from_rgb(36, 53, 69)
                },
            );
        }
        let color = if icon == Icon::Open {
            GOLD
        } else if icon == Icon::Array || active {
            ICE
        } else {
            MUTED
        };
        let mid = r.center().y;
        icon.paint(
            p,
            Rect::from_center_size(pos2(r.left() + 15., mid), Vec2::splat(15.)),
            color,
        );
        let mut right = r.right() - 8.;
        if !tag.is_empty() {
            let t = p.text(
                pos2(right, mid),
                Align2::RIGHT_CENTER,
                tag,
                FontId::monospace(10.5),
                if active { ICE } else { MUTED },
            );
            right = t.left() - 8.;
        }
        let left = r.left() + 31.;
        let color = if active { Color32::WHITE } else { PAPER };
        let layout = |s: String| p.layout_no_wrap(s, FontId::proportional(13.), color);
        let mut text = layout(name.to_owned());
        // Many recording names only differ in the final timestamp or counter.
        if text.size().x > right - left {
            let chars = name.chars().collect::<Vec<_>>();
            let mut lo = 0;
            let mut hi = chars.len();
            text = layout("…".into());
            while lo + 1 < hi {
                let n = (lo + hi) / 2;
                let tail = n * 2 / 5;
                let s = chars[..n - tail]
                    .iter()
                    .chain([&'…'])
                    .chain(&chars[chars.len() - tail..])
                    .collect();
                let g = layout(s);
                if g.size().x <= right - left {
                    lo = n;
                    text = g;
                } else {
                    hi = n;
                }
            }
        }
        p.galley(pos2(left, mid - text.size().y / 2.), text, color);
    }
    res
}

pub(super) enum FolderAction {
    Add(Location),
    Locations,
    ShowInFiles,
}

impl Folder {
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        local_name: Option<&str>,
        active: Option<&Location>,
        request: &mut Option<Request>,
        can_show_in_files: bool,
        members: Option<&[String]>,
    ) -> Option<FolderAction> {
        let mut action = None;
        let label = local_name.unwrap_or(&self.loc.library);
        let current = self.current(active);
        ui.horizontal(|ui| {
            if ui.button("Locations").clicked() {
                action = Some(FolderAction::Locations);
            }
            if !self.loc.path.is_empty() && tool(ui, Icon::Up, "Parent folder").clicked() {
                *request = Some(Request::List(
                    Location {
                        library: self.loc.library.clone(),
                        path: self.loc.path.rsplit_once('/').map_or("", |p| p.0).into(),
                    },
                    None,
                ));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if can_show_in_files
                    && crate::viewer::controls::action(ui, Icon::Files, "Show in Files", false)
                        .on_hover_text(
                            "Browse this folder in the sidebar without changing the recording",
                        )
                        .clicked()
                {
                    action = Some(FolderAction::ShowInFiles);
                }
                if tool(ui, Icon::Refresh, "Refresh folder").clicked() {
                    *request = Some(Request::List(self.loc.clone(), None));
                }
            });
        });
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            let mut target = root(&self.loc.library);
            for (n, part) in std::iter::once(label)
                .chain(self.loc.path.split('/').filter(|s| !s.is_empty()))
                .enumerate()
            {
                if n > 0 {
                    ui.weak("/");
                    target.path = join(&target.path, part);
                }
                if target.path == self.loc.path {
                    ui.add(Label::new(RichText::new(part).strong().color(ICE)).truncate())
                        .on_hover_text(part);
                } else if ui.link(part).clicked() {
                    *request = Some(Request::List(target.clone(), None));
                }
            }
        });
        ui.horizontal(|ui| {
            let clear = !self.filter.is_empty();
            let width = ui.available_width() - if clear { 30. } else { 0. };
            if ui
                .add(
                    TextEdit::singleline(&mut self.filter)
                        .margin(Margin::symmetric(8, 6))
                        .hint_text("Filter this folder…")
                        .desired_width(width),
                )
                .changed()
            {
                self.offset = 0.;
            }
            if clear && ui.button("×").on_hover_text("Clear filter").clicked() {
                self.filter.clear();
                self.offset = 0.;
            }
        });
        let query = self.filter.to_lowercase();
        let rows = self
            .page
            .entries
            .iter()
            .filter(|e| query.is_empty() || e.name.to_lowercase().contains(&query))
            .collect::<Vec<_>>();
        let index = rows
            .iter()
            .position(|e| !e.directory && Some(recording(&e.name)) == current.as_deref());
        let mut reveal = if self.reveal { index } else { None };
        self.reveal = false;
        ui.horizontal(|ui| {
            let more = if self.page.next.is_some() { "+" } else { "" };
            ui.label(
                RichText::new(format!(
                    "{}{} {}",
                    rows.len(),
                    more,
                    if rows.len() == 1 { "item" } else { "items" }
                ))
                .color(MUTED)
                .size(12.),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let next = rows
                    .iter()
                    .enumerate()
                    .skip(index.map_or(0, |n| n + 1))
                    .find(|(_, e)| !e.directory);
                let prev = rows
                    .iter()
                    .enumerate()
                    .take(index.unwrap_or(0))
                    .rev()
                    .find(|(_, e)| !e.directory);
                for (button, tip, key, target) in [
                    (Icon::Right, "Next recording (])", Key::CloseBracket, next),
                    (Icon::Left, "Previous recording ([)", Key::OpenBracket, prev),
                ] {
                    let clicked = ui
                        .add_enabled_ui(target.is_some(), |ui| tool(ui, button, tip))
                        .inner
                        .clicked();
                    if (clicked
                        || (ui.is_enabled()
                            && !ui.ctx().egui_wants_keyboard_input()
                            && ui.input(|input| input.key_pressed(key))))
                        && let Some((i, e)) = target
                    {
                        *request = Some(Request::OpenLibrary(self.target(&e.name)));
                        reveal = Some(i);
                    }
                }
            });
        });
        ui.separator();
        if rows.is_empty() {
            ui.weak(if self.page.next.is_some() {
                "No matches in loaded items."
            } else if !query.is_empty() {
                "No matching items."
            } else {
                "No folders or SigMF recordings found."
            });
        }
        let more = self.page.next.is_some();
        let height = 31.;
        if let Some(index) = reveal {
            self.offset = ((height + ui.spacing().item_spacing.y) * index as f32
                - ui.available_height() / 2.)
                .max(0.);
        }
        let scroll = ScrollArea::vertical()
            .vertical_scroll_offset(self.offset)
            .auto_shrink([false, false])
            .show_rows(ui, height, rows.len() + usize::from(more), |ui, range| {
                for i in range {
                    let Some(e) = rows.get(i) else {
                        if ui.button("Load more…").clicked() {
                            *request =
                                Some(Request::List(self.loc.clone(), self.page.next.clone()));
                        }
                        continue;
                    };
                    let (icon, name, tag) = if e.directory {
                        (Icon::Open, e.name.as_str(), "›")
                    } else if let Some(base) = e.name.strip_suffix(".sigmf-collection") {
                        (Icon::Array, base, "SET")
                    } else {
                        (Icon::Spectrum, recording(&e.name), "IQ")
                    };
                    let response = if let Some(paths) = members
                        && tag == "IQ"
                        && !e.name.ends_with(".sigmf")
                    {
                        let loc = self.target(&e.name);
                        let loaded = paths.iter().any(|path| path == recording(&loc.path));
                        ui.horizontal(|ui| {
                            let width = (ui.available_width() - 33.).max(1.);
                            let response = ui
                                .allocate_ui(vec2(width, height), |ui| {
                                    row(ui, icon, name, tag, Some(i) == index)
                                })
                                .inner;
                            let (button, tip) = if loaded {
                                (Icon::Loaded, "Select loaded recording")
                            } else {
                                (Icon::Add, "Add recording to view")
                            };
                            if tool(ui, button, tip).clicked() {
                                action = Some(FolderAction::Add(loc));
                            }
                            response
                        })
                        .inner
                    } else {
                        row(ui, icon, name, tag, Some(i) == index)
                    }
                    .on_hover_text(&e.name);
                    if response.clicked() {
                        let loc = self.target(&e.name);
                        *request = Some(if e.directory {
                            Request::List(loc, None)
                        } else {
                            Request::OpenLibrary(loc)
                        });
                    }
                }
            });
        self.offset = scroll.state.offset.y;
        action
    }
}
