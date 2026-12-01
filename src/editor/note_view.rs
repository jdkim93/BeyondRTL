//! Canvas annotations for the currently selected occurrence and note.
use super::*;
use crate::notes::{NoteEntry, Notes, Part, Target};
use std::collections::BTreeSet;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum NoteKind {
    Function,
    Verification,
}

impl NoteKind {
    pub fn entries(self, notes: &Notes) -> &[NoteEntry] {
        match self {
            Self::Function => &notes.functions,
            Self::Verification => &notes.checks,
        }
    }
    fn letter(self) -> &'static str {
        match self {
            Self::Function => "F",
            Self::Verification => "V",
        }
    }
    fn color(self, pending: bool) -> Color32 {
        match self {
            Self::Function if pending => Color32::from_rgb(215, 109, 36),
            Self::Function => Color32::from_rgb(47, 117, 184),
            Self::Verification => Color32::from_rgb(133, 86, 176),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct NoteView {
    pub owner: Id,
    pub kind: NoteKind,
    pub entry: Option<usize>,
}

fn badge_rect(r: Rect, zoom: f32, kind: NoteKind, has_checks: bool) -> Rect {
    let offset = if kind == NoteKind::Function && has_checks {
        22.
    } else {
        0.
    };
    Rect::from_min_size(
        pos2(r.right() - (25. + offset) * zoom, r.top() + 4. * zoom),
        Vec2::splat(18. * zoom),
    )
}

pub(super) fn badges(
    ui: &Ui,
    painter: &Painter,
    r: Rect,
    zoom: f32,
    owner: Id,
    notes: &Notes,
) -> Option<NoteView> {
    let mut selected = None;
    let count = notes
        .functions
        .iter()
        .flat_map(|n| &n.body)
        .filter_map(|p| match p {
            Part::Pending(s) => Some(s),
            _ => None,
        })
        .collect::<BTreeSet<_>>()
        .len();
    for kind in [NoteKind::Function, NoteKind::Verification] {
        if kind.entries(notes).is_empty() {
            continue;
        }
        let area = badge_rect(r, zoom, kind, !notes.checks.is_empty());
        let pending = kind == NoteKind::Function && count > 0;
        painter.rect_filled(area, 3., kind.color(pending));
        painter.text(
            area.center(),
            Align2::CENTER_CENTER,
            kind.letter(),
            FontId::monospace(13. * zoom),
            Color32::WHITE,
        );
        if pending {
            painter.circle_filled(
                area.right_top(),
                2.8 * zoom,
                Color32::from_rgb(255, 196, 96),
            );
        }
        let hover = format!(
            "{} function notes · {} verification notes · {} unimplemented",
            notes.functions.len(),
            notes.checks.len(),
            count
        );
        if ui
            .interact(
                area,
                ui.id().with(("note_badge", owner, kind.letter())),
                Sense::click(),
            )
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(hover)
            .clicked()
        {
            selected = Some(NoteView {
                owner,
                kind,
                entry: None,
            });
        }
    }
    selected
}

impl Editor {
    pub(super) fn note_curves(&self, painter: &Painter, origin: Pos2) {
        let Some(view) = self.note_view else { return };
        if self.selected != Some(view.owner)
            || self.line.is_some()
            || !self.properties
            || self.section != inspector::Section::Notes
            || self.project.review.hidden_blocks.contains(&view.owner)
        {
            return;
        }
        let Some(notes) = self.project.notes.get(&view.owner) else {
            return;
        };
        let Some(entry) = view.entry.and_then(|i| view.kind.entries(notes).get(i)) else {
            return;
        };
        let start = badge_rect(
            self.screen_block(view.owner, origin),
            self.zoom,
            view.kind,
            !notes.checks.is_empty(),
        )
        .center();
        let mut seen = BTreeSet::new();
        for part in &entry.body {
            let Part::Reference { target, .. } = part else {
                continue;
            };
            let (id, pin) = match *target {
                Target::Port(p) => (view.owner, Some(p)),
                Target::LocalPin(e) => (e.instance, Some(e.port)),
                Target::LocalInstance(id) if id != view.owner => (id, None),
                _ => continue,
            };
            if !self.project.instances.contains_key(&id)
                || self.project.review.hidden_blocks.contains(&id)
                || !seen.insert((id, pin))
            {
                continue;
            }
            let end = if let Some(port) = pin {
                let e = End { instance: id, port };
                if self.project.port(e).is_none() || self.project.review.hidden_signals.contains(&e)
                {
                    continue;
                }
                self.pin(e, origin)
            } else {
                let rect = self.screen_block(id, origin);
                if rect.center().x >= start.x {
                    rect.left_center()
                } else {
                    rect.right_center()
                }
            };
            let bend = (end - start).length().mul_add(0.18, 12.).min(110.);
            let control = (start + (end - start) * 0.5) - vec2(0., bend);
            let points: Vec<_> = (0..=40)
                .map(|i| {
                    let t = i as f32 / 40.;
                    start.lerp(control, t).lerp(control.lerp(end, t), t)
                })
                .collect();
            let color = view.kind.color(false).gamma_multiply(0.65);
            painter.extend(Shape::dashed_line(
                &points,
                Stroke::new(1.25, color),
                4.,
                4.,
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badge_clicks_open_the_matching_list_and_curves_use_only_selected_local_targets() {
        let mut e = Editor::with_project(Project::example());
        let wire = e.project.connections[0].clone();
        let owner = wire.from.instance;
        let receiver = wire.to.instance;
        let reference = |target| Part::Reference {
            target,
            label: "saved label".into(),
        };
        let pending = Part::Pending("modules.future".into());
        let notes = e.project.notes.get_mut(&owner).unwrap();
        notes.functions = vec![
            vec![reference(Target::LocalInstance(receiver)), pending.clone()].into(),
            vec![reference(Target::Child(receiver)), pending].into(),
        ];
        notes.checks = vec![vec![reference(Target::LocalPin(wire.to))].into()];
        let ctx = Context::default();
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(900., 600.));
        let frame = |e: &mut Editor, events| {
            ctx.run(
                RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default()
                        .frame(Frame::NONE)
                        .show(ctx, |ui| e.canvas(ui));
                },
            )
        };
        let draw = frame(&mut e, vec![]);
        for kind in [NoteKind::Function, NoteKind::Verification] {
            let area = badge_rect(e.screen_block(owner, Pos2::ZERO), e.zoom, kind, true);
            assert!(draw.shapes.iter().any(|s| matches!(&s.shape, Shape::Rect(r) if r.rect==area && r.fill==kind.color(kind==NoteKind::Function))));
            let pos = area.center();
            for pressed in [true, false] {
                frame(
                    &mut e,
                    vec![
                        Event::PointerMoved(pos),
                        Event::PointerButton {
                            pos,
                            button: PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                );
            }
            let view = e.note_view.unwrap();
            assert!(view.kind == kind && view.owner == owner && view.entry.is_none());
        }
        let overlay_count = |e: &Editor| {
            ctx.run(
                RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    let p = ctx.layer_painter(LayerId::background());
                    e.note_curves(&p, Pos2::ZERO);
                },
            )
            .shapes
            .into_iter()
            .filter(|s| matches!(s.shape, Shape::LineSegment { .. }))
            .count()
        };
        for (kind, index, visible) in [
            (NoteKind::Function, 0, true),
            (NoteKind::Function, 1, false),
            (NoteKind::Verification, 0, true),
        ] {
            e.note_view = Some(NoteView {
                owner,
                kind,
                entry: Some(index),
            });
            assert_eq!(overlay_count(&e) > 0, visible);
        }
        e.project.review.hidden_blocks.insert(receiver);
        assert_eq!(overlay_count(&e), 0);
    }
}
