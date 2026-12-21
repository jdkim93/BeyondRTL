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
    if !painter.clip_rect().is_positive() {
        return;
    }
    if zoom * painter.ctx().pixels_per_point() < 0.30 {
        // Below five pixels a name is illegible. Keep the type band.
        let mut band = Mesh::default();
        band.add_colored_rect(header.shrink(zoom), tint);
        painter.add(Shape::mesh(band));
        return;
    }
    let radius = (5. * zoom).round() as u8;
    #[cfg(feature = "software")]
    let cached = super::sprites::panel(&painter, header.shrink(zoom.min(1.)), radius, tint, None);
    #[cfg(not(feature = "software"))]
    let cached = false;
    if !cached {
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
    }
    icon.paint(
        &painter,
        Rect::from_min_size(top + vec2(12., 6.) * zoom, Vec2::splat(15. * zoom)),
        ink,
    );
    self::label(
        &painter,
        top + vec2(33., 7.) * zoom,
        Align2::LEFT_TOP,
        detail.unwrap_or(label),
        FontId::proportional(10.5 * zoom),
        ink,
    );
    self::label(
        &painter,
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
    #[cfg(feature = "software")]
    {
        // Two tinted quads share one circular alpha mask across all ports.
        let ctx = painter.ctx();
        let id = eframe::egui::Id::new("diagram_port_mask");
        let mask = ctx
            .data(|d| d.get_temp::<TextureHandle>(id))
            .unwrap_or_else(|| {
                let mut image = ColorImage::new([32, 32], Color32::TRANSPARENT);
                for y in 0..32 {
                    for x in 0..32 {
                        let dist = vec2(x as f32 - 15.5, y as f32 - 15.5).length();
                        image[(x, y)] = Color32::WHITE.gamma_multiply((15.5 - dist).clamp(0., 1.));
                    }
                }
                let texture = ctx.load_texture("diagram port", image, TextureOptions::LINEAR);
                ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
                texture
            });
        let disk = |r: f32, col| {
            let rect = Rect::from_center_size(at, Vec2::splat(r * 32. / 15.));
            painter.image(
                mask.id(),
                rect,
                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                col,
            );
        };
        disk(radius + 0.75, ink);
        if !output {
            disk(radius - 0.75, body);
        }
    }
    #[cfg(not(feature = "software"))]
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

/// The same compact symbol on the diagram and in Trace. Preserve the name
/// when readable and leave the selected block's regular header intact.
pub(super) fn moving_block(
    painter: &Painter,
    body: Rect,
    zoom: f32,
    fill: Color32,
    edge: Color32,
    ink: Color32,
    name: impl FnOnce() -> String,
) {
    let mut outline = Mesh::default();
    outline.add_colored_rect(body, edge);
    if body.shrink(1.).is_positive() {
        outline.add_colored_rect(body.shrink(1.), fill);
    }
    painter.add(Shape::mesh(outline));
    if zoom * painter.ctx().pixels_per_point() >= 0.45 {
        let label = Rect::from_min_max(
            body.min,
            pos2(body.right(), body.top() + HEADER_HEIGHT * zoom),
        );
        if label.intersects(painter.clip_rect()) {
            painter
                .with_clip_rect(label.intersect(painter.clip_rect()))
                .text(
                    body.min + vec2(12., 24.) * zoom,
                    Align2::LEFT_TOP,
                    name(),
                    FontId::monospace(17. * zoom),
                    ink,
                );
        }
    }
}

pub(super) fn moving_port(
    painter: &Painter,
    at: Pos2,
    zoom: f32,
    output: bool,
    ink: Color32,
    body: Color32,
) -> f32 {
    let radius = port_radius(zoom);
    let r = Rect::from_center_size(at, Vec2::splat(2. * radius));
    let mut mesh = Mesh::default();
    mesh.add_colored_rect(r, ink);
    if !output {
        mesh.add_colored_rect(r.shrink(1.), body);
    }
    painter.add(Shape::mesh(mesh));
    radius
}
pub(super) fn body(p: &Painter, r: Rect, radius: u8, fill: Color32, line: Color32) {
    #[cfg(feature = "software")]
    if super::sprites::panel(p, r, radius, fill, Some(line)) {
        return;
    }
    p.rect(r, radius, fill, Stroke::new(1., line), StrokeKind::Inside);
}
pub(super) fn label(
    p: &Painter,
    pos: Pos2,
    align: Align2,
    text: &str,
    font: FontId,
    color: Color32,
) {
    #[cfg(feature = "software")]
    if super::sprites::label(p, pos, align, text, font.clone(), color) {
        return;
    }
    p.text(pos, align, text, font, color);
}
