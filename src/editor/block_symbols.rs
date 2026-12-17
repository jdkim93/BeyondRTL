use super::*;
use crate::{model::BlockRole, theme::Palette};

pub(super) const HEADER_HEIGHT: f32 = 51.;

pub(super) fn header(
    painter: &Painter,
    rect: Rect,
    zoom: f32,
    colors: &Palette,
    role: BlockRole,
    name: &str,
    detail: Option<&str>,
) {
    let (icon, label, (ink, tint)) = match role {
        BlockRole::Design(kind) | BlockRole::Auxiliary(kind) => {
            let (icon, label, pair) = match kind {
                Kind::Module => (Icon::Chip, "MODULE", colors.module),
                Kind::Combi => (Icon::Gate, "COMBI", colors.combi),
                Kind::Sequential => (Icon::Register, "SEQUENTIAL", colors.seq),
            };
            (
                icon,
                label,
                if matches!(role, BlockRole::Auxiliary(_)) {
                    colors.auxiliary
                } else {
                    pair
                },
            )
        }
        BlockRole::LogicGroup => (Icon::LogicBlock, "LOGIC GROUP", colors.logic_group),
        BlockRole::Boundary => (Icon::Port, "MODULE PORTS", colors.boundary),
        BlockRole::Constants => (Icon::Gate, "CONSTANTS", colors.auxiliary),
    };
    let top = rect.min;
    let header = Rect::from_min_max(top, pos2(rect.right(), top.y + HEADER_HEIGHT * zoom));
    let painter = painter.with_clip_rect(header.intersect(painter.clip_rect()));
    let radius = (5. * zoom).round() as u8;
    painter.rect_filled(
        header.shrink(zoom.min(1.)),
        CornerRadius {
            nw: radius,
            ne: radius,
            sw: 0,
            se: 0,
        },
        tint,
    );
    icon.paint(
        &painter,
        Rect::from_min_size(top + vec2(12., 6.) * zoom, Vec2::splat(15. * zoom)),
        ink,
    );
    painter.text(
        top + vec2(33., 7.) * zoom,
        Align2::LEFT_TOP,
        detail.unwrap_or(label),
        FontId::proportional(10.5 * zoom),
        ink,
    );
    painter.text(
        top + vec2(12., 24.) * zoom,
        Align2::LEFT_TOP,
        name,
        FontId::monospace(17. * zoom),
        colors.text,
    );
}

pub(super) fn port_radius(zoom: f32) -> f32 {
    (3.8 * zoom).clamp(1.5, 10.)
}

pub(super) fn port(
    painter: &Painter,
    at: Pos2,
    zoom: f32,
    output: bool,
    ink: Color32,
    body: Color32,
) -> f32 {
    let radius = port_radius(zoom);
    painter.circle(
        at,
        radius,
        if output { ink } else { body },
        Stroke::new(1.5, ink),
    );
    radius
}

pub(super) fn inout(painter: &Painter, pos: Pos2, zoom: f32, color: Color32, fill: Color32) -> f32 {
    let size = (5. * zoom).max(2.);
    painter.add(Shape::convex_polygon(
        vec![
            pos + vec2(-size, 0.),
            pos + vec2(0., -size),
            pos + vec2(size, 0.),
            pos + vec2(0., size),
        ],
        fill,
        Stroke::new(1.5, color),
    ));
    size
}
