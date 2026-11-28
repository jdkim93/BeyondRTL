//! Local visual language for the inspector. Inputs are inset, commands use a
//! raised blue-grey surface, and informational labels sit directly on the panel.
use eframe::egui::*;

pub(super) const PANEL: Color32 = Color32::from_rgb(40, 46, 54);
const INPUT: Color32 = Color32::from_rgb(18, 25, 33);
const EDGE: Color32 = Color32::from_rgb(116, 136, 155);
pub(super) const MUTED: Color32 = Color32::from_rgb(184, 197, 209);
pub(super) const ACCENT: Color32 = Color32::from_rgb(139, 207, 249);
const INK: Color32 = Color32::from_rgb(239, 245, 250);

pub(super) fn apply(ui: &mut Ui) {
    let s = ui.style_mut();
    s.spacing.button_padding = vec2(9., 5.);
    s.spacing.item_spacing = vec2(7., 6.);
    s.spacing.interact_size.y = 26.;
    let v = &mut s.visuals;
    v.override_text_color = None;
    v.hyperlink_color = ACCENT;
    v.extreme_bg_color = INPUT;
    v.selection.bg_fill = Color32::from_rgb(48, 85, 115);
    v.selection.stroke = Stroke::new(1.5, ACCENT);
    v.widgets.noninteractive.fg_stroke.color = MUTED;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1., Color32::from_rgb(69, 80, 92));
    for (widget, fill, border) in [
        (&mut v.widgets.inactive, Color32::from_rgb(61, 79, 96), EDGE),
        (
            &mut v.widgets.hovered,
            Color32::from_rgb(76, 101, 123),
            ACCENT,
        ),
        (
            &mut v.widgets.active,
            Color32::from_rgb(54, 82, 105),
            ACCENT,
        ),
    ] {
        widget.weak_bg_fill = fill;
        widget.bg_fill = fill;
        widget.bg_stroke = Stroke::new(1., border);
        widget.fg_stroke = Stroke::new(1., INK);
        widget.corner_radius = CornerRadius::same(4);
        widget.expansion = 0.;
    }
}

pub(super) fn outline(ui: &Ui, r: &Response) {
    let (width, color) = if r.has_focus() {
        (1.7, ACCENT)
    } else if r.hovered() {
        (1., ACCENT)
    } else {
        (1., EDGE)
    };
    ui.painter()
        .rect_stroke(r.rect, 4., Stroke::new(width, color), StrokeKind::Inside);
}
pub(super) fn name_field(ui: &mut Ui, text: &mut String, width: f32) -> Response {
    ui.add(
        TextEdit::singleline(text)
            .desired_width(width)
            .min_size(vec2(0., 26.))
            .margin(Margin::symmetric(7, 4))
            .text_color(INK)
            .background_color(INPUT),
    )
}
pub(super) fn bit_width(ui: &mut Ui, width: &mut u16) -> Response {
    let unit = if *width == 1 { " bit" } else { " bits" };
    let r = ui
        .scope(|ui| {
            // DragValue uses button visuals while dragging and TextEdit when typing.
            let widgets = &mut ui.visuals_mut().widgets;
            for w in [
                &mut widgets.inactive,
                &mut widgets.hovered,
                &mut widgets.active,
            ] {
                w.weak_bg_fill = INPUT;
                w.bg_fill = INPUT;
            }
            ui.add_sized(
                [65., 26.],
                DragValue::new(width).range(1..=65535).suffix(unit),
            )
        })
        .inner;
    outline(ui, &r);
    r.on_hover_text("Drag to adjust or click to type the bit width")
}
pub(super) fn caption(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(11.).color(MUTED));
}
