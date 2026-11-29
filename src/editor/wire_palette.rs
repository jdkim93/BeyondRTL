//! Recent wire colors are shared by every drawing in the current UI session.
use eframe::egui::{self, *};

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

pub(super) fn picker(ui: &mut Ui, popup: Id, rgb: &mut [u8; 3]) -> bool {
    let history_id = Id::new("recent-wire-colors");
    let snapshot_id = popup.with("opening-colors");
    let mut selected = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
    let button = ui
        .add(Button::new("").fill(selected).min_size(vec2(44., 22.)))
        .on_hover_text("Choose wire color");
    if button.clicked() {
        ui.data_mut(|data| {
            let history = data
                .get_temp::<RecentColors>(history_id)
                .unwrap_or_default();
            data.insert_temp(snapshot_id, history);
        });
        ui.memory_mut(|mem| mem.toggle_popup(popup));
    }
    let mut changed = false;
    popup_below_widget(
        ui,
        popup,
        &button,
        PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.spacing_mut().slider_width = 245.;
            let previous = ui
                .data_mut(|data| data.get_temp::<RecentColors>(snapshot_id))
                .unwrap_or_default();
            if !previous.0.is_empty() {
                ui.label("Recent colors");
                ui.horizontal_wrapped(|ui| {
                    for &[r, g, b] in &previous.0 {
                        let color = Color32::from_rgb(r, g, b);
                        let swatch = Button::new("").min_size(vec2(20., 20.)).fill(color);
                        if ui
                            .add(swatch)
                            .on_hover_text(format!("#{r:02X}{g:02X}{b:02X}"))
                            .clicked()
                        {
                            selected = color;
                            changed = true;
                            ui.memory_mut(|mem| mem.close_popup());
                        }
                    }
                });
                ui.separator();
            }
            if !changed {
                changed = egui::color_picker::color_picker_color32(
                    ui,
                    &mut selected,
                    egui::color_picker::Alpha::Opaque,
                );
            }
            if changed {
                *rgb = [selected.r(), selected.g(), selected.b()];
                // Base every preview on the opening history so dragging a slider
                // contributes only its final shade to the next picker.
                ui.data_mut(|data| data.insert_temp(history_id, previous.with_choice(*rgb)));
            }
        },
    );
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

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
