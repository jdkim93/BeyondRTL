use eframe::egui::*;

pub fn app_icon() -> IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon/beyondrtl.png"))
        .expect("invalid bundled BeyondRTL icon")
}

/// Keep one texture per UI context across project switches.
pub fn app_mark(ui: &mut Ui, size: f32) {
    let key = Id::new("beyondrtl_app_icon");
    let texture = ui.ctx().data(|d| d.get_temp::<TextureHandle>(key)).unwrap_or_else(|| {
        let icon = app_icon();
        let image = ColorImage::from_rgba_unmultiplied(
            [icon.width as usize, icon.height as usize],
            &icon.rgba,
        );
        let texture = ui.ctx().load_texture("BeyondRTL", image, TextureOptions::LINEAR);
        ui.ctx().data_mut(|d| d.insert_temp(key, texture.clone()));
        texture
    });
    ui.image((texture.id(), Vec2::splat(size)));
}

#[derive(Clone, Copy)]
pub enum Icon {
    Cursor,
    Chip,
    Gate,
    LogicBlock,
    Register,
    Port,
    Wire,
    Bundle,
    Folder,
    Sheet,
    Save,
    Undo,
    Redo,
    Fit,
    Properties,
    Search,
}

impl Icon {
    pub const BUTTON_HEIGHT: f32 = 27.;
    pub fn color(self) -> Color32 {
        match self {
            Self::Chip | Self::Folder | Self::Sheet => Color32::from_rgb(231, 186, 110),
            Self::LogicBlock | Self::Gate | Self::Wire => Color32::from_rgb(120, 198, 216),
            Self::Register | Self::Bundle => Color32::from_rgb(181, 165, 227),
            Self::Port => Color32::from_rgb(156, 207, 151),
            _ => Color32::from_rgb(200, 211, 222),
        }
    }
    /// Local coordinates use a 24-unit square for consistent strokes at any DPI.
    pub fn paint(self, p: &Painter, r: Rect, c: Color32) {
        let scale = r.width() / 24.;
        let at = |x: f32, y: f32| r.min + vec2(x, y) * scale;
        let ink = Stroke::new(1.65 * scale, c);
        let line = |points: &[(f32, f32)]| {
            p.add(Shape::line(
                points.iter().map(|&(x, y)| at(x, y)).collect(),
                ink,
            ));
        };
        let box_at = |x, y, xx, yy| {
            p.rect_stroke(
                Rect::from_min_max(at(x, y), at(xx, yy)),
                1.,
                ink,
                StrokeKind::Middle,
            );
        };
        match self {
            Self::Cursor => line(&[
                (5., 3.),
                (18., 13.),
                (12., 14.),
                (15., 20.),
                (12., 21.),
                (9., 15.),
                (5., 19.),
                (5., 3.),
            ]),
            Self::Chip => {
                box_at(6., 6., 18., 18.);
                for t in [9., 15.] {
                    line(&[(2., t), (6., t)]);
                    line(&[(18., t), (22., t)]);
                    line(&[(t, 2.), (t, 6.)]);
                    line(&[(t, 18.), (t, 22.)]);
                }
            }
            Self::LogicBlock => {
                box_at(2., 4., 22., 20.);
                box_at(5., 8., 10., 15.);
                line(&[(10., 11.), (14., 11.)]);
                box_at(14., 8., 19., 15.);
            }
            Self::Gate => {
                line(&[(2., 8.), (6., 8.)]);
                line(&[(2., 16.), (6., 16.)]);
                line(&[
                    (6., 4.),
                    (11., 4.),
                    (15., 5.),
                    (18., 8.),
                    (19., 12.),
                    (18., 16.),
                    (15., 19.),
                    (11., 20.),
                    (6., 20.),
                    (6., 4.),
                ]);
                line(&[(19., 12.), (23., 12.)]);
            }
            Self::Register => {
                box_at(5., 4., 19., 20.);
                line(&[(5., 12.), (9., 15.), (5., 18.)]);
                line(&[(1., 8.), (5., 8.)]);
                line(&[(19., 8.), (23., 8.)]);
            }
            Self::Port => {
                line(&[
                    (2., 7.),
                    (14., 7.),
                    (20., 12.),
                    (14., 17.),
                    (2., 17.),
                    (2., 7.),
                ]);
                line(&[(20., 12.), (23., 12.)]);
            }
            Self::Wire => {
                line(&[(4., 18.), (13., 18.), (13., 6.), (20., 6.)]);
                box_at(2., 16., 6., 20.);
                box_at(18., 4., 22., 8.);
            }
            Self::Bundle => {
                for y in [5., 12., 19.] {
                    line(&[(2., y), (7., y), (11., 12.), (21., 12.)]);
                }
                box_at(19., 10., 23., 14.);
            }
            Self::Folder => {
                line(&[
                    (2., 18.),
                    (2., 5.),
                    (9., 5.),
                    (12., 8.),
                    (21., 8.),
                    (21., 10.),
                ]);
                line(&[(2., 19.), (5., 10.), (23., 10.), (20., 19.), (2., 19.)]);
            }
            Self::Sheet => {
                line(&[
                    (5., 2.),
                    (14., 2.),
                    (19., 7.),
                    (19., 22.),
                    (5., 22.),
                    (5., 2.),
                ]);
                line(&[(14., 3.), (14., 8.), (19., 8.)]);
                line(&[(8., 13.), (16., 13.)]);
                line(&[(8., 17.), (14., 17.)]);
            }
            Self::Save => {
                line(&[
                    (3., 3.),
                    (17., 3.),
                    (21., 7.),
                    (21., 21.),
                    (3., 21.),
                    (3., 3.),
                ]);
                box_at(7., 3., 15., 9.);
                box_at(7., 14., 17., 21.);
            }
            Self::Undo | Self::Redo => {
                let flip = |x: f32| {
                    if matches!(self, Self::Redo) {
                        24. - x
                    } else {
                        x
                    }
                };
                line(&[(flip(8.), 4.), (flip(3.), 9.), (flip(8.), 14.)]);
                line(&[
                    (flip(3.), 9.),
                    (flip(13.), 9.),
                    (flip(18.), 11.),
                    (flip(20.), 15.),
                    (flip(20.), 19.),
                ]);
            }
            Self::Fit => {
                for (x, y, dx, dy) in [
                    (3., 3., 1., 1.),
                    (21., 3., -1., 1.),
                    (3., 21., 1., -1.),
                    (21., 21., -1., -1.),
                ] {
                    line(&[(x + 5. * dx, y), (x, y), (x, y + 5. * dy)]);
                }
            }
            Self::Properties => {
                box_at(3., 4., 21., 20.);
                line(&[(14., 4.), (14., 20.)]);
                line(&[(17., 8.), (19., 8.)]);
                line(&[(17., 12.), (19., 12.)]);
            }
            Self::Search => {
                p.circle_stroke(at(10., 10.), 6., ink);
                line(&[(14., 15.), (21., 21.)]);
            }
        }
    }
    pub fn ui_color(self, ui: &Ui) -> Color32 {
        if ui.visuals().dark_mode {
            self.color()
        } else {
            let [r, g, b, _] = self.color().to_array();
            Color32::from_rgb(r / 2, g / 2, b / 2)
        }
    }
    pub fn mark(self, ui: &mut Ui, size: f32) {
        let (r, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
        self.paint(ui.painter(), r, self.ui_color(ui));
    }
    pub fn button(self, ui: &mut Ui, label: &str, selected: bool, enabled: bool) -> Response {
        let response = ui.add_enabled(
            enabled,
            Button::new("")
                .min_size(vec2(30., Self::BUTTON_HEIGHT))
                .selected(selected),
        );
        let color = if enabled {
            self.ui_color(ui)
        } else {
            Color32::from_gray(97)
        };
        self.paint(
            ui.painter(),
            Rect::from_center_size(response.rect.center(), Vec2::splat(19.)),
            color,
        );
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, label));
        response.on_hover_text(label)
    }
}
