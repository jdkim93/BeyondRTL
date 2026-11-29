use super::inspector_style as design;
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
                ui.add_space(2.);
                ui.separator();
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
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
        let symbols = notes::symbols(&self.project, id);
        let mut note = self.project.notes.remove(&id).unwrap_or_default();
        let mut jump = None;
        for (heading, add, entries) in [
            ("Function notes", "+ Function note", &mut note.functions),
            (
                "Verification notes",
                "+ Verification note",
                &mut note.checks,
            ),
        ] {
            ui.push_id(heading, |ui| {
                ui.strong(heading);
                let mut remove = None;
                for (i, entry) in entries.iter_mut().enumerate() {
                    ui.push_id(i, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Title");
                            self.dirty |= design::name_field(
                                ui,
                                &mut entry.title,
                                (ui.available_width() - 67.).max(45.),
                            )
                            .changed();
                            if ui.small_button("Remove").clicked() {
                                remove = Some(i);
                            }
                        });
                        note_field(ui, &mut entry.body, &symbols, &mut self.dirty, &mut jump);
                    });
                }
                if let Some(i) = remove {
                    entries.remove(i);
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
            Some(Target::Port(port)) => {
                let end = End { instance: id, port };
                self.focus_port = Some(end);
                self.index.sync(&self.project.connections);
                self.line = self
                    .index
                    .driver(end)
                    .or_else(|| (!self.index.receivers(end).is_empty()).then_some(end))
                    .map(Line::Signal);
                self.navigation = Some(Navigate::Instance(id));
            }
            Some(Target::Child(child)) => {
                self.descend = Some((id, None));
                self.child_focus = Some(child);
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
) {
    let id = ui.make_persistent_id("note_text");
    let old = notes::render(parts, symbols);
    let mut text = old.clone();
    let active = eframe::egui::Id::new("active_note_field");
    let prior = ui
        .data(|d| d.get_temp::<(eframe::egui::Id, usize)>(active))
        .filter(|(field, _)| *field == id);
    let accept = ui.memory(|m| m.has_focus(id))
        && prior.is_some_and(|(_, caret)| notes::completion(&old, caret, parts, symbols).is_some())
        && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Tab));
    let output = TextEdit::multiline(&mut text)
        .id(id)
        .desired_width(f32::INFINITY)
        .margin(Margin::symmetric(7, 5))
        .desired_rows(2)
        .hint_text("inputs.  ·  outputs.  ·  modules.")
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
        if let Some((range, options)) = notes::completion(&text, caret, parts, symbols) {
            let mut chosen = accept.then(|| options[0]);
            ScrollArea::vertical()
                .id_salt("suggestions")
                .max_height(115.)
                .show(ui, |ui| {
                    for s in options {
                        if ui
                            .selectable_label(false, format!("{}   {}", s.label, s.detail))
                            .clicked()
                        {
                            chosen = Some(s);
                        }
                    }
                });
            if let Some(s) = chosen {
                let next = text[..range.start].chars().count() + s.label.chars().count();
                notes::replace(
                    parts,
                    symbols,
                    range,
                    Part::Reference {
                        target: s.target,
                        label: s.label.clone(),
                    },
                );
                let mut state = output.state;
                state
                    .cursor
                    .set_char_range(Some(eframe::egui::text::CCursorRange::one(
                        eframe::egui::text::CCursor::new(next),
                    )));
                state.store(ui.ctx(), id);
                ui.memory_mut(|m| m.request_focus(id));
                ui.data_mut(|d| d.remove::<(eframe::egui::Id, usize)>(active));
                *dirty = true;
            }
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
                    ui.weak(format!("Missing · {label}"));
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn editor_accepts_typed_completion_with_tab() {
        let ctx = Context::default();
        let symbols = [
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
                        note_field(ui, &mut parts, &symbols, &mut dirty, &mut jump);
                    });
                },
            );
        };
        frame(vec![], true);
        frame(vec![Event::Text("inputs.c".into())], false);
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
