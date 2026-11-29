use super::inspector_style as design;
use super::note_view::{NoteKind, NoteView};
use super::*;
use crate::notes::{self, Part, Symbol, Target};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Section {
    Ports,
    Connections,
    Notes,
}

impl Editor {
    fn note_scope(&self, id: Id) -> Vec<Id> {
        let mut scope = vec![id];
        let mut editor = self;
        while let Some((parent, _, _, instance)) = &editor.parent {
            scope.push(*instance);
            editor = parent;
        }
        scope.reverse();
        scope
    }
    pub(super) fn inspector(&mut self, ctx: &Context) {
        if !self.properties {
            return;
        }
        SidePanel::right("properties")
            .frame(
                Frame::NONE
                    .fill(design::PANEL)
                    .inner_margin(Margin::symmetric(12, 8)),
            )
            .resizable(true)
            .default_width(320.)
            .width_range(210.0..=ctx.screen_rect().width().max(420.) * 0.65)
            .show(ctx, |ui| {
                design::apply(ui);
                ui.heading("Properties");
                if self.section == Section::Notes && self.selected.is_some() && self.line.is_none()
                {
                    ui.horizontal_wrapped(|ui| {
                        for keyword in notes::KEYWORDS {
                            ui.monospace(format!("{keyword}."));
                        }
                    });
                }
                ui.add_space(2.);
                ui.separator();
                // Keep the scroll contents inside the user-sized panel, including
                // while egui measures newly visible note suggestions.
                let viewport = ui.available_rect_before_wrap();
                ui.allocate_rect(viewport, Sense::hover());
                let mut content = ui.new_child(UiBuilder::new().max_rect(viewport));
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(&mut content, |ui| {
                        ui.set_min_width(ui.available_width());
                        if let Some(line) = self.line {
                            self.line_inspector(ui, line);
                            return;
                        }
                        let Some(id) = self.selected else {
                            ui.label("Project name");
                            self.dirty |=
                                design::name_field(ui, &mut self.project.name, f32::INFINITY)
                                    .changed();
                            return;
                        };
                        let def = self.project.instances[&id].definition;
                        let boundary = self.project.definitions[&def].boundary_label();
                        if let Some(label) = boundary {
                            ui.small(self.instance_path());
                            ui.strong(label);
                        } else {
                            ui.small(format!(
                                "{} / {}",
                                self.instance_path(),
                                self.project.instances[&id].name
                            ));
                            ui.add_space(3.);
                            design::caption(ui, "Instance");
                            self.dirty |= design::name_field(
                                ui,
                                &mut self.project.instances.get_mut(&id).unwrap().name,
                                f32::INFINITY,
                            )
                            .changed();
                            design::caption(ui, "Definition");
                            self.dirty |= design::name_field(
                                ui,
                                &mut self.project.definitions.get_mut(&def).unwrap().name,
                                f32::INFINITY,
                            )
                            .changed();
                        }
                        ui.add_space(4.);
                        ui.horizontal_wrapped(|ui| {
                            if self.project.definitions[&def]
                                .rtl_type
                                .as_ref()
                                .is_some_and(|k| self.project.modules.contains_key(k))
                                && ui.button("Open instance").clicked()
                            {
                                self.descend = Some((id, None));
                            }
                            let hidden = self.project.review.hidden_blocks.contains(&id);
                            if ui
                                .button(if hidden { "Show block" } else { "Hide block" })
                                .clicked()
                            {
                                if hidden {
                                    self.project.review.hidden_blocks.remove(&id);
                                } else {
                                    self.project.review.hidden_blocks.insert(id);
                                }
                                self.dirty = true;
                            }
                            if boundary.is_some() {
                                return;
                            }
                            ui.menu_button("More", |ui| {
                                if ui.button("Reuse definition").clicked() {
                                    let [x, y] = self.project.layout[&id];
                                    self.selected =
                                        Some(self.project.reuse_instance(id, [x + 32., y + 56.]));
                                    self.dirty = true;
                                    ui.close_menu();
                                }
                                if ui.button("Remove instance").clicked() {
                                    self.project.remove(id);
                                    self.selected = None;
                                    self.first = None;
                                    self.focus_port = None;
                                    self.dirty = true;
                                    ui.close_menu();
                                }
                            });
                        });
                        if self.selected != Some(id) {
                            return;
                        }
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            for (s, title) in [
                                (Section::Ports, "Ports"),
                                (Section::Connections, "Connections"),
                                (Section::Notes, "Notes"),
                            ] {
                                let active = self.section == s;
                                let tab = ui.selectable_label(
                                    active,
                                    RichText::new(title).color(if active {
                                        design::ACCENT
                                    } else {
                                        design::MUTED
                                    }),
                                );
                                if active {
                                    let r = tab.rect.shrink2(vec2(4., 1.));
                                    ui.painter().line_segment(
                                        [r.left_bottom(), r.right_bottom()],
                                        Stroke::new(2., design::ACCENT),
                                    );
                                }
                                if tab.clicked() {
                                    self.section = s;
                                }
                            }
                        });
                        ui.separator();
                        ui.push_id(self.note_scope(id), |ui| match self.section {
                            Section::Ports => self.ports_panel(ui, id),
                            Section::Connections => self.connections_panel(ui, id),
                            Section::Notes => self.notes_panel(ui, id),
                        });
                    });
            });
    }
    fn ports_panel(&mut self, ui: &mut Ui, id: Id) {
        let def = self.project.instances[&id].definition;
        let boundary = self.project.definitions[&def].boundary_output;
        let mut trim = false;
        for p in &mut self.project.definitions.get_mut(&def).unwrap().ports {
            ui.push_id(p.id, |ui| {
                let name_width = (ui.available_width() - 158.).clamp(86., 430.);
                ui.horizontal_wrapped(|ui| {
                    ui.add_sized(
                        [30., 26.],
                        Label::new(
                            RichText::new(if boundary.unwrap_or(p.output) {
                                "OUT"
                            } else {
                                "IN"
                            })
                            .monospace()
                            .size(11.)
                            .color(design::MUTED),
                        ),
                    );
                    self.dirty |= design::name_field(ui, &mut p.name, name_width)
                        .on_hover_text("Edit port name")
                        .changed();
                    trim |= design::bit_width(ui, &mut p.width).changed();
                    ui.label(
                        RichText::new(format!("[{}:0]", p.width - 1))
                            .monospace()
                            .size(11.)
                            .color(design::MUTED),
                    );
                });
            });
        }
        if trim {
            self.project.trim_connections();
            self.dirty = true;
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            for (out, label) in [(false, "+ Input"), (true, "+ Output")] {
                if boundary.is_some_and(|direction| direction != out) {
                    continue;
                }
                if ui.button(label).clicked() {
                    self.project
                        .add_port(id, if boundary.is_some() { !out } else { out });
                    self.dirty = true;
                }
            }
        });
    }
    fn connections_panel(&mut self, ui: &mut Ui, id: Id) {
        let mut remove = None;
        let mut any = false;
        let mut navigate = None;
        for (i, w) in self
            .project
            .connections
            .iter()
            .enumerate()
            .filter(|(_, w)| w.from.instance == id || w.to.instance == id)
        {
            any = true;
            ui.push_id(i, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.link(self.end_label(w.from)).clicked() {
                        navigate = Some((w.from, w.from.instance));
                    }
                    ui.label("→");
                    if ui.link(self.end_label(w.to)).clicked() {
                        navigate = Some((w.from, w.to.instance));
                    }
                    ui.small(format!("{} bit", w.width));
                    if ui.small_button("Disconnect").clicked() {
                        remove = Some(i);
                    }
                })
            });
            ui.separator();
        }
        if let Some((end, block)) = navigate {
            self.line = Some(Line::Signal(end));
            self.navigation = Some(Navigate::Instance(block));
        }
        if !any {
            ui.weak("No connections");
        }
        if let Some(i) = remove {
            self.project.connections.remove(i);
            self.dirty = true;
        }
    }
    fn notes_panel(&mut self, ui: &mut Ui, id: Id) {
        ui.style_mut().wrap_mode = Some(TextWrapMode::Wrap);
        if self.note_pick.as_ref().is_some_and(|p| p.owner == id) {
            if let Some(prompt) = self.pick_prompt() {
                ui.label(prompt);
            }
            if ui.button("Cancel (Esc)").clicked() {
                self.note_pick = None;
            }
            return;
        }
        let mut symbols = notes::symbols(&self.project, id);
        let mut note = self.project.notes.remove(&id).unwrap_or_default();
        for entry in note.functions.iter().chain(&note.checks) {
            super::note_pick::extend_symbols(&self.project, id, &entry.body, &mut symbols);
        }
        let inside = self.project.definitions[&self.project.instances[&id].definition]
            .rtl_type
            .as_ref()
            .is_some_and(|key| self.project.modules.contains_key(key));
        let mut jump = None;
        let filter = self.note_view.filter(|v| v.owner == id);
        if filter.is_some() && ui.small_button("All notes").clicked() {
            self.note_view = None;
        }
        for (kind, heading, add, entries) in [
            (
                NoteKind::Function,
                "Function notes",
                "+ Function note",
                &mut note.functions,
            ),
            (
                NoteKind::Verification,
                "Verification notes",
                "+ Verification note",
                &mut note.checks,
            ),
        ] {
            if self
                .note_view
                .is_some_and(|v| v.owner == id && v.kind != kind)
            {
                continue;
            }
            ui.push_id(heading, |ui| {
                ui.strong(heading);
                let mut remove = None;
                for (i, entry) in entries.iter_mut().enumerate() {
                    ui.push_id(i, |ui| {
                        let selected = self
                            .note_view
                            .is_some_and(|v| v.owner == id && v.kind == kind && v.entry == Some(i));
                        let caption = if entry.title.trim().is_empty() {
                            format!(
                                "{} {}",
                                if kind == NoteKind::Function {
                                    "Function"
                                } else {
                                    "Check"
                                },
                                i + 1
                            )
                        } else {
                            entry.title.clone()
                        };
                        if ui
                            .selectable_label(selected, caption)
                            .on_hover_text("Show or hide references in this drawing")
                            .clicked()
                        {
                            self.note_view = Some(NoteView {
                                owner: id,
                                kind,
                                entry: (!selected).then_some(i),
                            });
                        }
                        ui.horizontal(|ui| {
                            ui.label("Title");
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.small_button("Remove").clicked() {
                                    remove = Some(i);
                                }
                                self.dirty |=
                                    design::name_field(ui, &mut entry.title, ui.available_width())
                                        .changed();
                            });
                        });
                        let field = ui.make_persistent_id("note_text");
                        note_field(
                            ui,
                            &mut entry.body,
                            &symbols,
                            &mut self.dirty,
                            &mut jump,
                            kind == NoteKind::Function,
                        );
                        if kind == NoteKind::Function {
                            let pending: std::collections::BTreeSet<_> = entry
                                .body
                                .iter()
                                .filter_map(|part| {
                                    if let Part::Pending(name) = part {
                                        Some(name.as_str())
                                    } else {
                                        None
                                    }
                                })
                                .collect();
                            for label in pending {
                                ui.horizontal_wrapped(|ui| {
                                    ui.colored_label(
                                        Color32::from_rgb(237, 159, 75),
                                        format!("Unimplemented · {label}"),
                                    );
                                    let here = ui.small_button("Link in drawing").clicked();
                                    let within =
                                        inside && ui.small_button("Link inside module").clicked();
                                    if here || within {
                                        self.start_pick(
                                            ui, field, id, false, i, entry, &symbols, within,
                                        );
                                        if let Some(pick) = &mut self.note_pick {
                                            pick.pending = Some(label.to_owned());
                                        }
                                    }
                                });
                            }
                        }
                        ui.horizontal_wrapped(|ui| {
                            let from_sheet = ui.small_button("Pick from drawing").clicked();
                            let from_inside =
                                inside && ui.small_button("Pick inside module").clicked();
                            if from_sheet || from_inside {
                                self.start_pick(
                                    ui,
                                    field,
                                    id,
                                    heading == "Verification notes",
                                    i,
                                    entry,
                                    &symbols,
                                    from_inside,
                                );
                            }
                        });
                    });
                }
                if let Some(i) = remove {
                    entries.remove(i);
                    if let Some(v) = &mut self.note_view {
                        v.entry = None;
                    }
                    self.dirty = true;
                }
                if ui.button(add).clicked() {
                    entries.push(notes::NoteEntry::default());
                    self.dirty = true;
                }
            });
            ui.separator();
        }
        notes::put(&mut self.project.notes, id, note);
        match jump {
            Some(Target::Rdl(key)) => self.rdl_detail = Some(key),
            Some(target @ (Target::Port(_) | Target::LocalPin(_))) => {
                let end = match target {
                    Target::Port(port) => End { instance: id, port },
                    Target::LocalPin(end) => end,
                    _ => unreachable!(),
                };
                self.selected = Some(end.instance);
                self.focus_port = Some(end);
                self.index.sync(&self.project.connections);
                self.line = self
                    .index
                    .driver(end)
                    .or_else(|| (!self.index.receivers(end).is_empty()).then_some(end))
                    .map(Line::Signal);
                self.navigation = Some(Navigate::Instance(end.instance));
            }
            Some(Target::ChildPin(end)) => {
                self.descend = Some((id, Some(end)));
                self.child_focus = Some(end.instance);
            }
            Some(Target::Child(child)) => {
                self.descend = Some((id, None));
                self.child_focus = Some(child);
            }
            Some(Target::LocalInstance(instance)) => {
                self.line = None;
                self.selected = Some(instance);
                self.navigation = Some(Navigate::Instance(instance));
            }
            None => {}
        }
    }
}

fn note_field(
    ui: &mut Ui,
    parts: &mut Vec<Part>,
    symbols: &[Symbol],
    dirty: &mut bool,
    jump: &mut Option<Target>,
    allow_pending: bool,
) {
    let id = ui.make_persistent_id("note_text");
    let old = notes::render(parts, symbols);
    let mut text = old.clone();
    let active = eframe::egui::Id::new("active_note_field");
    let prior = ui
        .data(|d| d.get_temp::<(eframe::egui::Id, usize)>(active))
        .filter(|(field, _)| *field == id);
    let mut accept = false;
    let mut step = 0isize;
    if ui.memory(|m| m.has_focus(id))
        && prior.is_some_and(|(_, caret)| {
            notes::completion(&old, caret, parts, symbols, allow_pending).is_some()
        })
    {
        ui.input_mut(|i| {
            accept = i.consume_key(Modifiers::NONE, Key::Tab);
            if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
                step = 1;
            }
            if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                step = -1;
            }
        });
    }
    let output = TextEdit::multiline(&mut text)
        .id(id)
        .desired_width(f32::INFINITY)
        .margin(Margin::symmetric(7, 5))
        .desired_rows(2)
        .hint_text("Write a note")
        .show(ui);
    if output.response.changed() {
        notes::edit(parts, symbols, &old, &text);
        *dirty = true;
    }

    if output.response.has_focus() {
        if let Some(c) = output.cursor_range {
            let byte = text
                .char_indices()
                .nth(c.primary.ccursor.index)
                .map_or(text.len(), |(i, _)| i);
            ui.data_mut(|d| d.insert_temp(active, (id, byte)));
        }
    }
    if let Some((_, caret)) = ui
        .data(|d| d.get_temp::<(eframe::egui::Id, usize)>(active))
        .filter(|(field, _)| *field == id)
    {
        if let Some((range, options)) =
            notes::completion(&text, caret, parts, symbols, allow_pending)
        {
            let list_id = id.with("completion_index");
            let prefix = &text[range.start..caret];
            let prior_index = ui
                .data(|d| d.get_temp::<(usize, String, usize)>(list_id))
                .filter(|(start, token, _)| *start == range.start && token == prefix)
                .map_or(0, |(_, _, index)| index);
            let index = prior_index
                .saturating_add_signed(step)
                .min(options.len() - 1);
            ui.data_mut(|d| d.insert_temp(list_id, (range.start, prefix.to_owned(), index)));
            let mut chosen = (accept && !options[index].pending).then_some(index);
            ScrollArea::vertical()
                .id_salt("suggestions")
                .max_height(115.)
                .show(ui, |ui| {
                    for (i, s) in options.iter().enumerate() {
                        let row =
                            ui.selectable_label(i == index, format!("{}   {}", s.label, s.detail));
                        if i == index && step != 0 {
                            row.scroll_to_me(None);
                        }
                        if row.clicked() {
                            chosen = Some(i);
                        }
                    }
                });
            if let Some(s) = chosen.map(|i| &options[i]) {
                let next = text[..range.start].chars().count() + s.label.chars().count();
                let byte = range.start + s.label.len();
                notes::replace(parts, symbols, range, s.part());
                let mut state = output.state;
                state
                    .cursor
                    .set_char_range(Some(eframe::egui::text::CCursorRange::one(
                        eframe::egui::text::CCursor::new(next),
                    )));
                state.store(ui.ctx(), id);
                ui.memory_mut(|m| m.request_focus(id));
                ui.data_mut(|d| {
                    d.remove::<(usize, String, usize)>(list_id);
                    d.insert_temp(active, (id, byte));
                });
                ui.ctx().request_repaint();
                *dirty = true;
            }
            // Keep egui's global focus traversal from taking Tab or the arrows
            // before the next frame can route them to this suggestion list.
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    id,
                    EventFilter {
                        tab: true,
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        ..Default::default()
                    },
                )
            });
        }
    }
    ui.horizontal_wrapped(|ui| {
        for part in parts.iter() {
            if let Part::Reference { target, label } = part {
                if let Some(s) = symbols.iter().find(|s| s.target == *target) {
                    if ui.link(&s.label).on_hover_text(&s.detail).clicked() {
                        *jump = Some(*target);
                    }
                } else {
                    let status = if matches!(target, Target::Rdl(_)) {
                        "Missing from RDL"
                    } else {
                        "Missing"
                    };
                    ui.weak(format!("{status} · {label}"));
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn regs_input_notes_complete_local_modules_and_keep_panel_width() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("examples/uart16550/siliconworks");
        let mut editor = Editor::with_project(Project::load(&dir).unwrap());
        let regs = *editor
            .project
            .instances
            .iter()
            .find(|(_, i)| i.name == "regs")
            .unwrap()
            .0;
        editor.enter_module(regs, None);
        let owner = *editor
            .project
            .instances
            .iter()
            .find(|(_, i)| i.name == "$inputs")
            .unwrap()
            .0;
        let symbols = notes::symbols(&editor.project, owner);
        let clk = symbols.iter().find(|s| s.label == "outputs.clk").unwrap();
        let mut body = vec![
            Part::Reference {
                target: clk.target,
                label: clk.label.clone(),
            },
            Part::Text(" this signal is a clk and connected to modules.".into()),
        ];
        let text = notes::render(&body, &symbols);
        let (range, candidates) =
            notes::completion(&text, text.len(), &body, &symbols, false).unwrap();
        let receiver = candidates
            .iter()
            .find(|s| s.label == "modules.receiver")
            .unwrap();
        let Some(Target::LocalInstance(receiver_id)) = receiver.target else {
            panic!("expected local module")
        };
        notes::replace(&mut body, &symbols, range, receiver.part());
        let ctx = Context::default();
        editor.selected = Some(owner);
        editor.section = Section::Notes;
        let frame = |editor: &mut Editor, events| {
            ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280., 800.))),
                    events,
                    ..Default::default()
                },
                |ctx| editor.inspector(ctx),
            )
        };
        frame(&mut editor, vec![]);
        let panel_width = || {
            eframe::egui::containers::panel::PanelState::load(
                &ctx,
                eframe::egui::Id::new("properties"),
            )
            .unwrap()
            .rect
            .width()
        };
        let initial_width = panel_width();
        body.push(Part::Text(" long note".repeat(100)));
        editor
            .project
            .notes
            .entry(owner)
            .or_default()
            .functions
            .push(notes::NoteEntry {
                title: "long title".repeat(30),
                body,
            });
        for _ in 0..3 {
            frame(&mut editor, vec![]);
            assert!((initial_width - panel_width()).abs() < 1.);
        }
        // Shorten the body to bring its reference link into the viewport.
        editor.project.notes.get_mut(&owner).unwrap().functions[0]
            .body
            .pop();
        // Let the vertical scrollbar settle after reducing the note height.
        for _ in 0..30 {
            frame(&mut editor, vec![]);
        }
        let draw = frame(&mut editor, vec![]);
        let pos = draw
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == "modules.receiver" => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap();
        for pressed in [true, false] {
            frame(
                &mut editor,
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
        assert_eq!(editor.selected, Some(receiver_id));
        assert!(editor.descend.is_none());
    }
    #[test]
    fn editor_accepts_typed_completion_with_tab() {
        let ctx = Context::default();
        let symbols = [
            Symbol {
                target: Target::Port(4),
                label: "inputs.clear".into(),
                detail: String::new(),
            },
            Symbol {
                target: Target::Port(5),
                label: "inputs.clk".into(),
                detail: "IN · 1 bit".into(),
            },
            Symbol {
                target: Target::Port(6),
                label: "outputs.done".into(),
                detail: String::new(),
            },
            Symbol {
                target: Target::Child(7),
                label: "modules.regs".into(),
                detail: String::new(),
            },
        ];
        let mut parts = vec![];
        let mut dirty = false;
        let mut jump = None;
        let mut frame = |events: Vec<Event>, request: bool| {
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(640., 480.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        if request {
                            let id = ui.make_persistent_id("note_text");
                            ui.memory_mut(|m| m.request_focus(id));
                        }
                        note_field(ui, &mut parts, &symbols, &mut dirty, &mut jump, true);
                    });
                },
            );
        };
        frame(vec![], true);
        let key = |key| {
            vec![Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }]
        };
        frame(vec![Event::Text("i".into())], false);
        frame(key(Key::Tab), false);
        frame(key(Key::ArrowDown), false);
        frame(
            vec![Event::Key {
                key: Key::Tab,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            false,
        );
        for namespace in ["outputs.", "module."] {
            frame(vec![Event::Text(namespace.into())], false);
            frame(
                vec![Event::Key {
                    key: Key::Tab,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }],
                false,
            );
        }
        assert_eq!(
            parts,
            [
                Part::Reference {
                    target: Target::Port(5),
                    label: "inputs.clk".into()
                },
                Part::Reference {
                    target: Target::Port(6),
                    label: "outputs.done".into()
                },
                Part::Reference {
                    target: Target::Child(7),
                    label: "modules.regs".into()
                }
            ]
        );
    }
}
