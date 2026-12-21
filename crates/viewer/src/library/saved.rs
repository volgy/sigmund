use super::*;
use anyhow::{Context as _, Result, ensure};
use sigmund_storage::{Location as Bookmark, Root};
use std::{fs, path::PathBuf};

fn file() -> Result<PathBuf> {
    Ok(directories::ProjectDirs::from("com", "volgy", "sigmund")
        .context("No user settings directory")?
        .config_dir()
        .join("locations.json"))
}

#[derive(Clone)]
struct Editor {
    index: Option<usize>,
    draft: Bookmark,
    focus_name: bool,
}

impl Editor {
    fn new(index: Option<usize>, draft: Bookmark) -> Self {
        Self {
            index,
            draft,
            focus_name: true,
        }
    }

    fn field(ui: &mut Ui, label: &str, value: &mut String, hint: &str) -> (Response, Response) {
        let label = ui.label(RichText::new(label).size(14.).strong().color(PAPER));
        let field = ui
            .add(
                TextEdit::singleline(value)
                    .font(FontId::proportional(15.))
                    .margin(Margin::symmetric(11, 10))
                    .desired_width(f32::INFINITY)
                    .hint_text(hint),
            )
            .labelled_by(label.id);
        (label, field)
    }

    fn profile_help(ui: &mut Ui, label: &Response) {
        // Columns stretch the label's response to the full field width.
        let width = label.intrinsic_size().unwrap_or(label.rect.size()).x;
        let center = label.rect.left_center() + vec2(width + 15., 0.);
        let help = ui
            .interact(
                Rect::from_center_size(center, Vec2::splat(22.)),
                label.id.with("help"),
                Sense::click(),
            )
            .on_hover_cursor(CursorIcon::PointingHand);
        help.widget_info(|| {
            WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), "AWS profile help")
        });

        let popup = Popup::from_toggle_button_response(&help)
            .align(RectAlign::TOP)
            .gap(4.)
            .frame(Frame::popup(ui.style()).inner_margin(14));
        let color = if help.hovered() || help.has_focus() || popup.is_open() {
            ICE
        } else {
            MUTED
        };
        ui.painter()
            .circle_stroke(center, 7., Stroke::new(1.2, color));
        ui.painter().text(
            center,
            Align2::CENTER_CENTER,
            "?",
            FontId::proportional(12.),
            color,
        );

        popup.show(|ui| {
            ui.set_width(288.);
            ui.label(RichText::new("AWS credentials").strong().color(PAPER));
            ui.label(
                "Sigmund uses AWS credentials configured on this computer. \
                 Enter an existing profile name or leave this field blank to use AWS defaults.",
            );
            ui.hyperlink_to(
                "AWS guide to named profiles",
                "https://docs.aws.amazon.com/cli/latest/userguide/cli-configure-files.html",
            );
        });
    }

    fn form(&mut self, ui: &mut Ui, problem: &mut Option<String>) -> bool {
        ui.set_width(460.);
        ui.spacing_mut().item_spacing = vec2(14., 6.);
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(20.), Sense::hover());
            Icon::Cloud.paint(ui.painter(), rect, ICE);
            let title = if self.index.is_some() {
                "Edit S3 location"
            } else {
                "Add S3 location"
            };
            ui.heading(RichText::new(title).strong().size(21.).color(PAPER));
        });
        ui.add_space(10.);
        let b = &mut self.draft;
        let (_, name) = Self::field(ui, "Name", &mut b.name, "Field recordings");
        if std::mem::take(&mut self.focus_name) {
            name.request_focus();
        }
        ui.add_space(6.);
        let (_, uri) = Self::field(ui, "S3 URI", &mut b.uri, "s3://bucket/prefix/");
        ui.add_space(6.);
        let (region, profile) = ui.columns(2, |cols| {
            let (_, region) = Self::field(&mut cols[0], "Region", &mut b.region, "AWS default");
            let (label, profile) =
                Self::field(&mut cols[1], "AWS profile", &mut b.profile, "AWS default");
            Self::profile_help(&mut cols[1], &label);
            (region, profile)
        });
        let fields = [name, uri, region, profile];
        if fields.iter().any(Response::changed) {
            *problem = None;
        }
        let enter =
            fields.iter().any(Response::lost_focus) && ui.input(|i| i.key_pressed(Key::Enter));
        ui.add_space(2.);
        if let Some(error) = problem {
            ui.colored_label(GOLD, error.as_str());
        } else {
            ui.colored_label(
                MUTED,
                "Leave region and profile blank to use your AWS defaults.",
            );
        }

        ui.add_space(10.);
        ui.separator();
        ui.add_space(6.);
        let save = ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 10.;
            let size = vec2(96., 36.);
            let save = ui.add_sized(
                size,
                Button::new(RichText::new("Save").size(14.).strong().color(PANEL))
                    .fill(GOLD)
                    .stroke(Stroke::NONE),
            );
            if ui
                .add_sized(size, Button::new(RichText::new("Cancel").size(14.)))
                .clicked()
            {
                ui.close();
            }
            save.clicked()
        });
        save.inner || enter
    }
}

#[derive(Clone, Default)]
pub struct Saved {
    bookmarks: Vec<(Bookmark, Root)>,
    edit: Option<Editor>,
    loaded: bool,
    problem: Option<String>,
    pub changed: Option<String>,
}

impl Saved {
    pub fn editing(&self) -> bool {
        self.edit.is_some()
    }
    pub fn editor(&mut self, ctx: &Context) {
        let Some(edit) = &mut self.edit else { return };
        let response = Modal::new(Id::new("s3_location"))
            .frame(Frame::window(&ctx.global_style()).inner_margin(24))
            .backdrop_color(Color32::from_black_alpha(155))
            .show(ctx, |ui| edit.form(ui, &mut self.problem));
        if response.should_close() {
            self.cancel();
        } else if response.inner {
            let (index, draft) = (edit.index, edit.draft.clone());
            self.problem = self.update(index, Some(draft)).err().map(|e| e.to_string());
        }
    }

    pub fn cancel(&mut self) {
        self.edit = None;
        self.problem = None;
    }
    pub fn root(&self, name: &str) -> Option<Root> {
        self.bookmarks
            .iter()
            .find(|(b, _)| b.name == name)
            .map(|(_, r)| r.clone())
    }

    fn load(&mut self) -> Result<()> {
        let path = file()?;
        if path.try_exists()? {
            let list: Vec<Bookmark> = serde_json::from_slice(&fs::read(path)?)?;
            self.bookmarks = list
                .into_iter()
                .map(|b| Ok((b.clone(), b.root()?)))
                .collect::<Result<_>>()?;
        }
        self.loaded = true;
        Ok(())
    }

    fn update(&mut self, index: Option<usize>, bookmark: Option<Bookmark>) -> Result<()> {
        let mut next = self.bookmarks.clone();
        if let Some(i) = index {
            next.remove(i);
        }
        if let Some(mut b) = bookmark {
            b.name = b.name.trim().into();
            ensure!(
                next.iter().all(|(other, _)| other.name != b.name),
                "Name already in use"
            );
            next.push((b.clone(), b.root()?));
        }
        let path = file()?;
        fs::create_dir_all(path.parent().unwrap())?;
        let temp = path.with_extension("tmp");
        fs::write(
            &temp,
            serde_json::to_vec_pretty(&next.iter().map(|(b, _)| b).collect::<Vec<_>>())?,
        )?;
        fs::rename(temp, path)?;
        // On rename or removal, invalidate the old name in both browsers.
        self.changed = match index {
            Some(i) => Some(self.bookmarks[i].0.name.clone()),
            None => next.last().map(|(b, _)| b.name.clone()),
        };
        self.bookmarks = next;
        self.edit = None;
        Ok(())
    }

    pub fn show(&mut self, ui: &mut Ui, request: &mut Option<Request>, edit_existing: bool) {
        if !self.loaded
            && let Err(e) = self.load()
        {
            ui.colored_label(
                crate::viewer::GOLD,
                format!("Cannot load S3 locations. {e}"),
            );
            return;
        }
        section(ui, "S3 LOCATIONS");
        let mut forget = None;
        for (i, (b, _)) in self.bookmarks.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if edit_existing {
                        ui.menu_button("…", |ui| {
                            if ui.button("Edit location…").clicked() {
                                self.problem = None;
                                self.edit = Some(Editor::new(Some(i), b.clone()));
                                ui.close();
                            }
                            if ui
                                .button("Forget location")
                                .on_hover_text("Only removes this bookmark")
                                .clicked()
                            {
                                forget = Some(i);
                                ui.close();
                            }
                        });
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        if row(ui, Icon::Cloud, &b.name, "S3", false)
                            .on_hover_text(&b.uri)
                            .clicked()
                        {
                            *request = Some(Request::List(root(&b.name), None));
                        }
                    });
                });
            });
        }
        if ui.button("Add location…").clicked() {
            self.problem = None;
            self.edit = Some(Editor::new(None, Bookmark::default()));
        }
        if let Some(i) = forget {
            self.problem = self.update(Some(i), None).err().map(|e| e.to_string());
        }
        if !self.editing()
            && let Some(e) = &self.problem
        {
            ui.colored_label(crate::viewer::GOLD, e);
        }
    }
}
