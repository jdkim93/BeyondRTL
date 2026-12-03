//! Search results address a concrete occurrence. The index lives only while the palette is open.
use super::note_view::NoteKind;
use super::*;
use crate::notes::{NoteTree, Part, Target};
use std::collections::BTreeMap;

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Reference {
    Port(Vec<Id>, End),
    Register(Id),
}
#[derive(Clone)]
enum Destination {
    Hsr(Id),
    Sheet,
    Block(Id),
    Pin(End),
    Bundle(Id),
    Register(Id),
    Note(Id, NoteKind, usize),
}
struct Hit {
    module: Vec<Id>,
    path: String,
    name: String,
    aliases: String,
    body: String,
    references: Vec<Reference>,
    target: Destination,
    icon: Icon,
}
impl Hit {
    fn note(&self) -> bool {
        matches!(self.target, Destination::Note(..))
    }
    fn rank(&self, q: &str) -> Option<u8> {
        let n = self.name.to_lowercase();
        if n == q {
            Some(0)
        } else if n.starts_with(q) {
            Some(1)
        } else if n.contains(q) || self.aliases.to_lowercase().contains(q) {
            Some(2)
        } else if self.body.to_lowercase().contains(q) {
            Some(3)
        } else if format!("{}/{}", self.path, self.name)
            .replace(" / ", "/")
            .to_lowercase()
            .contains(q)
        {
            Some(4)
        } else {
            None
        }
    }
}
#[derive(Default)]
pub(super) struct Search {
    pub open: bool,
    query: String,
    previous: (String, usize),
    scope_label: String,
    selected: usize,
    focus: bool,
    scope: Option<Reference>,
    hits: Vec<Hit>,
    matches: Vec<usize>,
    pub highlight: Option<String>,
}
fn reference(module: &[Id], owner: Id, t: Target) -> Option<Reference> {
    let mut path = module.to_vec();
    Some(match t {
        Target::Rdl(id) => Reference::Register(id),
        Target::Port(port) => Reference::Port(
            path,
            End {
                instance: owner,
                port,
            },
        ),
        Target::LocalPin(end) => Reference::Port(path, end),
        Target::ChildPin(end) => {
            path.push(owner);
            Reference::Port(path, end)
        }
        _ => return None,
    })
}
struct Index<'a> {
    root: &'a Project,
    library: BTreeMap<&'a str, &'a Project>,
    live: BTreeMap<Vec<Id>, &'a Project>,
    hits: Vec<Hit>,
}
impl Index<'_> {
    fn sheet(
        &mut self,
        p: &Project,
        notes: Option<&NoteTree>,
        hsrs: Option<&crate::hsr::Blocks>,
        module: &mut Vec<Id>,
        path: &str,
        stack: &mut Vec<String>,
    ) {
        if let Some(hsrs) = hsrs {
            for (&id, b) in hsrs {
                let mut h = hit(
                    module,
                    path,
                    &format!("$HSR · {}", b.title),
                    "HSR",
                    Destination::Hsr(id),
                    Icon::Sheet,
                );
                h.body = b.requirements.clone();
                for c in &b.criteria {
                    h.body.push_str(&format!(" {} {}", c.criterion, c.evidence));
                }
                self.hits.push(h);
            }
        }
        for (&owner, i) in &p.instances {
            let d = &p.definitions[&i.definition];
            let label = format!("{path} / {}", p.display_name(owner));
            let icon = if p.logic_blocks.contains_key(&owner) {
                Icon::LogicBlock
            } else {
                match d.kind {
                    Kind::Module => Icon::Chip,
                    Kind::Sequential => Icon::Register,
                    Kind::Combi => Icon::Gate,
                }
            };
            self.hits.push(hit(
                module,
                path,
                &p.display_name(owner),
                &format!("{} {}", d.name, d.rtl_type.as_deref().unwrap_or("")),
                Destination::Block(owner),
                icon,
            ));
            for pin in &d.ports {
                self.hits.push(hit(
                    module,
                    &label,
                    &pin.name,
                    pin.rtl_span.as_ref().map_or("", |s| s.0.as_str()),
                    Destination::Pin(End {
                        instance: owner,
                        port: pin.id,
                    }),
                    Icon::Port,
                ));
            }
            let owned = notes.and_then(|n| n.get(&owner));
            if let Some(n) = owned {
                for kind in [NoteKind::Function, NoteKind::Verification] {
                    for (idx, entry) in kind.entries(n).iter().enumerate() {
                        let title = if entry.title.is_empty() {
                            format!(
                                "{} {}",
                                if kind == NoteKind::Function {
                                    "Function"
                                } else {
                                    "Verification"
                                },
                                idx + 1
                            )
                        } else {
                            entry.title.clone()
                        };
                        let mut h = hit(
                            module,
                            &label,
                            &title,
                            "",
                            Destination::Note(owner, kind, idx),
                            Icon::Sheet,
                        );
                        for part in &entry.body {
                            match part {
                                Part::Reference { target, label } => {
                                    let current = match target {
                                        Target::Rdl(id) => {
                                            self.root.rdl.lookup(*id).map(|(_, v)| v.label())
                                        }
                                        Target::Child(id)
                                        | Target::ChildPin(End { instance: id, .. }) => d
                                            .rtl_type
                                            .as_ref()
                                            .and_then(|k| self.library.get(k.as_str()))
                                            .and_then(|c| {
                                                let inst = c.instances.get(id)?;
                                                Some(if let Target::ChildPin(e) = target {
                                                    let q = c.port(*e)?;
                                                    format!(
                                                        "{}.{}.{}",
                                                        if q.output { "outputs" } else { "inputs" },
                                                        inst.name,
                                                        q.name
                                                    )
                                                } else {
                                                    format!(
                                                        "{}.{}",
                                                        label
                                                            .split('.')
                                                            .next()
                                                            .unwrap_or("modules"),
                                                        inst.name
                                                    )
                                                })
                                            }),
                                        _ => crate::notes::resolve(p, owner, *target)
                                            .map(|s| s.label),
                                    };
                                    h.body.push_str(current.as_deref().unwrap_or(label));
                                    if let Some(r) = reference(module, owner, *target) {
                                        h.references.push(r);
                                    }
                                }
                                Part::Pending(s) | Part::Text(s) => h.body.push_str(s),
                            }
                        }
                        self.hits.push(h);
                    }
                }
            }
            if let Some(key) = &d.rtl_type {
                if stack.contains(key) {
                    continue;
                }
                if let Some(&child) = self.library.get(key.as_str()) {
                    module.push(owner);
                    stack.push(key.clone());
                    let children = self
                        .live
                        .get(module)
                        .map(|c| &c.notes)
                        .or_else(|| owned.map(|n| &n.children));
                    let blocks = self
                        .live
                        .get(module)
                        .map(|c| &c.hsr)
                        .or_else(|| owned.map(|n| &n.hsr));
                    self.sheet(child, children, blocks, module, &label, stack);
                    stack.pop();
                    module.pop();
                }
            }
        }
        for (&id, g) in &p.groups {
            self.hits.push(hit(
                module,
                path,
                &g.name,
                "",
                Destination::Bundle(id),
                Icon::Bundle,
            ));
        }
    }
}
fn hit(
    module: &[Id],
    path: &str,
    name: &str,
    aliases: &str,
    target: Destination,
    icon: Icon,
) -> Hit {
    Hit {
        module: module.to_vec(),
        path: path.into(),
        name: name.into(),
        aliases: aliases.into(),
        target,
        icon,
        body: String::new(),
        references: vec![],
    }
}
impl Search {
    fn filter(&mut self) {
        let q = self.query.trim().to_lowercase();
        let mut ordered = Vec::new();
        for (i, h) in self.hits.iter().enumerate() {
            if let Some(scope) = &self.scope {
                if !h.references.contains(scope) {
                    continue;
                }
            } else if q.is_empty() {
                continue;
            }
            if let Some(rank) = h.rank(&q) {
                ordered.push((h.note(), rank, i));
            }
        }
        ordered.sort_unstable();
        self.matches = ordered.into_iter().map(|(_, _, i)| i).collect();
        self.selected = self.selected.min(self.matches.len().saturating_sub(1));
    }
}
pub(super) fn reference_menu(response: &Response, id: Id, selected: &mut Option<Id>) {
    response.context_menu(|ui| {
        if ui.button("Find referencing notes").clicked() {
            *selected = Some(id);
            ui.close_menu();
        }
    });
}
impl Editor {
    pub(super) fn start_search(&mut self, scope: Option<Reference>) {
        let mut current = &*self;
        let root = &self.root().project;
        let mut index = Index {
            root,
            library: BTreeMap::new(),
            live: BTreeMap::new(),
            hits: vec![hit(&[], "", &root.name, "", Destination::Sheet, Icon::Chip)],
        };
        loop {
            index.live.insert(current.module_path(), &current.project);
            if let Some((_, key, ..)) = &current.parent {
                index.library.entry(key).or_insert(&current.project);
            }
            for (k, p) in &current.project.modules {
                index.library.entry(k).or_insert(p);
            }
            if let Some((parent, ..)) = &current.parent {
                current = parent
            } else {
                break;
            }
        }
        index.sheet(
            root,
            Some(&root.notes),
            Some(&root.hsr),
            &mut vec![],
            &root.name,
            &mut vec![],
        );
        for s in &root.rdl.sources {
            for (&id, item) in &s.items {
                let (parent, name) = item.path.rsplit_once('.').unwrap_or(("", &item.path));
                index.hits.push(hit(
                    &[],
                    parent,
                    name,
                    &item.path,
                    Destination::Register(id),
                    if item.kind == crate::rdl::Kind::Register {
                        Icon::Register
                    } else {
                        Icon::Port
                    },
                ));
            }
        }
        let scope_label = match &scope {
            Some(Reference::Port(_, e)) => self
                .project
                .port(*e)
                .map(|pin| format!("{}.{}", self.project.display_name(e.instance), pin.name))
                .unwrap_or_default(),
            Some(Reference::Register(id)) => root
                .rdl
                .lookup(*id)
                .map(|(_, item)| item.path.clone())
                .unwrap_or_default(),
            None => String::new(),
        };
        self.search.hits = index.hits;
        self.search.scope_label = scope_label;
        if scope.is_some() {
            if self.search.scope.is_none() {
                self.search.previous = (self.search.query.clone(), self.search.selected);
            }
            self.search.query.clear();
            self.search.selected = 0;
        } else if self.search.scope.is_some() {
            (self.search.query, self.search.selected) = std::mem::take(&mut self.search.previous);
        }
        self.search.scope = scope;
        self.search.focus = true;
        self.search.open = true;
        self.search.filter();
    }
    fn activate_hit(&mut self, module: Vec<Id>, target: Destination) {
        self.note_pick = None;
        self.trace_view.open = false;
        self.registers.open = false;
        if let Destination::Register(id) = target {
            self.show_register(id);
            return;
        }
        let block = match target {
            Destination::Block(id) | Destination::Note(id, ..) => Some(id),
            Destination::Pin(e) => Some(e.instance),
            _ => None,
        };
        self.open_tree_target(hierarchy_tree::Target { module, block });
        if let Some(id) = block {
            if self.project.review.hidden_blocks.remove(&id) {
                self.dirty = true;
                self.navigation = Some(Navigate::Reveal(id));
            }
        }
        match target {
            Destination::Hsr(id) => {
                self.select_hsr(id);
                self.navigation = Some(Navigate::Hsr(id));
            }
            Destination::Sheet => self.navigation = Some(Navigate::Fit),
            Destination::Pin(e) => {
                self.focus_port = Some(e);
                let wire = self
                    .project
                    .connections
                    .iter()
                    .find(|w| w.to == e || w.from == e);
                if let Some(w) = wire {
                    self.dirty |= self.project.review.hidden_blocks.remove(&w.from.instance);
                    self.dirty |= self.project.review.hidden_blocks.remove(&w.to.instance);
                    self.line = Some(Line::Signal(w.from));
                    self.dirty |= self.project.review.hidden_signals.remove(&w.from);
                    if let Some(g) = w.group.and_then(|id| self.project.groups.get_mut(&id)) {
                        self.dirty |= g.collapsed;
                        g.collapsed = false;
                    }
                }
            }
            Destination::Bundle(id) => {
                let blocks = self.project.groups[&id].blocks;
                for b in blocks {
                    if let Some(host) = self.project.logic_owner(b) {
                        self.set_group_open(host, true);
                    }
                    self.dirty |= self.project.review.hidden_blocks.remove(&b);
                }
                for w in &self.project.connections {
                    if w.group == Some(id) {
                        self.dirty |= self.project.review.hidden_signals.remove(&w.from);
                    }
                }
                self.navigation = Some(Navigate::Reveal(blocks[0]));
                self.selected = None;
                self.line = Some(Line::Group(id));
            }
            Destination::Note(owner, kind, index) => {
                self.properties = true;
                self.section = inspector::Section::Notes;
                self.note_view = Some(note_view::NoteView {
                    owner,
                    kind,
                    entry: Some(index),
                });
                self.scroll_note = true;
                self.search.highlight = Some(self.search.query.trim().to_owned());
            }
            _ => {}
        }
    }
    pub(super) fn design_search_window(&mut self, ctx: &Context) {
        if !self.search.open {
            return;
        }
        let s = &mut self.search;
        let id = eframe::egui::Id::new("global_design_search");
        let area = Modal::default_area(id).anchor(Align2::CENTER_TOP, vec2(0., 60.));
        let mut activate = None;
        let dialog = Modal::new(id).area(area).show(ctx, |ui| {
            ui.set_width((ctx.screen_rect().width() - 48.).clamp(180., 620.));
            let mut moved = false;
            let mut accept = false;
            ui.input_mut(|i| {
                if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
                    s.selected = (s.selected + 1).min(s.matches.len().saturating_sub(1));
                    moved = true;
                }
                if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                    s.selected = s.selected.saturating_sub(1);
                    moved = true;
                }
                accept = i.consume_key(Modifiers::NONE, Key::Enter);
            });
            if s.scope.is_some() {
                ui.weak(format!("References to {}", s.scope_label));
            }
            let field = ui.add(
                super::inspector_style::singleline(&mut s.query)
                    .desired_width(f32::INFINITY)
                    .hint_text(if s.scope.is_some() {
                        "Filter referencing notes"
                    } else {
                        "Search design and notes"
                    }),
            );
            if s.focus {
                field.request_focus();
                s.focus = false;
                moved = true;
            }
            if field.changed() {
                s.selected = 0;
                s.filter();
                moved = true;
            }
            if s.matches.is_empty() {
                if s.scope.is_some() || !s.query.trim().is_empty() {
                    ui.weak("No matches");
                }
            } else {
                let split = s.matches.partition_point(|&i| !s.hits[i].note());
                let header_design = usize::from(split > 0);
                let has_notes = split < s.matches.len();
                let total = s.matches.len() + header_design + usize::from(has_notes);
                let row_height = if has_notes { 41. } else { 27. };
                let height = (ctx.screen_rect().height() * 0.55).min(500.);
                let mut area = ScrollArea::vertical().max_height(height);
                if moved {
                    let row =
                        s.selected + header_design + usize::from(has_notes && s.selected >= split);
                    let offset = row as f32 * (row_height + ui.spacing().item_spacing.y);
                    area = area.vertical_scroll_offset((offset - height / 2.).max(0.));
                }
                area.show_rows(ui, row_height, total, |ui, rows| {
                    for row in rows {
                        if header_design == 1 && row == 0 {
                            ui.allocate_ui(vec2(ui.available_width(), row_height), |ui| {
                                ui.weak("Design");
                            });
                            continue;
                        }
                        if has_notes && row == split + header_design {
                            ui.allocate_ui(vec2(ui.available_width(), row_height), |ui| {
                                ui.weak("Notes");
                            });
                            continue;
                        }
                        let n = row
                            - header_design
                            - usize::from(has_notes && row > split + header_design);

                        let h = &s.hits[s.matches[n]];
                        let height = row_height;
                        let (r, resp) = ui.allocate_exact_size(
                            vec2(ui.available_width(), height),
                            Sense::click(),
                        );

                        if resp.clicked() {
                            activate = Some(n);
                        }
                        if !ui.is_rect_visible(r) {
                            continue;
                        }
                        let p = ui.painter().with_clip_rect(r);
                        if n == s.selected || resp.hovered() {
                            p.rect_filled(r, 3., if n == s.selected { ui.visuals().selection.bg_fill } else { ui.visuals().widgets.hovered.weak_bg_fill });
                        }
                        let pos = r.min + vec2(8., 5.);
                        match h.target {
                            Destination::Note(_, k, _) => {
                                p.text(
                                    pos,
                                    Align2::LEFT_TOP,
                                    if k == NoteKind::Function { "F" } else { "V" },
                                    FontId::proportional(14.),
                                    h.icon.ui_color(ui),
                                );
                            }
                            _ => h.icon.paint(
                                &p,
                                Rect::from_min_size(pos, vec2(17., 17.)),
                                h.icon.ui_color(ui),
                            ),
                        }
                        let x = pos.x + 24.;
                        let mid = x + (r.right() - x) * 0.47;
                        let label =
                            p.with_clip_rect(Rect::from_min_max(pos, pos2(mid - 6., r.bottom())));
                        label.text(
                            pos2(x, pos.y),
                            Align2::LEFT_TOP,
                            &h.name,
                            FontId::proportional(14.),
                            ui.visuals().text_color(),
                        );
                        p.text(
                            pos2(mid, pos.y + 1.),
                            Align2::LEFT_TOP,
                            &h.path,
                            FontId::proportional(inspector_style::DATA_TEXT_SIZE),
                            ui.visuals().weak_text_color(),
                        );
                        if h.note() {
                            let preview = snippet(&h.body, &s.query);
                            p.text(
                                pos2(x, pos.y + 19.),
                                Align2::LEFT_TOP,
                                preview,
                                FontId::proportional(inspector_style::DATA_TEXT_SIZE),
                                ui.visuals().weak_text_color(),
                            );
                        }
                        resp.on_hover_text(format!("{} / {}", h.path, h.name));
                    }
                });
                if accept {
                    activate = Some(s.selected);
                }
            }
        });
        if let Some(n) = activate {
            s.selected = n;
            let h = &s.hits[s.matches[n]];
            let dest = (h.module.clone(), h.target.clone());
            s.open = false;
            s.hits.clear();
            s.matches.clear();
            self.activate_hit(dest.0, dest.1);
        } else if dialog.should_close() {
            s.open = false;
            s.hits.clear();
            s.matches.clear();
        }
    }
}
fn snippet(body: &str, query: &str) -> String {
    let start = match_range(body, query).map_or(0, |(a, _)| a.saturating_sub(20));
    let mut s = if start > 0 {
        "…".to_owned()
    } else {
        String::new()
    };
    s.extend(
        body.chars()
            .skip(start)
            .take(130)
            .map(|c| if c.is_whitespace() { ' ' } else { c }),
    );
    s
}
pub(super) fn match_range(text: &str, q: &str) -> Option<(usize, usize)> {
    if q.trim().is_empty() {
        return None;
    }
    let needle = q.trim().to_lowercase();
    let lowered = text.to_lowercase();
    let byte = lowered.find(&needle)?;
    let mut offset = 0;
    let mut start = 0;
    for (i, c) in text.chars().enumerate() {
        if offset <= byte {
            start = i;
        }
        offset += c.to_lowercase().map(char::len_utf8).sum::<usize>();
        if offset >= byte + needle.len() {
            return Some((start, i + 1));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::NoteEntry;
    #[test]
    fn repeated_module_scopes_and_unsaved_notes() {
        let mut root = Project::empty();
        let a = root.place(Kind::Module, [0., 0.]);
        let def = root.instances[&a].definition;
        let b = root.instantiate(def, [160., 0.]);
        let mut child = Project::empty();
        let logic = child.place(Kind::Sequential, [0., 0.]);
        let port = child.add_port(logic, false);
        let pin = End {
            instance: logic,
            port,
        };
        root.definitions.get_mut(&def).unwrap().rtl_type = Some("shared".into());
        root.modules.insert("shared".into(), child);
        for id in [a, b] {
            root.notes.entry(id).or_default().functions.push(NoteEntry {
                title: "Review".into(),
                body: vec![Part::Reference {
                    target: Target::ChildPin(pin),
                    label: "inputs.pin".into(),
                }],
                ..Default::default()
            });
        }
        let mut editor = Editor::with_project(root);
        editor.enter_module(a, None);
        editor
            .project
            .notes
            .entry(logic)
            .or_default()
            .checks
            .push(NoteEntry {
                title: "로컬 검증".into(),
                body: vec![
                    Part::Text("오류 처리 경로 ".into()),
                    Part::Reference {
                        target: Target::Port(port),
                        label: "inputs.pin".into(),
                    },
                ],
                ..Default::default()
            });
        editor.start_search(Some(Reference::Port(vec![a], pin)));
        assert_eq!(editor.search.matches.len(), 2);
        assert!(editor.search.matches.iter().all(|&i| !matches!(editor.search.hits[i].target,Destination::Note(owner,..) if owner==b && editor.search.hits[i].module.is_empty())));
        editor.start_search(None);
        editor.search.query = "오류 처리".into();
        editor.search.filter();
        assert_eq!(editor.search.matches.len(), 1);
        let h = &editor.search.hits[editor.search.matches[0]];
        let dest = (h.module.clone(), h.target.clone());
        editor.activate_hit(dest.0, dest.1);
        assert_eq!(editor.selected, Some(logic));
        assert!(editor.note_view.unwrap().kind == NoteKind::Verification);
        assert_eq!(
            match_range("클럭 오류 처리 경로", "오류 처리"),
            Some((3, 8))
        );
    }

    #[test]
    fn keyboard_previews_without_navigation_and_restores_selection() {
        let mut p = Project::empty();
        let a = p.place(Kind::Module, [0., 0.]);
        let b = p.place(Kind::Module, [300., 0.]);
        let mut e = Editor::with_project(p);
        let ctx = Context::default();
        let render = |e: &mut Editor, key: Option<Key>| {
            let mut input = RawInput::default();
            if let Some(key) = key {
                input.events.push(Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                });
            }
            let _ = ctx.run(input, |ctx| e.design_search_window(ctx));
        };
        e.selected = Some(a);
        e.start_search(None);
        e.search.query = "u_".into();
        e.search.filter();
        render(&mut e, None);
        render(&mut e, Some(Key::ArrowDown));
        assert_eq!(e.selected, Some(a));
        assert_eq!(e.search.selected, 1);
        render(&mut e, Some(Key::Escape));
        assert!(!e.search.open);
        e.start_search(None);
        render(&mut e, None);
        assert_eq!(e.search.query, "u_");
        render(&mut e, Some(Key::Enter));
        assert_eq!(e.selected, Some(b));
        assert!(!e.search.open);
    }
    #[test]
    fn uart_search_navigates_to_parent_register_and_port() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/uart16550");
        let mut editor = Editor::with_project(crate::project_files::load(&dir).unwrap());
        editor.start_search(None);
        editor.search.query = "i_uart_sync_flops".into();
        editor.search.filter();
        let h = &editor.search.hits[editor.search.matches[0]];
        assert_eq!(h.name, "i_uart_sync_flops");
        let path = h.module.clone();
        let Destination::Block(id) = h.target else {
            panic!("expected instance")
        };
        editor.activate_hit(path.clone(), Destination::Block(id));
        assert_eq!(editor.module_path(), path);
        assert_eq!(editor.selected, Some(id));
        let pin = editor.project.definitions[&editor.project.instances[&id].definition].ports[0].id;
        let end = End {
            instance: id,
            port: pin,
        };
        editor.activate_hit(path, Destination::Pin(end));
        assert_eq!(editor.focus_port, Some(end));
        editor.start_search(None);
        let reg = editor
            .search
            .hits
            .iter()
            .find_map(|h| {
                if let Destination::Register(id) = h.target {
                    Some(id)
                } else {
                    None
                }
            })
            .unwrap();
        editor.activate_hit(vec![], Destination::Register(reg));
        assert!(editor.registers.open);
    }
}
