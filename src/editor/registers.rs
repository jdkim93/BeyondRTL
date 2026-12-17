//! Register browsing is session state. Occurrence notes and their references
//! continue to live in the design, including edits on the currently open sheet.
#[path = "register_bits.rs"]
mod bits;
use super::note_view::{NoteKind, NoteView};
use super::*;
use crate::{
    notes::{NoteTree, Part, Target},
    rdl::{Item, Kind as RdlKind, Source},
};
use std::collections::BTreeMap;

#[derive(Default, Clone)]
pub(super) struct RegisterView {
    pub open: bool,
    source: usize,
    selected: Option<Id>,
    query: String,
    pub(super) reveal: bool,
    pub jump: Option<NoteLink>,
}
#[derive(Clone, Copy)]
pub(super) enum NoteQuery {
    Followup,
    Register(Id),
    Verification,
}

#[derive(Clone)]
pub(super) struct NoteLink {
    pub(super) note_id: Option<String>,
    pub(super) reasons: Vec<crate::followup::Issue>,
    pub(super) body: String,
    pub(super) module: Vec<Id>,
    pub(super) owner: Id,
    pub(super) kind: NoteKind,
    pub(super) index: usize,
    pub(super) title: String,
    pub(super) path: String,
}

struct Row<'a> {
    id: Id,
    reg: &'a Item,
    fields: Vec<(Id, &'a Item)>,
}
impl Row<'_> {
    fn access(&self) -> String {
        let mut modes = self
            .fields
            .iter()
            .map(|(_, f)| f.sw_mode())
            .collect::<Vec<_>>();
        modes.sort_unstable();
        modes.dedup();
        if modes.is_empty() {
            return "—".into();
        }
        if modes.len() == 1 { modes[0].into() } else { "Mixed".into() }
    }
    fn matches(&self, query: &str) -> bool {
        self.reg.path.to_lowercase().contains(query)
            || format!("0x{:x}", self.reg.address) == query
            || u64::from_str_radix(query.trim_start_matches("0x"), 16)
                .ok()
                .is_some_and(|a| query.starts_with("0x") && a == self.reg.address)
            || self
                .fields
                .iter()
                .any(|(_, f)| f.path.to_lowercase().contains(query))
    }
}
fn rows(source: &Source) -> Vec<Row<'_>> {
    let mut fields = BTreeMap::<&str, Vec<_>>::new();
    for (&id, item) in &source.items {
        if item.kind == RdlKind::Field {
            if let Some((parent, _)) = item.path.rsplit_once('.') {
                fields.entry(parent).or_default().push((id, item));
            }
        }
    }
    let mut rows = Vec::new();
    for (&id, reg) in &source.items {
        if reg.kind == RdlKind::Register {
            let mut members = fields.remove(reg.path.as_str()).unwrap_or_default();
            members.sort_by_key(|(_, f)| std::cmp::Reverse(f.msb.max(f.lsb)));
            rows.push(Row {
                id,
                reg,
                fields: members,
            });
        }
    }
    rows.sort_by_key(|r| (r.reg.address, &r.reg.path));
    rows
}
fn map_name(s: &Source) -> String {
    s.items
        .values()
        .next()
        .and_then(|i| i.path.split('.').next())
        .map(str::to_owned)
        .unwrap_or_else(|| s.file.display().to_string())
}

impl Editor {
    pub(super) fn close_registers(&mut self) {
        if self.registers.open {
            self.registers.open = false;
            self.note_pick = None;
        }
    }
    pub(super) fn show_register(&mut self, id: Id) {
        if let Some(index) = self
            .project
            .rdl
            .sources
            .iter()
            .position(|s| s.items.contains_key(&id))
        {
            self.registers.source = index;
            self.registers.query.clear();
            self.registers.selected = Some(id);
            self.registers.open = true;
            self.registers.reveal = true;
        }
    }
    pub(super) fn open_register_note(&mut self, link: NoteLink) {
        self.close_registers();
        self.open_tree_target(hierarchy_tree::Target {
            module: link.module,
            block: Some(link.owner),
        });
        self.properties = true;
        self.section = inspector::Section::Notes;
        self.note_view = Some(NoteView {
            owner: link.owner,
            kind: link.kind,
            entry: Some(link.index),
        });
        self.scroll_note = true;
    }
    fn backlinks(&self, id: Id) -> Vec<NoteLink> {
        self.note_links(Some(id))
    }
    pub(super) fn note_links(&self, target: Option<Id>) -> Vec<NoteLink> {
        self.collect_note_links(target.map_or(NoteQuery::Followup, NoteQuery::Register))
    }
    pub(super) fn collect_note_links(&self, query: NoteQuery) -> Vec<NoteLink> {
        // Ancestor projects receive child edits on ascent. Prefer each live editor
        // along the open path so edits are visible before the user navigates up.
        let mut live = BTreeMap::new();
        let mut current = self;
        loop {
            live.insert(current.module_path(), &current.project);
            if let Some((parent, ..)) = &current.parent {
                current = parent
            } else {
                break;
            }
        }
        let mut result = Vec::new();
        fn walk(
            sheet: &Project,
            notes: &NoteTree,
            root: &Project,
            live: &BTreeMap<Vec<Id>, &Project>,
            path: &mut Vec<Id>,
            names: &str,
            query: NoteQuery,
            out: &mut Vec<NoteLink>,
        ) {
            // An open child may have gained its very first note after descent.
            let mut owners = notes
                .keys()
                .copied()
                .collect::<std::collections::BTreeSet<_>>();
            for p in live.keys() {
                if p.len() == path.len() + 1 && p.starts_with(path) {
                    owners.insert(p[path.len()]);
                }
            }
            for owner in owners {
                let Some(instance) = sheet.instances.get(&owner) else {
                    continue;
                };
                let label = format!("{names} / {}", instance.name);
                if let Some(n) = notes.get(&owner) {
                    for kind in [NoteKind::Function, NoteKind::Verification] {
                        for (index, entry) in kind.entries(n).iter().enumerate() {
                            let include=match query {
                                NoteQuery::Verification=>kind==NoteKind::Verification,
                                NoteQuery::Register(id)=>entry.body.iter().any(|p|matches!(p,Part::Reference{target:Target::Rdl(i),..} if *i==id)),
                                NoteQuery::Followup=>!entry.followups.is_empty(),
                            };
                            if include {
                                let body = if matches!(query, NoteQuery::Followup) {
                                    crate::notes::render(&entry.body, &[])
                                } else {
                                    String::new()
                                };
                                out.push(NoteLink {
                                    note_id: entry.note_id.clone(),
                                    body,
                                    reasons: entry.followups.clone(),
                                    module: path.clone(),
                                    owner,
                                    kind,
                                    index,
                                    title: entry.title.clone(),
                                    path: label.clone(),
                                });
                            }
                        }
                    }
                }
                path.push(owner);
                if let Some(active) = live.get(path) {
                    walk(active, &active.notes, root, live, path, &label, query, out);
                } else if let Some(children) = notes
                    .get(&owner)
                    .map(|n| &n.children)
                    .filter(|c| !c.is_empty())
                {
                    if let Some(child) = sheet.definitions[&instance.definition]
                        .rtl_type
                        .as_ref()
                        .and_then(|k| sheet.modules.get(k).or_else(|| root.modules.get(k)))
                    {
                        walk(child, children, root, live, path, &label, query, out);
                    }
                }
                path.pop();
            }
        }
        let p = &current.project;
        walk(
            p,
            &p.notes,
            p,
            &live,
            &mut vec![],
            &p.name,
            query,
            &mut result,
        );
        result
    }
    pub(super) fn register_workspace(&mut self, ctx: &Context) {
        let picking = self.note_pick.is_some();
        let mut insert = None;
        let mut find_refs = None;
        let mut cancel = false;
        SidePanel::right("register_properties")
            .frame(
                Frame::NONE
                    .fill(ctx.style().visuals.window_fill)
                    .inner_margin(Margin::symmetric(12, 9)),
            )
            .default_width(400.)
            .width_range(240.0..=620.)
            .show(ctx, |ui| {
                inspector_style::apply(ui);
                ui.strong("Properties");
                ui.separator();
                let Some(id) = self.registers.selected else {
                    ui.weak("Select a register or field");
                    return;
                };
                let Some((source, item)) = self.project.rdl.lookup(id) else {
                    return;
                };
                let file = source.file.display().to_string();
                let parent = if item.kind == RdlKind::Field {
                    item.path.rsplit_once('.').and_then(|(path, _)| source.items.values()
                        .find(|r| r.kind == RdlKind::Register && r.path == path))
                } else { None };
                let parent = parent.cloned();
                let item = item.clone();
                ScrollArea::vertical()
                    .id_salt(("register_properties", id))
                    .show(ui, |ui| {
                        for entry in parent.iter().chain(std::iter::once(&item)) {
                            if entry.kind == RdlKind::Field { ui.separator(); }
                            ui.small(if entry.kind == RdlKind::Register { "REGISTER" } else { "FIELD" });
                            ui.strong(&entry.path);
                            if let Some(title) = entry.doc_desc_title.as_ref().or(entry.name.as_ref()) {
                                ui.label(title);
                            }
                            ui.label(entry.detail());
                            if let Some(value) = &entry.reset { ui.label(format!("Reset   {value}")); }
                            if let Some(mode) = &entry.onread { ui.label(format!("On read   {} ({mode})", Item::effect_description(mode))); }
                            if let Some(mode) = &entry.onwrite { ui.label(format!("On write   {} ({mode})", Item::effect_description(mode))); }
                            if let Some(mask) = &entry.doc_internal_only {
                                if entry.kind == RdlKind::Register { ui.label("Internal only"); }
                                else {
                                    let base = entry.lsb.unwrap_or(0).min(entry.msb.unwrap_or(0));
                                    let bits: Vec<_> = (0..64).filter(|bit| bits::value_bit(mask,*bit)==Some(true))
                                        .map(|bit| (base as u64 + bit as u64).to_string()).collect();
                                    ui.label(format!("Internal bits   {}", bits.join(", ")));
                                }
                            }
                            if let Some(remark) = &entry.doc_remark { ui.label(format!("Remark   {remark}")); }
                            if let Some(desc) = &entry.description { ui.add(Label::new(desc).wrap()); }
                        }
                        ui.add_space(4.);
                        inspector_style::caption(ui, "Source");
                        ui.weak(file);
                        if picking && ui.button("Insert in note").clicked() {
                            insert = Some(id);
                            return;
                        }
                        ui.separator();
                        ui.strong("Referenced by");
                        let links = self.backlinks(id);
                        if links.is_empty() {
                            ui.weak("No linked notes");
                        }
                        for link in links {
                            let kind = if link.kind == NoteKind::Function {
                                "Function"
                            } else {
                                "Verification"
                            };
                            ui.label(&link.path);
                            let title = if link.title.is_empty() {
                                format!("Note {}", link.index + 1)
                            } else {
                                link.title.clone()
                            };
                            if ui
                                .add_enabled(
                                    !picking,
                                    Button::new(format!("{kind} · {title}")).wrap(),
                                )
                                .clicked()
                            {
                                self.registers.jump = Some(link);
                            }
                        }
                    });
            });
        CentralPanel::default()
            .frame(
                Frame::NONE
                    .fill(ctx.style().visuals.panel_fill)
                    .inner_margin(Margin::symmetric(14, 10)),
            )
            .show(ctx, |ui| {
                inspector_style::apply(ui);
                let sources = &self.project.rdl.sources;
                if sources.is_empty() {
                    ui.heading("Registers");
                    ui.label("Choose File → Import SystemRDL to load a register map.");
                    return;
                }
                let view = &mut self.registers;
                view.source = view.source.min(sources.len() - 1);
                ui.horizontal_wrapped(|ui| {
                    ComboBox::from_id_salt("register_map")
                        .selected_text(map_name(&sources[view.source]))
                        .show_ui(ui, |ui| {
                            for (i, s) in sources.iter().enumerate() {
                                if ui
                                    .selectable_value(&mut view.source, i, map_name(s))
                                    .on_hover_text(s.file.display().to_string())
                                    .changed()
                                {
                                    view.selected = None;
                                    view.query.clear();
                                    view.reveal = true;
                                }
                            }
                        });
                    inspector_style::search_field(
                        ui,
                        &mut view.query,
                        "Search name, field or 0x address",
                        240.,
                    );
                    if ui
                        .button(if picking { "Cancel" } else { "← Diagram" })
                        .clicked()
                    {
                        view.open = false;
                        cancel = picking;
                    }
                });
                ui.separator();
                let all = rows(&sources[view.source]);
                let query = view.query.trim().to_lowercase();
                let visible = all.iter().filter(|r| r.matches(&query)).collect::<Vec<_>>();
                let mut current = visible
                    .iter()
                    .find(|r| {
                        Some(r.id) == view.selected
                            || r.fields.iter().any(|(id, _)| Some(*id) == view.selected)
                    })
                    .map(|r| r.id);
                if current.is_none() {
                    current = visible.first().map(|r| r.id);
                    view.selected = current;
                }
                let cols = [0., 0.16, 0.46, 0.59, 0.71];
                let row_ui = |ui: &mut Ui, rect: Rect, values: [String; 5], color: Color32| {
                    for (i, v) in values.iter().enumerate() {
                        let x = rect.left() + rect.width() * cols[i] + 5.;
                        let right = if i + 1 == cols.len() {
                            rect.right()
                        } else {
                            rect.left() + rect.width() * cols[i + 1]
                        };
                        ui.painter()
                            .with_clip_rect(
                                Rect::from_min_max(pos2(x, rect.top()), pos2(right, rect.bottom()))
                                    .intersect(ui.clip_rect()),
                            )
                            .text(
                                pos2(x, rect.center().y),
                                Align2::LEFT_CENTER,
                                v,
                                FontId::monospace(inspector_style::DATA_TEXT_SIZE),
                                color,
                            );
                    }
                };
                let (head, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 22.), Sense::hover());
                ui.painter().rect_filled(head, 3., ui.visuals().window_fill);
                row_ui(
                    ui,
                    head,
                    ["Address", "Register", "SW", "Bits", "Reset"].map(str::to_owned),
                    ui.visuals().text_color(),
                );
                let mut scroll = ScrollArea::vertical()
                    .id_salt(("register_table", view.source))
                    .max_height(ui.available_height() * 0.58)
                    .auto_shrink([false, true]);
                let reveal_field = view.reveal;
                if view.reveal {
                    if let Some(i) = visible.iter().position(|r| Some(r.id) == current) {
                        scroll = scroll
                            .vertical_scroll_offset(i as f32 * (Icon::BUTTON_HEIGHT + ui.spacing().item_spacing.y));
                    }
                    view.reveal = false;
                }
                scroll.show_rows(ui, Icon::BUTTON_HEIGHT, visible.len(), |ui, range| {
                    for r in &visible[range] {
                        let (rect, _) =
                            ui.allocate_exact_size(vec2(ui.available_width(), Icon::BUTTON_HEIGHT), Sense::hover());
                        let mut hit = rect;
                        if picking && !r.fields.is_empty() {
                            hit.max.x -= 52.;
                        }
                        let response =
                            ui.interact(hit, ui.id().with(("register_row", r.id)), Sense::click());
                        if current == Some(r.id) || response.hovered() {
                            ui.painter().rect_filled(
                                rect,
                                3.,
                                if current == Some(r.id) { ui.visuals().selection.bg_fill } else { ui.visuals().widgets.hovered.weak_bg_fill },
                            );
                        }
                        row_ui(
                            ui,
                            hit,
                            [
                                format!("0x{:02X}", r.reg.address),
                                r.reg
                                    .path
                                    .split_once('.')
                                    .map_or(&*r.reg.path, |(_, s)| s)
                                    .into(),
                                r.access(),
                                r.reg.width.unwrap_or(0).to_string(),
                                bits::reset_summary(r),
                            ],
                            ui.visuals().text_color(),
                        );
                        if hit.width() < rect.width() {
                            let browse = Rect::from_min_max(hit.right_top(), rect.right_bottom());
                            if ui
                                .put(browse, Button::new("Fields"))
                                .on_hover_text("Browse fields in this register")
                                .clicked()
                            {
                                view.selected = Some(r.id);
                            }
                        }
                        if !picking {
                            super::search::reference_menu(&response, r.id, &mut find_refs);
                        }
                        if response.on_hover_text(&r.reg.path).clicked() {
                            if picking {
                                insert = Some(r.id);
                                continue;
                            }
                            let matched = r.fields.iter().find(|(_, f)| {
                                !query.is_empty()
                                    && !r.reg.path.to_lowercase().contains(&query)
                                    && f.path.to_lowercase().contains(&query)
                            });
                            view.selected = Some(matched.map_or(r.id, |(id, _)| *id));
                        }
                    }
                });
                if visible.is_empty() {
                    ui.weak("No matching registers");
                }
                let Some(row) = all.iter().find(|r| {
                    Some(r.id) == view.selected
                        || r.fields.iter().any(|(id, _)| Some(*id) == view.selected)
                }) else {
                    return;
                };
                ui.separator();
                ScrollArea::vertical()
                    .id_salt("register_detail")
                    .show(ui, |ui| {
                        bits::detail(
                            ui,
                            row,
                            &mut view.selected,
                            reveal_field,
                            picking,
                            &mut insert,
                            &mut find_refs,
                        );
                    });
            });
        if let Some(id) = find_refs {
            self.start_search(Some(super::search::Reference::Register(id)));
        }
        if cancel {
            self.cancel_note_pick(ctx);
        }
        if let Some(id) = insert {
            if let Some(pick) = self.note_pick.take() {
                self.registers.open = false;
                self.finish_note_pick(ctx, pick, Target::Rdl(id));
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::{self, NoteEntry};
    fn uart() -> Editor {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/uart16550");
        Editor::with_project(crate::project_files::load(&dir).unwrap())
    }
    fn field(editor: &Editor, path: &str) -> Id {
        editor
            .project
            .rdl
            .sources
            .iter()
            .flat_map(|s| &s.items)
            .find(|(_, i)| i.path == path)
            .map(|(&id, _)| id)
            .unwrap()
    }
    #[test]
    fn search_preserves_address_aliases_and_bit_order() {
        let e = uart();
        let rows = rows(&e.project.rdl.sources[0]);
        let aliases = rows
            .iter()
            .filter(|r| r.matches("0x00"))
            .map(|r| (&*r.reg.path, r.access()))
            .collect::<Vec<_>>();
        assert_eq!(
            aliases,
            vec![("uart16550.rbr", "RO".into()), ("uart16550.thr", "WO".into())]
        );
        let matches = rows
            .iter()
            .filter(|r| r.matches("dlab"))
            .collect::<Vec<_>>();
        assert_eq!(matches.len(), 1);
        let r = matches[0];
        assert_eq!(r.reg.path, "uart16550.lcr");
        assert!(r.reg.description.is_some());
        assert_eq!(r.fields[0].1.path, "uart16550.lcr.dlab");
        assert_eq!(r.fields[0].1.reset.as_deref(), Some("0x0"));
        assert_eq!(r.fields.last().unwrap().1.lsb, Some(0));
    }
    #[test]
    fn reset_summary_preserves_unknowns_and_field_offsets() {
        let e = uart();
        let rows = rows(&e.project.rdl.sources[0]);
        let mut row = rows
            .into_iter()
            .find(|r| r.reg.path.ends_with(".lcr"))
            .unwrap();
        assert_eq!(bits::reset_summary(&row), "0x03");
        let mut field = row.fields[0].1.clone();
        field.reset = Some("external_reset".into());
        row.fields[0].1 = &field;
        assert_eq!(bits::reset_summary(&row), "0x?3");
    }
    #[test]
    fn round_trip_keeps_viewport_and_resolves_live_occurrence_notes() {
        let mut e = uart();
        let key = field(&e, "uart16550.lcr.dlab");
        let link = e
            .backlinks(key)
            .into_iter()
            .find(|l| l.title == "분주기 프로그래밍")
            .unwrap();
        e.open_register_note(link);
        let owner = e.selected.unwrap();
        e.pan = vec2(73., 24.);
        e.zoom = 0.72;
        let before = e.location();
        e.show_register(key);
        e.record_move(before);
        let ctx = Context::default();
        let mouse = |e: &mut Editor, button| {
            let raw = RawInput {
                events: vec![Event::PointerButton {
                    pos: Pos2::ZERO,
                    button,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                }],
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                e.workspace_navigation(ctx);
            });
        };
        mouse(&mut e, PointerButton::Extra1);
        assert!(!e.registers.open);
        assert_eq!(e.note_view.unwrap().owner, owner);
        assert_eq!((e.pan, e.zoom), (vec2(73., 24.), 0.72));
        mouse(&mut e, PointerButton::Extra2);
        assert!(e.registers.open);
        assert_eq!(e.registers.selected, Some(key));
        e.close_registers();
        assert_eq!((e.pan, e.zoom), (vec2(73., 24.), 0.72));
        assert_eq!(e.note_view.unwrap().owner, owner);
        e.enter_module(owner, None);
        let local = *e.project.instances.keys().next().unwrap();
        e.project
            .notes
            .entry(local)
            .or_default()
            .checks
            .push(NoteEntry {
                note_id: None,
                followups: vec![],
                title: "Live edit".into(),
                body: vec![Part::Reference {
                    target: Target::Rdl(key),
                    label: "fields.uart16550.lcr.dlab".into(),
                }],
            });
        let links = e.backlinks(key);
        assert_eq!(links.iter().filter(|l| l.title == "Live edit").count(), 1);
        e.open_register_note(links.into_iter().find(|l| l.title == "Live edit").unwrap());
        assert_eq!(e.selected, Some(local));
        assert!(e.note_view.unwrap().kind == NoteKind::Verification);
        e.show_register(key);
        let ctx = Context::default();
        let frame = ctx.run(RawInput::default(), |ctx| e.register_workspace(ctx));
        assert!(!frame.shapes.is_empty());
        e.leave_module();
        assert_eq!(e.registers.selected, Some(key));
    }
    #[test]
    fn explicit_register_pick_replaces_korean_selection_and_supports_undo() {
        let mut e = uart();
        let key = field(&e, "divisor_bank.dll.value");
        let owner = e.selected.unwrap();
        let entry = NoteEntry {
            note_id: None,
            followups: vec![],
            title: "Cursor".into(),
            body: vec![Part::Text("앞중뒤".into())],
        };
        e.project
            .notes
            .entry(owner)
            .or_default()
            .checks
            .insert(0, entry.clone());
        e.history.record(&e.project, false);
        let symbols = notes::symbols(&e.project, owner);
        let ctx = Context::default();
        let _ = ctx.run(RawInput::default(), |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                let field = ui.make_persistent_id("note");
                let mut state = TextEdit::load_state(ctx, field).unwrap_or_default();
                state
                    .cursor
                    .set_char_range(Some(eframe::egui::text::CCursorRange::two(
                        eframe::egui::text::CCursor::new(1),
                        eframe::egui::text::CCursor::new(2),
                    )));
                state.store(ctx, field);
                e.start_pick(ui, field, owner, true, 0, &entry, &symbols, false);
                let pick = e.note_pick.take().unwrap();
                e.finish_note_pick(ctx, pick, Target::Rdl(key));
            });
        });
        assert_eq!(
            notes::render(&e.project.notes[&owner].checks[0].body, &symbols),
            "앞fields.divisor_bank.dll.value뒤"
        );
        e.history.record(&e.project, false);
        e.history_step(false);
        assert_eq!(e.project.notes[&owner].checks[0].body, entry.body);
    }
}
