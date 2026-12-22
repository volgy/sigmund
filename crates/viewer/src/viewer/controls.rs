//! Shared instrument controls. Use egui buttons for input, focus and keyboard behavior.
use super::*;
use eframe::egui;

const RIM: Color32 = Color32::from_rgb(58, 76, 94);
const TEAL: Color32 = Color32::from_rgb(24, 67, 79);

pub(super) fn theme(ctx: &Context) {
    ctx.set_theme(ThemePreference::Dark);
    ctx.style_mut_of(Theme::Dark, |s| {
        s.spacing.item_spacing = vec2(7., 6.);
        s.spacing.button_padding = vec2(11., 6.);
        s.spacing.interact_size.y = 28.;
        s.spacing.window_margin = Margin::same(16);
        let v = &mut s.visuals;
        v.panel_fill = PANEL;
        v.window_fill = PANEL;
        v.window_corner_radius = CornerRadius::same(16);
        v.menu_corner_radius = CornerRadius::same(10);
        v.window_stroke = Stroke::new(1., RIM);
        v.extreme_bg_color = DARK;
        v.faint_bg_color = Color32::from_rgb(20, 30, 41);
        v.selection.bg_fill = TEAL;
        v.selection.stroke = Stroke::new(1.5, ICE);
        v.slider_trailing_fill = true;
        v.handle_shape = style::HandleShape::Circle;
        v.interact_cursor = Some(CursorIcon::PointingHand);
        let widgets = &mut v.widgets;
        widgets.noninteractive.bg_stroke = Stroke::new(1., LINE);
        widgets.noninteractive.fg_stroke.color = PAPER;
        for (state, fill, border, text) in [
            (
                &mut widgets.inactive,
                Color32::from_rgb(30, 42, 56),
                RIM,
                Color32::from_rgb(207, 222, 235),
            ),
            (
                &mut widgets.hovered,
                Color32::from_rgb(39, 62, 79),
                Color32::from_rgb(83, 148, 166),
                Color32::WHITE,
            ),
            (&mut widgets.active, TEAL, ICE, ICE),
            (&mut widgets.open, TEAL, ICE, ICE),
        ] {
            state.bg_fill = fill;
            state.weak_bg_fill = fill;
            state.bg_stroke = Stroke::new(1., border);
            state.fg_stroke = Stroke::new(1.5, text);
            state.corner_radius = CornerRadius::same(8);
            state.expansion = 0.;
        }
    });
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Icon {
    Open,
    Files,
    Cloud,
    Array,
    Refresh,
    Up,
    Right,
    Left,
    Analysis,
    Trace,
    Fit,
    Focus,
    Back,
    Copy,
    Spectrum,
    Display,
    Cursor,
    Channels,
    Add,
    Loaded,
    Info,
}

impl Icon {
    pub(crate) fn paint(self, p: &Painter, r: Rect, color: Color32) {
        let at = |x, y| r.center() + vec2(x, y);
        let stroke = Stroke::new(1.5, color);
        let path = |points: &[(f32, f32)]| {
            p.add(Shape::line(
                points.iter().map(|&(x, y)| at(x, y)).collect(),
                stroke,
            ));
        };
        match self {
            Self::Info => {
                p.circle_stroke(r.center(), 6.5, stroke);
                p.circle_filled(at(0., -3.), 1., color);
                path(&[(0., -0.5), (0., 3.5)]);
            }
            Self::Add => {
                path(&[(-5., 0.), (5., 0.)]);
                path(&[(0., -5.), (0., 5.)]);
            }
            Self::Loaded => path(&[(-5., 0.), (-2., 3.), (5., -4.)]),
            Self::Files => {
                p.rect_stroke(r.shrink2(vec2(0.5, 1.5)), 2., stroke, StrokeKind::Inside);
                path(&[(-2., -5.), (-2., 5.)]);
            }
            Self::Cloud => {
                path(&[
                    (-5., 4.),
                    (-7., 2.),
                    (-7., 0.),
                    (-5., -2.),
                    (-4., -2.),
                    (-3., -4.),
                    (-1., -5.),
                    (1., -5.),
                    (3., -4.),
                    (4., -2.),
                    (6., -1.),
                    (7., 1.),
                    (6., 3.),
                    (4., 4.),
                    (-5., 4.),
                ]);
            }
            Self::Array => {
                for y in [-4., 0., 4.] {
                    path(&[(-6., y - 2.), (0., y), (6., y - 2.)]);
                }
            }
            Self::Right => path(&[(-2., -4.), (2., 0.), (-2., 4.)]),
            Self::Left => path(&[(2., -4.), (-2., 0.), (2., 4.)]),
            Self::Up => path(&[(-5., 0.), (0., -5.), (5., 0.), (0., -5.), (0., 6.)]),
            Self::Refresh => {
                path(&[
                    (5., -2.),
                    (3., -5.),
                    (-1., -6.),
                    (-5., -3.),
                    (-6., 1.),
                    (-4., 5.),
                    (1., 6.),
                    (5., 3.),
                ]);
                path(&[(1., -2.), (5., -2.), (5., -6.)]);
            }
            Self::Open => {
                path(&[
                    (-6., 4.),
                    (-6., -5.),
                    (-2., -5.),
                    (0., -3.),
                    (5., -3.),
                    (5., -1.),
                ]);
                path(&[
                    (-6., 4.),
                    (-4., -1.),
                    (7., -1.),
                    (5., 5.),
                    (-6., 5.),
                    (-6., 4.),
                ]);
            }
            Self::Trace => path(&[
                (-7., 0.),
                (-4., 0.),
                (-2., -5.),
                (1., 5.),
                (4., -1.),
                (5., 0.),
                (7., 0.),
            ]),
            Self::Analysis | Self::Display => {
                for (y, x) in [(-4., -2.), (0., 3.), (4., -1.)] {
                    path(&[(-6., y), (6., y)]);
                    p.circle_filled(at(x, y), 1.9, color);
                }
            }
            Self::Fit => {
                for x in [-1., 1.] {
                    for y in [-1., 1.] {
                        path(&[(x * 6., y * 2.), (x * 6., y * 5.), (x * 3., y * 5.)]);
                    }
                }
            }
            Self::Focus => {
                p.circle_stroke(at(-1., -1.), 4.5, stroke);
                path(&[(2.5, 2.5), (6., 6.)]);
                path(&[(-3., -1.), (1., -1.)]);
                path(&[(-1., -3.), (-1., 1.)]);
            }
            Self::Back => {
                path(&[(-2., -5.), (-6., -1.), (-2., 3.)]);
                path(&[(-6., -1.), (2., -1.), (5., 1.), (5., 5.)]);
            }
            Self::Copy => {
                p.rect_stroke(
                    Rect::from_center_size(at(1.5, 1.5), vec2(8., 9.)),
                    2.,
                    stroke,
                    StrokeKind::Middle,
                );
                path(&[(-5.5, 2.), (-5.5, -5.5), (2., -5.5)]);
            }
            Self::Spectrum => {
                for (x, h) in [(-6., 3.), (-3., 7.), (0., 11.), (3., 6.), (6., 4.)] {
                    path(&[(x, 5.), (x, 5. - h)]);
                }
            }
            Self::Cursor => {
                p.circle_stroke(r.center(), 4.5, stroke);
                for d in [-1., 1.] {
                    path(&[(d * 3., 0.), (d * 7., 0.)]);
                    path(&[(0., d * 3.), (0., d * 7.)]);
                }
            }
            Self::Channels => {
                for y in [-4., 0., 4.] {
                    p.circle_filled(at(-5., y), 1.2, color);
                    path(&[(-2., y), (6., y)]);
                }
            }
        }
    }
}

pub(crate) fn action(ui: &mut Ui, icon: Icon, title: &str, selected: bool) -> egui::Response {
    let id = Id::new("glyph");
    let primary = icon == Icon::Open;
    let mut label = RichText::new(title);
    if primary {
        label = label.strong().color(DARK);
    }
    let mut button = Button::new((Atom::custom(id, Vec2::splat(15.)), label))
        .selected(selected)
        .corner_radius(9.);
    if primary {
        let hover = ui
            .ctx()
            .read_response(ui.next_auto_id())
            .is_some_and(|r| r.hovered());
        button = button
            .fill(if hover {
                Color32::from_rgb(255, 205, 122)
            } else {
                GOLD
            })
            .stroke(Stroke::new(1., Color32::from_rgb(255, 203, 116)));
    } else if selected {
        button = button.stroke(Stroke::new(1., Color32::from_rgb(46, 111, 127)));
    }
    let result = button.atom_ui(ui);
    if let Some(rect) = result.rect(id) {
        let tint = if primary {
            DARK
        } else if selected || result.hovered() {
            ICE
        } else {
            MUTED
        };
        icon.paint(ui.painter(), rect, tint);
        if !result.is_pointer_button_down_on() {
            let r = result.rect;
            ui.painter().hline(
                r.left() + 9. ..=r.right() - 9.,
                r.top() + 1.5,
                Stroke::new(1., Color32::from_white_alpha(if primary { 65 } else { 18 })),
            );
        }
    }
    result.response
}

pub(super) fn heading(ui: &mut Ui, icon: Icon, text: &str) {
    heading_with_actions(ui, icon, text, |_| {});
}

pub(super) fn heading_with_actions(
    ui: &mut Ui,
    icon: Icon,
    text: &str,
    actions: impl FnOnce(&mut Ui),
) {
    ui.add_space(6.);
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(15.), Sense::hover());
        icon.paint(ui.painter(), rect, ICE);
        ui.label(RichText::new(text).monospace().color(ICE).size(12.));
        ui.add_space(3.);
        let left = ui.next_widget_position();
        let right = ui
            .with_layout(Layout::right_to_left(Align::Center), |ui| {
                actions(ui);
                ui.next_widget_position().x
            })
            .inner;
        if right > left.x {
            ui.painter()
                .hline(left.x..=right, rect.center().y, Stroke::new(1., LINE));
        }
    });
}

pub(super) fn segment<T: PartialEq>(
    ui: &mut Ui,
    current: &mut T,
    value: T,
    label: &str,
) -> egui::Response {
    let active = *current == value;
    let mut button = Button::selectable(active, label).corner_radius(7.);
    if active {
        button = button.stroke(Stroke::new(1., Color32::from_rgb(46, 111, 127)));
    }
    let response = ui.add(button);
    if response.clicked() {
        *current = value;
    }
    response
}

pub(super) fn inset() -> Frame {
    Frame::new()
        .fill(DARK)
        .corner_radius(10.)
        .stroke(Stroke::new(1., LINE))
        .inner_margin(3)
}
