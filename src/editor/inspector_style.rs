//! Shared controls for Properties, Trace and Registers.
use crate::icons::Icon;
use eframe::egui::*;

pub(super) const DATA_TEXT_SIZE: f32 = 14.;
const INPUT: Color32 = Color32::from_rgb(22, 27, 34);
const EDGE: Color32 = Color32::from_rgb(71, 80, 92);
pub(super) const MUTED: Color32 = Color32::from_rgb(184, 197, 209);
pub(super) const ACCENT: Color32 = Color32::from_rgb(139, 207, 249);
const INK: Color32 = Color32::from_rgb(239, 245, 250);

pub(super) fn apply(ui: &mut Ui) {
    let s = ui.style_mut();
    s.spacing.item_spacing = vec2(7., 5.);
    let v = &mut s.visuals;
    if !v.dark_mode {
        v.widgets.inactive.bg_stroke = Stroke::new(1., Color32::from_rgb(174, 184, 195));
        v.widgets.hovered.bg_stroke = Stroke::new(1., v.hyperlink_color);
        return;
    }
    v.override_text_color = None;
    v.hyperlink_color = ACCENT;
    v.extreme_bg_color = INPUT;
    v.selection.bg_fill = Color32::from_rgb(48, 85, 115);
    v.selection.stroke = Stroke::new(1., ACCENT);
    v.widgets.noninteractive.fg_stroke.color = MUTED;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1., Color32::from_rgb(69, 80, 92));
    for (widget, fill, border) in [
        (&mut v.widgets.inactive, Color32::from_rgb(48, 55, 65), EDGE),
        (
            &mut v.widgets.hovered,
            Color32::from_rgb(62, 72, 84),
            Color32::from_rgb(103, 116, 130),
        ),
        (&mut v.widgets.active, Color32::from_rgb(45, 64, 83), ACCENT),
    ] {
        widget.weak_bg_fill = fill;
        widget.bg_fill = fill;
        widget.bg_stroke = Stroke::new(1., border);
        widget.fg_stroke = Stroke::new(1., INK);
        widget.corner_radius = CornerRadius::same(4);
        widget.expansion = 0.;
    }
}

pub(super) fn singleline(text: &mut String) -> TextEdit<'_> {
    TextEdit::singleline(text)
        .horizontal_align(Align::Min)
        .vertical_align(Align::Center)
        .min_size(vec2(0., Icon::BUTTON_HEIGHT))
        .margin(Margin::symmetric(7, 3))
}

pub(super) fn search_field(ui: &mut Ui, text: &mut String, hint: &str, width: f32) -> Response {
    ui.add(singleline(text).hint_text(hint).desired_width(width))
}

pub(super) fn name_field(ui: &mut Ui, text: &mut String, width: f32) -> Response {
    ui.add(
        singleline(text)
            .desired_width(width)
            .background_color(ui.visuals().extreme_bg_color),
    )
}
pub(super) fn bit_width(ui: &mut Ui, width: &mut u16) -> Response {
    let unit = if *width == 1 { " bit" } else { " bits" };
    let r = ui
        .scope(|ui| {
            // DragValue uses button visuals while dragging and TextEdit when typing.
            let input = ui.visuals().extreme_bg_color;
            let widgets = &mut ui.visuals_mut().widgets;
            for w in [
                &mut widgets.inactive,
                &mut widgets.hovered,
                &mut widgets.active,
            ] {
                w.weak_bg_fill = input;
                w.bg_fill = input;
            }
            ui.add_sized(
                [65., Icon::BUTTON_HEIGHT],
                DragValue::new(width).range(1..=65535).suffix(unit),
            )
        })
        .inner;

    r.on_hover_text("Drag to adjust or click to type the bit width")
}
pub(super) fn caption(ui: &mut Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .size(DATA_TEXT_SIZE)
            .color(ui.visuals().text_color()),
    );
}
