//! Recent wire and border colors are shared by every drawing in the current UI session.
use crate::icons::Icon;
use eframe::egui::*;

#[derive(Clone, Default)]
struct RecentColors(Vec<[u8; 3]>);

impl RecentColors {
    fn with_choice(&self, color: [u8; 3]) -> Self {
        let mut colors = self.0.clone();
        colors.retain(|&prior| prior != color);
        colors.insert(0, color);
        colors.truncate(8);
        Self(colors)
    }
}

// Eight shades per column. The first column is neutral; the remaining
// columns follow the hue wheel so a color stays in the same place on every use.
const fn palette() -> [[[u8; 3]; 16]; 8] {
    let hues: [[u8; 3]; 15] = [
        [222, 55, 61],
        [224, 99, 43],
        [221, 151, 32],
        [199, 182, 37],
        [143, 181, 45],
        [70, 169, 74],
        [34, 167, 117],
        [26, 159, 153],
        [33, 151, 191],
        [49, 118, 205],
        [78, 89, 200],
        [123, 77, 194],
        [161, 66, 180],
        [197, 63, 149],
        [210, 62, 107],
    ];
    let gray = [244, 213, 181, 149, 116, 84, 53, 26];
    let mut result = [[[0; 3]; 16]; 8];
    let mut r = 0;
    while r < 8 {
        result[r][0] = [gray[r]; 3];
        let mut c = 0;
        while c < hues.len() {
            let mut k = 0;
            while k < 3 {
                let v = hues[c][k] as usize;
                result[r][c + 1][k] = if r < 4 {
                    (v + (255 - v) * (4 - r) * 18 / 100) as u8
                } else {
                    (v * (100 - (r - 4) * 18) / 100) as u8
                };
                k += 1;
            }
            c += 1;
        }
        r += 1;
    }
    result
}
const COLORS: [[[u8; 3]; 16]; 8] = palette();

fn swatch(ui: &mut Ui, rgb: [u8; 3], current: [u8; 3]) -> bool {
    let [r, g, b] = rgb;
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(15.), Sense::click());
    ui.painter()
        .rect_filled(rect, 2., Color32::from_rgb(r, g, b));
    if response.hovered() || rgb == current || response.has_focus() {
        let ink = if 299 * r as u32 + 587 * g as u32 + 114 * b as u32 > 135000 {
            Color32::BLACK
        } else {
            Color32::WHITE
        };
        ui.painter().rect_stroke(
            rect.shrink(1.),
            2.,
            Stroke::new(2., ink),
            StrokeKind::Inside,
        );
    }
    response
        .on_hover_text(format!("#{r:02X}{g:02X}{b:02X}"))
        .clicked()
}

pub(super) fn picker(ui: &mut Ui, popup: Id, rgb: &mut [u8; 3]) -> bool {
    let [r, g, b] = *rgb;
    let button = ui
        .add(
            Button::new("")
                .fill(Color32::from_rgb(r, g, b))
                .min_size(vec2(44., Icon::BUTTON_HEIGHT)),
        )
        .on_hover_text("Choose color (C)");
    if button.clicked() {
        ui.memory_mut(|mem| mem.toggle_popup(popup));
    }
    self::popup(ui, popup, &button, rgb)
}

pub(super) fn popup(ui: &mut Ui, popup: Id, anchor: &Response, rgb: &mut [u8; 3]) -> bool {
    let history_id = Id::new("recent-wire-colors");
    let mut choice = None;
    popup_below_widget(
        ui,
        popup,
        anchor,
        PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.spacing_mut().item_spacing = vec2(2., 2.);
            let history = ui
                .data(|d| d.get_temp::<RecentColors>(history_id))
                .unwrap_or_default();
            if !history.0.is_empty() {
                ui.label("Recent colors");
                ui.horizontal(|ui| {
                    for color in history.0 {
                        if swatch(ui, color, *rgb) {
                            choice = Some(color);
                        }
                    }
                });
                ui.separator();
            }
            for row in COLORS {
                ui.horizontal(|ui| {
                    for color in row {
                        if swatch(ui, color, *rgb) {
                            choice = Some(color);
                        }
                    }
                });
            }
        },
    );
    if let Some(color) = choice {
        ui.data_mut(|d| {
            let history = d.get_temp::<RecentColors>(history_id).unwrap_or_default();
            d.insert_temp(history_id, history.with_choice(color));
        });
        ui.memory_mut(|mem| mem.close_popup());
        let changed = *rgb != color;
        *rgb = color;
        return changed;
    }
    false
}

pub(super) fn border(p: &Painter, rect: Rect, zoom: f32, rgb: [u8; 3]) {
    let [r, g, b] = rgb;
    p.rect_stroke(
        rect,
        (5. * zoom).round() as u8,
        Stroke::new((2. * zoom).clamp(1.5, 4.), Color32::from_rgb(r, g, b)),
        StrokeKind::Inside,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_has_128_unique_colors() {
        let colors: std::collections::BTreeSet<_> = COLORS.into_iter().flatten().collect();
        assert_eq!(colors.len(), 128);
    }

    #[test]
    fn recent_choices_keep_only_distinct_colors_in_last_used_order() {
        let mut history = RecentColors::default();
        for n in 1..=10 {
            history = history.with_choice([n; 3]);
        }
        let opening = history.clone();
        assert_eq!(history.with_choice([31; 3]).0[0], [31; 3]);
        history = opening.with_choice([6; 3]);
        assert_eq!(history.0, [6, 10, 9, 8, 7, 5, 4, 3].map(|n| [n; 3]));
    }
}
