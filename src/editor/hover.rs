//! Drawing-tool previews only paint: click handling owns all model changes.
use super::*;
use crate::{model::Definition, theme::Palette};

pub(super) fn click_cursor(ctx: &Context) {
    if ctx.output(|o| o.cursor_icon) != CursorIcon::Default {
        return;
    }
    let hovered = ctx.interaction_snapshot(|s| s.hovered.clone());
    if hovered.iter().any(|id| {
        ctx.read_response(*id).is_some_and(|r| {
            r.enabled() && r.hovered() && r.sense.senses_click() && !r.sense.senses_drag()
        })
    }) {
        ctx.set_cursor_icon(CursorIcon::PointingHand);
    }
}

pub(super) fn placement(p: &Painter, at: Pos2, zoom: f32, tool: Tool, colors: &Palette) {
    let (name, ink) = match tool {
        Tool::Hsr => ("$HSR", colors.hsr.0),
        Tool::LogicBlock => ("Logic Block", colors.logic_group.0),
        Tool::Place(Kind::Module) => ("Module", colors.module.0),
        Tool::Place(Kind::Combi) => ("Combi", colors.combi.0),
        Tool::Place(Kind::Sequential) => ("Sequential", colors.seq.0),
        _ => return,
    };
    let bounds = Rect::from_min_size(at, vec2(Definition::MIN_WIDTH, FIRST_PIN + 18.) * zoom);
    p.rect(
        bounds,
        4.,
        ink.gamma_multiply(0.12),
        Stroke::new(1.5, ink),
        StrokeKind::Inside,
    );
    label(p, at + vec2(10., 8.), &format!("+ {name}"), colors);
}

pub(super) fn port(
    p: &Painter,
    r: Rect,
    mouse: Pos2,
    zoom: f32,
    def: &Definition,
    colors: &Palette,
) {
    let output = mouse.x >= r.center().x;
    let rows = def.ports.iter().filter(|q| q.output == output).count();
    let mut preview = def.clone();
    preview.ports.push(crate::model::Port {
        real_type: None,
        id: 0,
        name: String::new(),
        width: 1,
        output,
        rtl_gap: None,
        review_io: None,
        review_incomplete: false,
        rtl_pruned: false,
        rtl_range: None,
        rtl_span: None,
    });
    let width = preview.diagram_width() * zoom;
    let at = pos2(
        r.left() + if output { width } else { 0. },
        r.top() + (FIRST_PIN + ROW * rows as f32) * zoom,
    );
    let bounds = Rect::from_min_max(
        r.min,
        pos2(r.left() + width, r.bottom().max(at.y + 18. * zoom)),
    );
    let half = if output {
        Rect::from_min_max(pos2(bounds.center().x, bounds.top()), bounds.max)
    } else {
        Rect::from_min_max(bounds.min, pos2(bounds.center().x, bounds.bottom()))
    };
    let ink = colors.combi.0;
    p.rect_filled(half, 2., ink.gamma_multiply(0.12));
    p.rect_stroke(bounds, 4., Stroke::new(1.5, ink), StrokeKind::Inside);
    p.circle(at, 6., colors.body, Stroke::new(2., ink));
    p.line_segment([at - vec2(3., 0.), at + vec2(3., 0.)], Stroke::new(1., ink));
    p.line_segment([at - vec2(0., 3.), at + vec2(0., 3.)], Stroke::new(1., ink));
    label(
        p,
        mouse + vec2(13., 16.),
        if output {
            "+ Output port"
        } else {
            "+ Input port"
        },
        colors,
    );
}
fn label(p: &Painter, at: Pos2, text: &str, colors: &Palette) {
    let galley = p.layout_no_wrap(text.into(), FontId::proportional(13.), colors.text);
    let size = galley.size() + vec2(12., 6.);
    let clip = p.clip_rect();
    let at = pos2(
        at.x.min(clip.right() - size.x).max(clip.left()),
        at.y.min(clip.bottom() - size.y).max(clip.top()),
    );
    p.rect(
        Rect::from_min_size(at, size),
        3.,
        colors.body,
        Stroke::new(1., colors.wire),
        StrokeKind::Inside,
    );
    p.galley(at + vec2(6., 3.), galley, colors.text);
}

#[cfg(test)]
mod tests {
    use super::*;
    fn frame(ctx: &Context, e: &mut Editor, events: Vec<Event>) -> FullOutput {
        ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900., 600.))),
                events,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default()
                    .frame(Frame::NONE)
                    .show(ctx, |ui| e.canvas(ui));
            },
        )
    }
    fn label_visible(output: &FullOutput, label: &str) -> bool {
        output
            .shapes
            .iter()
            .any(|s| matches!(&s.shape,Shape::Text(t) if t.galley.text()==label))
    }
    #[test]
    fn insertion_previews_follow_pointer_without_editing_and_commit_the_shown_side() {
        let ctx = Context::default();
        let mut e = Editor::with_project(Project::example());
        let initial = e.project.clone();
        let owner = *initial.instances.keys().next().unwrap();
        frame(&ctx, &mut e, vec![]);
        e.choose(Tool::Place(Kind::Module));
        let blank = pos2(650., 300.);
        let out = frame(&ctx, &mut e, vec![Event::PointerMoved(blank)]);
        assert_eq!(out.platform_output.cursor_icon, CursorIcon::Crosshair);
        assert!(label_visible(&out, "+ Module"));
        e.choose(Tool::Port);
        let r = e.block_rect(owner);
        let left = r.left_center() + vec2(16., 0.);
        let right = r.right_center() - vec2(16., 0.);
        for (point, label) in [(left, "+ Input port"), (right, "+ Output port")] {
            let out = frame(&ctx, &mut e, vec![Event::PointerMoved(point)]);
            assert_eq!(out.platform_output.cursor_icon, CursorIcon::Crosshair);
            assert!(label_visible(&out, label));
        }
        let out = frame(&ctx, &mut e, vec![Event::PointerMoved(blank)]);
        assert_eq!(out.platform_output.cursor_icon, CursorIcon::NotAllowed);
        assert!(!label_visible(&out, "+ Output port"));
        assert!(e.project == initial);
        for pressed in [true, false] {
            frame(
                &ctx,
                &mut e,
                vec![
                    Event::PointerMoved(right),
                    Event::PointerButton {
                        pos: right,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
        let ports = &e.project.definitions[&initial.instances[&owner].definition].ports;
        assert_eq!(ports.len(), 2);
        assert!(ports.last().unwrap().output);
    }
    #[test]
    fn connection_cursor_distinguishes_free_and_driven_inputs() {
        let ctx = Context::default();
        let mut e = Editor::with_project(Project::example());
        let wire = e.project.connections[0].clone();
        let at = e.world_pin(wire.to);
        e.choose(Tool::Wire);
        e.first = Some(wire.from);
        frame(&ctx, &mut e, vec![]);
        let out = frame(&ctx, &mut e, vec![Event::PointerMoved(at)]);
        assert_eq!(out.platform_output.cursor_icon, CursorIcon::NotAllowed);
        e.project.connections.clear();
        let out = frame(&ctx, &mut e, vec![Event::PointerMoved(at)]);
        assert_eq!(out.platform_output.cursor_icon, CursorIcon::PointingHand);
        assert!(e.project.connections.is_empty());
    }
}
