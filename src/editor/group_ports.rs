//! Per-instance projection of collapsed signal groups. No synthetic design ports.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Layout {
    pub blocks: BTreeMap<Id, Columns>,
    pub wires: BTreeMap<Id, [Id; 2]>,
    pub hidden: BTreeMap<End, Id>,
}
#[derive(Default)]
pub(super) struct Columns {
    pub rows: [usize; 2],
    pub regular: BTreeMap<Id, usize>,
    pub groups: BTreeMap<Id, Socket>,
    pub width: f32,
}
pub(super) struct Socket {
    pub output: bool,
    pub both: bool,
    pub row: usize,
}
impl Socket {
    pub fn point(&self, rect: Rect) -> Pos2 {
        pos2(
            if self.output {
                rect.right()
            } else {
                rect.left()
            },
            rect.top() + FIRST_PIN + ROW * self.row as f32,
        )
    }
}

impl Layout {
    pub fn build(p: &Project, selected: Option<Line>) -> Self {
        let mut view = Self::default();
        if p.groups.is_empty() {
            return view;
        }
        let mut directions = BTreeMap::<Id, [bool; 2]>::new();
        let mut visible = BTreeSet::new();
        let mut keep = BTreeSet::new();
        let mut expanded = BTreeSet::new();
        for wire in &p.connections {
            let Some((id, g)) = wire.group.and_then(|id| p.groups.get(&id).map(|g| (id, g))) else {
                keep.extend([wire.from, wire.to]);
                continue;
            };
            if !g.collapsed || g.blocks.iter().any(|&b| p.folded_member(b)) {
                expanded.insert(id);
                keep.extend([wire.from, wire.to]);
                continue;
            }
            directions.entry(id).or_default()[usize::from(wire.from.instance == g.blocks[1])] =
                true;
            if !p.review.hidden_signals.contains(&wire.from) {
                visible.insert(id);
            }
            if selected == Some(Line::Signal(wire.from)) {
                keep.extend([wire.from, wire.to]);
            }
            for end in [wire.from, wire.to] {
                view.hidden.insert(end, id);
            }
        }
        for (&id, g) in &p.groups {
            let dirs = directions.get(&id);
            if dirs.is_some() && !visible.contains(&id) {
                continue;
            }
            if expanded.contains(&id) {
                continue;
            }
            if g.blocks
                .iter()
                .any(|b| p.review.hidden_blocks.contains(b) || p.folded_member(*b))
            {
                continue;
            }
            // Draft groups follow creation order. Bidirectional groups use
            // opposite facing sockets, without implying a driver direction.
            let both = dirs == Some(&[true, true]);
            let mut pair = g.blocks;
            if dirs == Some(&[false, true]) || both && p.layout[&pair[0]][0] > p.layout[&pair[1]][0]
            {
                pair.swap(0, 1);
            }
            view.wires.insert(id, pair);
            for (i, block) in pair.into_iter().enumerate() {
                view.blocks.entry(block).or_default().groups.insert(
                    id,
                    Socket {
                        output: i == 0,
                        both,
                        row: 0,
                    },
                );
            }
        }
        view.hidden
            .retain(|e, g| view.wires.contains_key(g) && !keep.contains(e));
        for (&instance, cols) in &mut view.blocks {
            let def = &p.definitions[&p.instances[&instance].definition];
            let mut widths = [Vec::new(), Vec::new()];
            for port in &def.ports {
                if view.hidden.contains_key(&End {
                    instance,
                    port: port.id,
                }) {
                    continue;
                }
                let col = &mut widths[usize::from(port.output)];
                cols.regular.insert(port.id, col.len());
                col.push(port.diagram_label_width());
            }
            for (&id, socket) in &mut cols.groups {
                let col = &mut widths[usize::from(socket.output)];
                socket.row = col.len();
                col.push(14. + 7.5 * p.groups[&id].name.chars().count() as f32);
            }
            cols.rows = [widths[0].len(), widths[1].len()];
            cols.width = crate::model::Definition::MIN_WIDTH;
            for (i, col) in widths.iter().enumerate() {
                for (row, label) in col.iter().enumerate() {
                    cols.width = cols.width.max(if row < cols.rows[1 - i] {
                        label * 2.
                    } else {
                        label + 14.
                    });
                }
            }
        }
        view
    }
}
impl Editor {
    pub(super) fn group_socket(&self, id: Id, group: Id) -> Pos2 {
        self.group_layout.blocks[&id].groups[&group].point(self.block_rect(id))
    }
    pub(super) fn draw_group_ports(
        &self,
        ui: &mut Ui,
        painter: &Painter,
        instance: Id,
        origin: Pos2,
        interactive: bool,
    ) -> Option<(Id, bool)> {
        let cols = self.group_layout.blocks.get(&instance)?;
        let colors = self.theme.palette();
        let mut clicked = None;
        let bounds = self.screen_block(instance, origin);
        for (&id, socket) in &cols.groups {
            let pos = origin + self.group_socket(instance, id).to_vec2() * self.zoom;
            let name = &self.project.groups[&id].name;
            let selected = self.line == Some(Line::Group(id));
            let ink = if selected { colors.trace } else { colors.group };
            if socket.both {
                block_symbols::inout(painter, pos, self.zoom, ink, colors.body);
            } else {
                block_symbols::port(painter, pos, self.zoom, socket.output, ink, colors.body);
            }
            let mut area = Rect::from_center_size(pos, Vec2::splat(18. * self.zoom));
            if self.zoom >= 0.55 || selected {
                let (offset, align) = if socket.output {
                    (-10., Align2::RIGHT_CENTER)
                } else {
                    (10., Align2::LEFT_CENTER)
                };
                let mut clip = bounds;
                if socket.row < cols.rows[usize::from(!socket.output)] {
                    if socket.output {
                        clip.min.x = bounds.center().x + 1.
                    } else {
                        clip.max.x = bounds.center().x - 1.
                    }
                }
                let label = painter
                    .with_clip_rect(clip.intersect(painter.clip_rect()))
                    .text(
                        pos + vec2(offset * self.zoom, 0.),
                        align,
                        name,
                        FontId::monospace(inspector_style::DATA_TEXT_SIZE * self.zoom),
                        ink,
                    );
                area = area.union(label.intersect(clip));
            }
            if interactive {
                let hit = ui
                    .interact(
                        area,
                        ui.id().with(("group_socket", instance, id)),
                        Sense::click(),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand);
                if hit.clicked() {
                    clicked = Some((id, hit.double_clicked()));
                }
            }
        }
        clicked
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_labels_at_both_ends_scale_and_expand_without_design_changes() {
        let mut p = Project::empty();
        let a = p.place(Kind::Module, [50., 100.]);
        let b = p.place(Kind::Module, [550., 100.]);
        let group = p.create_group(a, b).unwrap();
        p.groups.get_mut(&group).unwrap().name = "ctrl".into();
        p.new_member(group, false, "req", 1).unwrap();
        p.new_member(group, true, "ack", 1).unwrap();
        let mut e = Editor::with_project(p.clone());
        let ctx = Context::default();
        for zoom in [1., 0.75] {
            e.zoom = zoom;
            let raw = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000., 600.))),
                ..Default::default()
            };
            let frame = ctx.run(raw, |ctx| {
                CentralPanel::default()
                    .frame(Frame::NONE)
                    .show(ctx, |ui| e.canvas(ui));
            });
            let labels = frame
                .shapes
                .iter()
                .filter_map(|item| match &item.shape {
                    Shape::Text(t) if t.galley.text().starts_with("ctrl") => Some(t),
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert_eq!(labels.len(), 2);
            for t in labels {
                assert_eq!(t.galley.text(), "ctrl");
                assert_eq!(
                    t.galley.job.sections[0].format.font_id.size,
                    inspector_style::DATA_TEXT_SIZE * zoom
                );
                assert!((t.pos.y + t.galley.size().y / 2. - (100. + FIRST_PIN) * zoom).abs() < 2.);
            }
            assert_eq!(e.group_layout.hidden.len(), 4);
            assert!(e.group_layout.blocks[&a].groups[&group].both);
            assert!(e.project == p);
        }
        e.expand_signal_group(group);
        let view = Layout::build(&e.project, None);
        assert!(view.hidden.is_empty() && view.wires.is_empty());
        assert!(p.connections == e.project.connections);
    }

    #[test]
    fn reverse_draft_fanout_and_hidden_group_ports() {
        let mut p = Project::empty();
        let a = p.place(Kind::Module, [50., 100.]);
        let b = p.place(Kind::Module, [550., 100.]);
        let c = p.place(Kind::Module, [800., 100.]);
        let g = p.create_group(a, b).unwrap();
        let other = p.create_group(b, a).unwrap();
        p.new_member(g, true, "response", 1).unwrap();
        let mut view = Layout::build(&p, None);
        assert_eq!(view.wires[&g], [b, a]);
        assert_eq!(view.wires[&other], [b, a]);
        assert_ne!(
            view.blocks[&a].groups[&g].row,
            view.blocks[&a].groups[&other].row
        );
        let from = p.connections[0].from;
        let sink = End {
            instance: c,
            port: p.add_port(c, false),
        };
        p.connect(from, sink).unwrap();
        view = Layout::build(&p, None);
        assert!(!view.hidden.contains_key(&from));
        assert!(view.blocks[&b].regular.contains_key(&from.port));
        p.review.hidden_signals.insert(from);
        view = Layout::build(&p, None);
        assert!(!view.wires.contains_key(&g));
        assert!(view.wires.contains_key(&other));
    }
}
