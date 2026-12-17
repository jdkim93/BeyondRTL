//! The tree addresses occurrences by their complete instance path. Two instances
//! of one module can therefore be expanded and opened independently.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct Target {
    pub(super) module: Vec<Id>,
    pub(super) block: Option<Id>,
}

pub(super) struct HierarchyTree {
    expanded: BTreeSet<Vec<Id>>,
    search: String,
    pub(super) show_removed: bool,
    sequential: bool,
    logic: bool,
    unfold: Option<Id>,
    pub(super) target: Option<Target>,
}

impl Default for HierarchyTree {
    fn default() -> Self {
        Self {
            expanded: BTreeSet::from([vec![]]),
            search: String::new(),
            show_removed: true,
            sequential: false,
            logic: false,
            unfold: None,
            target: None,
        }
    }
}

impl HierarchyTree {
    pub(super) fn expand_path(&mut self, path: &[Id]) {
        for depth in 0..=path.len() {
            self.expanded.insert(path[..depth].to_vec());
        }
    }
}

struct Row {
    path: Vec<Id>,
    kind: Kind,
    name: String,
    definition: String,
    expandable: bool,
    opens_module: bool,
    group: bool,
    member: bool,
}

impl Editor {
    pub(super) fn module_path(&self) -> Vec<Id> {
        let mut path = vec![];
        let mut e = self;
        while let Some((parent, _, _, id)) = &e.parent {
            path.push(*id);
            e = parent;
        }
        path.reverse();
        path
    }

    pub(super) fn open_tree_target(&mut self, target: Target) {
        let current = self.module_path();
        let shared = current
            .iter()
            .zip(&target.module)
            .take_while(|(a, b)| a == b)
            .count();
        for _ in shared..current.len() {
            self.leave_module();
        }
        for &id in &target.module[shared..] {
            self.enter_module(id, None);
        }
        self.tree.expand_path(&target.module);
        if let Some(id) = target.block {
            if self.tree.unfold.take() == Some(id) {
                self.set_group_open(id, true);
                self.locate_block(id);
                self.navigation = Some(Navigate::Instance(id));
            } else {
                self.locate_block(id);
            }
        }
    }

    fn locate_block(&mut self, id: Id) {
        if let Some(host) = self.project.logic_owner(id) {
            self.set_group_open(host, true);
        }
        self.selected = Some(id);
        self.line = None;
        self.focus_port = None;
        if self.project.review.hidden_blocks.contains(&id) {
            self.message = format!(
                "{} is hidden in this drawing",
                self.project.instances[&id].name
            );
        } else {
            self.navigation = Some(Navigate::Reveal(id));
        }
    }

    pub(super) fn signal_group_tree(&mut self, ui: &mut Ui, query: &str) {
        if self.project.groups.is_empty() {
            return;
        }
        ui.separator();
        let key = (self.trail_id(), self.module_path());
        let header =
            CollapsingHeader::new(format!("Signal groups ({})", self.project.groups.len()))
                .id_salt(("signal-groups", &key))
                .default_open(false);
        header
            .open((!query.is_empty()).then_some(true))
            .show(ui, |ui| {
                let mut members = BTreeMap::<Id, Vec<_>>::new();
                for w in &self.project.connections {
                    if let Some(group) = w.group {
                        members.entry(group).or_default().push(w);
                    }
                }
                for (&id, g) in &self.project.groups {
                    if !g.name.to_lowercase().contains(query) {
                        continue;
                    }
                    let mut state =
                        eframe::egui::collapsing_header::CollapsingState::load_with_default_open(
                            ui.ctx(),
                            ui.make_persistent_id(("signal-members", &key, id)),
                            false,
                        );
                    let rows = members.get(&id);
                    let header = ui.horizontal(|ui| {
                        if rows.is_some() {
                            state.show_toggle_button(
                                ui,
                                eframe::egui::collapsing_header::paint_default_icon,
                            );
                        }
                        Icon::Bundle.mark(ui, 15.);
                        if ui
                            .selectable_label(self.line == Some(Line::Group(id)), &g.name)
                            .clicked()
                        {
                            self.line = Some(Line::Group(id));
                            self.selected = None;
                            if !self.properties_manual {
                                self.properties = true;
                            }
                        }
                    });
                    let mut selection = None;
                    state.show_body_indented(&header.response, ui, |ui| {
                        for w in rows.into_iter().flatten() {
                            if ui
                                .link(format!(
                                    "{} → {}",
                                    self.end_label(w.from),
                                    self.end_label(w.to)
                                ))
                                .clicked()
                            {
                                selection = Some(w.from);
                            }
                        }
                    });
                    if let Some(e) = selection {
                        self.line = Some(Line::Signal(e));
                        self.selected = None;
                    }
                }
            });
    }
    pub(super) fn hierarchy_controls(&mut self, ui: &mut Ui) -> String {
        ui.horizontal(|ui| {
            Icon::Search.mark(ui, 15.);
            ui.add(
                super::inspector_style::singleline(&mut self.tree.search)
                    .hint_text("Filter expanded tree or groups"),
            );
        });
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.tree.sequential, "FF / latch");
            ui.checkbox(&mut self.tree.logic, "Logic");
        });
        ui.separator();
        self.tree.search.trim().to_lowercase()
    }

    fn tree_rows(&self, query: &str) -> Vec<Row> {
        // Prefer live editors and the deepest library copy, which include edits
        // that have not yet been merged back into the parent sheet.
        let mut library = BTreeMap::new();
        let mut root = self;
        loop {
            if let Some((_, key, _, _)) = &root.parent {
                library.entry(key.as_str()).or_insert(&root.project);
            }
            for (key, project) in &root.project.modules {
                library.entry(key.as_str()).or_insert(project);
            }
            let Some((parent, _, _, _)) = &root.parent else {
                break;
            };
            root = parent;
        }
        let mut rows = vec![Row {
            path: vec![],
            kind: Kind::Module,
            name: root.project.name.clone(),
            definition: String::new(),
            expandable: false,
            opens_module: true,
            group: false,
            member: false,
        }];
        let root_open = self.tree.expanded.contains(&Vec::new());
        rows[0].expandable = self.tree.collect(
            &root.project,
            &library,
            &mut Vec::new(),
            &mut Vec::new(),
            query,
            &mut rows,
            root_open,
        );
        rows
    }

    pub(super) fn hierarchy_rows(&mut self, ui: &mut Ui, query: &str) {
        let current = self.module_path();
        let sidebar = self.theme.palette();
        for row in self.tree_rows(query) {
            let open = self.tree.expanded.contains(&row.path);
            let (icon, kind_name) = if row.group {
                (Icon::LogicBlock, "Logic group")
            } else {
                match row.kind {
                    Kind::Module => (Icon::Chip, "Module"),
                    Kind::Combi => (Icon::Gate, "Combinational logic"),
                    Kind::Sequential => (Icon::Register, "FF / latch"),
                }
            };
            let real_parent =
                &row.path[..row
                    .path
                    .len()
                    .saturating_sub(if row.member { 2 } else { 1 })];
            let response = ui
                .push_id(&row.path, |ui| {
                    let highlighted = row.path.split_last().is_some_and(|(id, _)| {
                        real_parent == current
                            && self.selected.as_ref() == Some(id)
                            && !self.project.review.hidden_blocks.contains(id)
                    });
                    let backdrop = ui.painter().add(Shape::Noop);
                    let inner = ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.;
                        let right = ui.clip_rect().right().min(ui.max_rect().right()) - 2.;
                        let indent = (12. * row.path.len() as f32)
                            .min((right - ui.cursor().left() - 96.).max(0.));
                        ui.add_space(indent);
                        let (arrow, _) = ui.allocate_exact_size(vec2(12., 16.), Sense::hover());
                        if row.expandable {
                            if ui
                                .interact(arrow, ui.id().with("disclosure"), Sense::click())
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                if open {
                                    self.tree.expanded.remove(&row.path);
                                } else {
                                    self.tree.expanded.insert(row.path.clone());
                                }
                            }
                            let offsets = if open {
                                [vec2(-4., -2.5), vec2(4., -2.5), vec2(0., 3.5)]
                            } else {
                                [vec2(-2.5, -4.), vec2(3.5, 0.), vec2(-2.5, 4.)]
                            };
                            let points = offsets.map(|offset| arrow.center() + offset);
                            ui.painter().add(Shape::convex_polygon(
                                points.to_vec(),
                                ui.visuals().text_color(),
                                Stroke::NONE,
                            ));
                        }
                        if let Some((severity, direct)) = self.problems.indicator(&row.path) {
                            let (rect, _) = ui.allocate_exact_size(vec2(14., 16.), Sense::hover());
                            problems::symbol(
                                ui.painter(),
                                rect.center(),
                                6.,
                                severity,
                                direct,
                                ui.visuals().dark_mode,
                            );
                        }
                        let active = row.path == current;
                        let title = RichText::new(&row.name);
                        let title = if active {
                            title.strong().underline()
                        } else {
                            title
                        };
                        let text_width = (right - ui.cursor().left() - 22.).max(1.);
                        ui.allocate_ui_with_layout(
                            vec2(text_width, 18.),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.add(Label::new(title).truncate());
                                if ui.available_width() > 16.
                                    && !row.definition.is_empty()
                                    && row.name != row.definition
                                {
                                    ui.add(
                                        Label::new(RichText::new(&row.definition).small().weak())
                                            .truncate(),
                                    );
                                }
                            },
                        );
                        ui.add_space((right - ui.cursor().left() - 18.).max(0.));
                        let ink = if row.group {
                            sidebar.logic_group.0
                        } else if row.name.starts_with('$') {
                            sidebar.auxiliary.0
                        } else {
                            match row.kind {
                                Kind::Module => sidebar.module.0,
                                Kind::Combi => sidebar.combi.0,
                                Kind::Sequential => sidebar.seq.0,
                            }
                        };
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(16.), Sense::hover());
                        icon.paint(ui.painter(), r, ink);
                        arrow.right()
                    });
                    let mut name_rect = inner.response.rect;
                    name_rect.min.x = inner.inner + 2.;
                    let hit = ui
                        .interact(name_rect, ui.id().with("row"), Sense::click())
                        .on_hover_cursor(CursorIcon::PointingHand);
                    if highlighted || hit.hovered() {
                        let color = match (highlighted, hit.hovered()) {
                            (true, _) if !ui.visuals().dark_mode => ui.visuals().selection.bg_fill,
                            (true, true) => Color32::from_rgb(115, 89, 50),
                            (true, false) => Color32::from_rgb(95, 74, 43),
                            _ => ui.visuals().widgets.hovered.weak_bg_fill,
                        };
                        ui.painter()
                            .set(backdrop, Shape::rect_filled(name_rect, 3., color));
                    }
                    hit
                })
                .inner
                .on_hover_text(if row.definition.is_empty() {
                    format!("{kind_name} · {}", row.name)
                } else {
                    format!("{kind_name} · {} ({})", row.name, row.definition)
                });
            if let Some(&instance) = row.path.last() {
                let parent = real_parent;
                response.context_menu(|ui| {
                    if ui.button("Find in parent drawing").clicked() {
                        self.tree.target = Some(Target {
                            module: parent.to_vec(),
                            block: Some(instance),
                        });
                        ui.close_menu();
                    }
                });
                if response.clicked() && !response.double_clicked() && parent == current {
                    self.locate_block(instance);
                }
            }
            if response.double_clicked() && row.group {
                self.tree.expand_path(&row.path);
                self.tree.unfold = row.path.last().copied();
                self.tree.target = Some(Target {
                    module: real_parent.to_vec(),
                    block: self.tree.unfold,
                });
            } else if response.double_clicked() && row.opens_module {
                self.tree.target = Some(Target {
                    module: row.path,
                    block: None,
                });
            }
        }
    }
}

impl HierarchyTree {
    fn collect<'a>(
        &self,
        project: &'a Project,
        library: &BTreeMap<&'a str, &'a Project>,
        path: &mut Vec<Id>,
        ancestors: &mut Vec<&'a str>,
        query: &str,
        rows: &mut Vec<Row>,
        emit: bool,
    ) -> bool {
        let mut instances: Vec<_> = project.instances.iter().collect();
        instances.sort_by_key(|(_, inst)| {
            (
                project.definitions[&inst.definition].kind != Kind::Module,
                &inst.name,
            )
        });
        let mut found = false;
        for (&id, inst) in instances {
            let def = &project.definitions[&inst.definition];
            let group = project.logic_blocks.get(&id);
            if (def.removed() && !self.show_removed)
                || project.logic_owner(id).is_some()
                || def.boundary_output.is_some()
                || (def.kind == Kind::Sequential && !self.sequential)
                || (group.is_none_or(|g| g.paths.is_some()) && def.kind == Kind::Combi && !self.logic)
            {
                continue;
            }
            let child = def
                .rtl_type
                .as_deref()
                .filter(|key| !ancestors.contains(key))
                .and_then(|key| library.get(key).map(|child| (key, *child)));
            let matches = query.is_empty()
                || project.display_name(id).to_lowercase().contains(query)
                || def.name.to_lowercase().contains(query);
            path.push(id);
            let open = self.expanded.contains(path);
            // A collapsed row only needs to know whether opening it would reveal a child.
            if !emit && matches {
                path.pop();
                return true;
            }
            let start = rows.len();
            if emit {
                rows.push(Row {
                    path: path.clone(),
                    kind: def.kind,
                    name: project.display_name(id).into_owned(),
                    definition: if group.is_some() {
                        String::new()
                    } else {
                        def.name.clone()
                    },
                    group: group.is_some(),
                    member: false,
                    opens_module: child.is_some(),
                    expandable: false,
                });
            }
            let expandable = if let Some(g) = group {
                let mut found_member = false;
                for &member in &g.members {
                    let inst = &project.instances[&member];
                    let d = &project.definitions[&inst.definition];
                    if (d.kind == Kind::Sequential && !self.sequential)
                        || (d.kind == Kind::Combi && !self.logic)
                    {
                        continue;
                    }
                    if !matches
                        && !inst.name.to_lowercase().contains(query)
                        && !d.name.to_lowercase().contains(query)
                    {
                        continue;
                    }
                    found_member = true;
                    if open && emit {
                        let mut member_path = path.clone();
                        member_path.push(member);
                        rows.push(Row {
                            path: member_path,
                            kind: d.kind,
                            name: inst.name.clone(),
                            definition: d.name.clone(),
                            expandable: false,
                            opens_module: false,
                            group: false,
                            member: true,
                        });
                    }
                }
                found_member
            } else {
                child.is_some_and(|(key, sheet)| {
                    if !open && !matches {
                        return false;
                    }
                    ancestors.push(key);
                    let visible =
                        self.collect(sheet, library, path, ancestors, query, rows, emit && open);
                    ancestors.pop();
                    visible
                })
            };
            let visible = matches || (open && expandable);
            if emit {
                if visible {
                    rows[start].expandable = expandable;
                } else {
                    rows.truncate(start);
                }
            } else if visible {
                path.pop();
                return true;
            }
            found |= visible;
            path.pop();
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_owns_tree_rows_but_not_the_rtl_path_or_member_layout() {
        let mut p = Project::example();
        let member = p.connections[0].from.instance;
        let name = p.instances[&member].name.clone();
        let layout = p.layout[&member];
        let host = p.place_logic_block([380., 200.]);
        p.instances.get_mut(&host).unwrap().name = "RX update".into();
        p.configure_logic(host, BTreeSet::from([member])).unwrap();
        let graph = crate::trace::Graph::build(&p);
        assert_eq!(
            graph.path_name(&[host, member]),
            format!("{}/{}", p.name, name)
        );
        assert_eq!(graph.names[&vec![host]], "$RX update");
        let mut e = Editor::with_project(p);
        e.tree.logic = true;
        e.tree.expand_path(&[host]);
        let rows = e.tree_rows("");
        assert!(rows.iter().any(|r| r.group && r.name == "$RX update"));
        assert!(rows.iter().any(|r| r.member && r.path == [host, member]));
        assert!(!rows.iter().any(|r| r.path == [member]));
        e.tree.unfold = Some(host);
        e.open_tree_target(Target {
            module: vec![],
            block: Some(host),
        });
        assert!(e.project.logic_blocks[&host].expanded);
        assert!(e.block_rect(host).contains_rect(e.block_rect(member)));
        assert_eq!(e.project.instances[&host].name, "RX update");
        assert_eq!(e.project.layout[&member], layout);
        assert!(e.module_path().is_empty());
    }
    #[test]
    fn module_name_selects_then_opens_and_disclosure_only_expands() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("examples/uart16550/siliconworks");
        let mut editor = Editor::with_project(Project::load(&dir).unwrap());
        let ctx = Context::default();
        let frame = |e: &mut Editor, time, events| {
            ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280., 800.))),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ctx| e.sidebar(ctx),
            )
        };
        let draw = frame(&mut editor, 0., vec![]);
        let pos = draw
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == "regs" => Some(t.pos + vec2(4., 4.)),
                _ => None,
            })
            .unwrap();
        let regs = editor
            .tree_rows("")
            .into_iter()
            .find(|r| r.name == "regs")
            .unwrap()
            .path;
        let arrow_pos = draw
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Path(p)
                    if p.points.len() == 3
                        && p.closed
                        && (p.points[1].y - pos.y).abs() < 8.
                        && p.points[1].x < pos.x =>
                {
                    Some((p.points[0] + (p.points[1] - p.points[0]) * 0.5) + vec2(0., 1.))
                }
                _ => None,
            })
            .unwrap();
        for (time, point) in [(0.001, pos), (0.002, arrow_pos)] {
            let hovered = frame(&mut editor, time, vec![Event::PointerMoved(point)]);
            assert_eq!(
                hovered.platform_output.cursor_icon,
                CursorIcon::PointingHand
            );
        }
        for (time, pressed) in [(0.01, true), (0.02, false)] {
            frame(
                &mut editor,
                time,
                vec![
                    Event::PointerMoved(arrow_pos),
                    Event::PointerButton {
                        pos: arrow_pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
        assert!(editor.tree.expanded.contains(&regs));
        assert!(editor.module_path().is_empty());
        for (time, pressed) in [(1.1, true), (1.15, false), (1.2, true), (1.25, false)] {
            frame(
                &mut editor,
                time,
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
            if time == 1.15 {
                assert_eq!(editor.selected, regs.last().copied());
                assert!(editor.tree_rows("").iter().any(|r| r.name == "receiver"));
                assert!(editor.tree.target.is_none());
                assert!(editor.module_path().is_empty());
            }
        }
        let target = editor
            .tree
            .target
            .take()
            .expect("double click opens the module");
        editor.open_tree_target(target);
        assert_eq!(editor.project.name, "uart_regs");
        assert!(editor.tree.expanded.contains(&editor.module_path()));
        let sync = *editor
            .project
            .instances
            .iter()
            .find(|(_, i)| i.name == "i_uart_sync_flops")
            .unwrap()
            .0;
        let viewport = Rect::from_min_size(pos2(210., 60.), vec2(700., 550.));
        editor.zoom = 0.5;
        let centered =
            viewport.size() * 0.5 - editor.block_rect(sync).center().to_vec2() * editor.zoom;
        editor.pan = centered + vec2(30., 20.);
        let visible_pan = editor.pan;
        editor.locate_block(sync);
        editor.navigate(viewport);
        assert_eq!(editor.pan, visible_pan);
        editor.pan += vec2(10000., 10000.);
        editor.locate_block(sync);
        editor.navigate(viewport);
        assert_eq!(editor.pan, centered);
        assert_eq!(editor.zoom, 0.5);
        editor.enter_module(sync, None);
        editor.open_tree_target(Target {
            module: regs,
            block: Some(sync),
        });
        assert_eq!(editor.project.name, "uart_regs");
        assert_eq!(editor.selected, Some(sync));
    }
    #[test]
    fn uart_tree_expansion_filters_and_drawing_navigation() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("examples/uart16550/siliconworks");
        let mut e = Editor::with_project(Project::load(&dir).unwrap());
        let rows = e.tree_rows("");
        assert_eq!(
            rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            ["uart_top", "dbg", "regs", "wb_interface"]
        );
        assert!(rows[0].expandable && rows[2].expandable);
        assert!(!rows[3].expandable && rows[3].opens_module);
        let regs = rows[2].path.clone();
        let wb = rows[3].path.clone();
        e.tree.expand_path(&regs);
        let receiver = e
            .tree_rows("")
            .into_iter()
            .find(|r| r.name == "receiver")
            .unwrap();
        assert!(receiver.path.starts_with(&regs));
        assert!(e.module_path().is_empty());
        e.open_tree_target(Target {
            module: receiver.path.clone(),
            block: None,
        });
        assert_eq!(e.module_path(), receiver.path);
        e.open_tree_target(Target {
            module: wb.clone(),
            block: None,
        });
        assert_eq!(e.module_path(), wb);
        assert!(e.tree.expanded.contains(&receiver.path));
        for (ff, logic) in [(false, false), (true, false), (false, true), (true, true)] {
            e.tree.sequential = ff;
            e.tree.logic = logic;
            let rows = e.tree_rows("");
            let children: Vec<_> = rows
                .iter()
                .filter(|r| r.path.len() == 2 && r.path.starts_with(&wb))
                .collect();
            assert_eq!(
                rows.iter().find(|r| r.path == wb).unwrap().expandable,
                ff || logic
            );
            assert_eq!(children.iter().any(|r| r.kind == Kind::Sequential), ff);
            assert_eq!(children.iter().any(|r| r.kind == Kind::Combi), logic);
            assert!(!rows
                .iter()
                .any(|r| matches!(r.name.as_str(), "$inputs" | "$outputs")));
        }
    }
}
