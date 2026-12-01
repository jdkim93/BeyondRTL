//! A one-shot drawing selection is tied to a specific note and text selection.
use super::*;
use crate::notes::{self, NoteEntry, Part, Symbol, Target};
use eframe::egui;

pub(super) enum Hit {
    Block(Id),
    Pin(End),
}

pub(super) struct Pick {
    pub owner: Id,
    check: bool,
    index: usize,
    field: egui::Id,
    text: String,
    range: std::ops::Range<usize>,
    inside: Option<Box<Editor>>,
    pub pending: Option<String>,
    pub replace: Option<Target>,
}

pub(super) fn extend_symbols(
    project: &Project,
    owner: Id,
    body: &[Part],
    symbols: &mut Vec<Symbol>,
) {
    for part in body {
        if let Part::Reference { target, .. } = part {
            if !symbols.iter().any(|s| s.target == *target) {
                if let Some(s) = notes::resolve(project, owner, *target) {
                    symbols.push(s);
                }
            }
        }
    }
}

impl Editor {
    fn restore_note_focus(ctx: &Context, field: egui::Id) {
        ctx.data_mut(|d| d.insert_temp(field.with("restore_focus"), true));
        ctx.memory_mut(|m| m.request_focus(field));
        ctx.request_repaint();
    }

    pub(super) fn cancel_note_pick(&mut self, ctx: &Context) {
        if let Some(pick) = self.note_pick.take() {
            self.registers.open = false;
            Self::restore_note_focus(ctx, pick.field);
        }
    }

    pub(super) fn pick_prompt(&self) -> Option<String> {
        let pick = self.note_pick.as_ref()?;
        let drawing = if pick.inside.is_some() {
            &self.project.instances.get(&pick.owner)?.name
        } else {
            &self.project.name
        };
        Some(format!(
            "Picking in {drawing} · click a block, port or signal wire"
        ))
    }

    pub(super) fn start_pick(
        &mut self,
        ui: &Ui,
        field: egui::Id,
        owner: Id,
        check: bool,
        index: usize,
        entry: &NoteEntry,
        symbols: &[Symbol],
        inside: bool,
    ) {
        let text = notes::render(&entry.body, symbols);
        let byte = |c: usize| text.char_indices().nth(c).map_or(text.len(), |(i, _)| i);
        let range = TextEdit::load_state(ui.ctx(), field)
            .and_then(|s| s.cursor.char_range())
            .map(|r| {
                let [a, b] = r.sorted();
                byte(a.index)..byte(b.index)
            })
            .unwrap_or(text.len()..text.len());
        let preview = if inside {
            let def = &self.project.definitions[&self.project.instances[&owner].definition];
            let Some(sheet) = def
                .rtl_type
                .as_ref()
                .and_then(|key| self.project.modules.get(key))
            else {
                return;
            };
            let mut preview = Editor::with_project(sheet.clone());
            preview.theme = self.theme;
            preview.grid = self.grid;
            preview.grid_pattern = self.grid_pattern;
            preview.navigation = Some(Navigate::Fit);
            Some(Box::new(preview))
        } else {
            None
        };
        self.choose(Tool::Select);
        self.note_pick = Some(Pick {
            owner,
            check,
            index,
            field,
            text,
            range,
            inside: preview,
            pending: None,
            replace: None,
        });
    }

    pub(super) fn note_pick_canvas(&mut self, ui: &mut Ui) {
        let mut pick = self.note_pick.take().unwrap();
        if self.selected != Some(pick.owner)
            || !self.properties
            || self.line.is_some()
            || self.section != inspector::Section::Notes
        {
            return;
        }
        let inside = pick.inside.is_some();
        let hit = if let Some(preview) = &mut pick.inside {
            ui.push_id("inside_pick", |ui| preview.draw_canvas(ui, true))
                .inner
        } else {
            self.draw_canvas(ui, true)
        };
        let Some(hit) = hit else {
            self.note_pick = Some(pick);
            return;
        };
        let target = match hit {
            Hit::Block(id) if inside => Target::Child(id),
            Hit::Block(id) => Target::LocalInstance(id),
            Hit::Pin(e) if inside => Target::ChildPin(e),
            Hit::Pin(e) if e.instance == pick.owner => Target::Port(e.port),
            Hit::Pin(e) => Target::LocalPin(e),
        };
        self.finish_note_pick(ui.ctx(), pick, target);
    }
    pub(super) fn finish_note_pick(&mut self, ctx: &Context, pick: Pick, target: Target) {
        let Some(symbol) = notes::resolve(&self.project, pick.owner, target) else {
            return;
        };
        let Some(notes) = self.project.notes.get(&pick.owner) else {
            return;
        };
        let entries = if pick.check {
            &notes.checks
        } else {
            &notes.functions
        };
        let Some(entry) = entries.get(pick.index) else {
            return;
        };
        let mut symbols = notes::symbols(&self.project, pick.owner);
        extend_symbols(&self.project, pick.owner, &entry.body, &mut symbols);
        if notes::render(&entry.body, &symbols) != pick.text {
            return;
        }
        let next = pick.text[..pick.range.start].chars().count() + symbol.label.chars().count();
        let notes = self.project.notes.get_mut(&pick.owner).unwrap();
        if let Some(label) = pick.pending {
            if !pick.check {
                self.dirty |= notes.resolve_pending(&label, target, &symbol.label);
            }
            return;
        }
        let entries = if pick.check {
            &mut notes.checks
        } else {
            &mut notes.functions
        };
        if let Some(old) = pick.replace {
            for part in &mut entries[pick.index].body {
                if matches!(part,Part::Reference{target,..} if *target==old) {
                    *part = Part::Reference {
                        target,
                        label: symbol.label.clone(),
                    };
                }
            }
            entries[pick.index].prune_followups();
            self.dirty = true;
            return;
        }
        notes::replace(
            &mut entries[pick.index].body,
            &symbols,
            pick.range,
            Part::Reference {
                target,
                label: symbol.label,
            },
        );
        entries[pick.index].prune_followups();
        let mut state = TextEdit::load_state(ctx, pick.field).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::one(
                egui::text::CCursor::new(next),
            )));
        state.store(ctx, pick.field);
        Self::restore_note_focus(ctx, pick.field);
        self.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pick_inside_keeps_verification_note_on_the_parent_instance() {
        let mut p = Project::empty();
        let owner = p.place(Kind::Module, [0., 0.]);
        let child = Project::example();
        let source = child.connections[0].from;
        p.definitions
            .get_mut(&p.instances[&owner].definition)
            .unwrap()
            .rtl_type = Some("child".into());
        p.modules.insert("child".into(), child);
        let entry = NoteEntry::default();
        p.notes.entry(owner).or_default().checks.push(entry.clone());
        let mut editor = Editor::with_project(p);
        editor.properties = true;
        editor.section = inspector::Section::Notes;
        let ctx = Context::default();
        let mut pos = Pos2::ZERO;
        for step in 0..3 {
            let events = if step == 0 {
                vec![]
            } else {
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed: step == 1,
                        modifiers: Modifiers::NONE,
                    },
                ]
            };
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900., 600.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                        if step == 0 {
                            editor.start_pick(
                                ui,
                                ui.id().with("body"),
                                owner,
                                true,
                                0,
                                &entry,
                                &[],
                                true,
                            );
                        }
                        editor.note_pick_canvas(ui);
                        if step == 0 {
                            let preview =
                                editor.note_pick.as_ref().unwrap().inside.as_ref().unwrap();
                            pos = preview.pin(source, Pos2::ZERO + preview.pan);
                        }
                    });
                },
            );
        }
        assert_eq!(
            editor.project.notes[&owner].checks[0].body,
            [Part::Reference {
                target: Target::ChildPin(source),
                label: "outputs.u_arb.grant".into()
            }]
        );
        assert!(editor.parent.is_none());
    }

    #[test]
    fn drawing_click_replaces_selected_note_text_without_selecting_or_wiring() {
        let mut editor = Editor::with_project(Project::example());
        let wire = editor.project.connections[0].clone();
        let owner = wire.to.instance;
        editor.selected = Some(owner);
        editor.properties = true;
        editor.section = inspector::Section::Notes;
        let ctx = Context::default();
        let field = egui::Id::new("note-under-test");
        let text = "앞 자리 뒤";
        let symbols = notes::symbols(&editor.project, owner);
        for (keyword, name) in [
            ("combi.", "combi.u_arb"),
            ("sequential.", "sequential.u_hold"),
        ] {
            assert!(notes::completion(
                keyword,
                keyword.len(),
                &[Part::Text(keyword.into())],
                &symbols,
                false
            )
            .unwrap()
            .1
            .iter()
            .any(|s| s.label == name));
        }
        let _ = ctx.run(Default::default(), |ctx| {
            CentralPanel::default()
                .frame(Frame::NONE)
                .show(ctx, |ui| editor.canvas(ui));
        });
        let a = editor.world_pin(wire.from);
        let b = editor.world_pin(wire.to);
        let path = editor
            .router
            .path((wire.from.instance, wire.to.instance), a, b, None)
            .unwrap();
        let segment = path
            .windows(2)
            .max_by(|a, b| a[0].distance(a[1]).total_cmp(&b[0].distance(b[1])))
            .unwrap();
        let wire_midpoint = segment[0].lerp(segment[1], 0.5);
        for (pos, target) in [
            (
                editor.block_rect(wire.from.instance).center(),
                Target::LocalInstance(wire.from.instance),
            ),
            (
                editor.pin(wire.from, Pos2::ZERO),
                Target::LocalPin(wire.from),
            ),
            (wire_midpoint, Target::LocalPin(wire.from)),
        ] {
            let entry: NoteEntry = vec![Part::Text(text.into())].into();
            editor.project.notes.get_mut(&owner).unwrap().functions[0] = entry.clone();
            let _ = ctx.run(Default::default(), |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    let mut state = egui::text_edit::TextEditState::default();
                    state
                        .cursor
                        .set_char_range(Some(egui::text::CCursorRange::two(
                            egui::text::CCursor::new(2),
                            egui::text::CCursor::new(4),
                        )));
                    state.store(ctx, field);
                    editor.start_pick(ui, field, owner, false, 0, &entry, &symbols, false);
                });
            });
            for events in [
                vec![],
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed: true,
                        modifiers: Modifiers::NONE,
                    },
                ],
                vec![Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                }],
            ] {
                let _ = ctx.run(
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900., 600.))),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        CentralPanel::default()
                            .frame(Frame::NONE)
                            .show(ctx, |ui| editor.note_pick_canvas(ui));
                    },
                );
            }
            let label = notes::resolve(&editor.project, owner, target)
                .unwrap()
                .label;
            assert_eq!(
                editor.project.notes[&owner].functions[0].body,
                [
                    Part::Text("앞 ".into()),
                    Part::Reference { target, label },
                    Part::Text(" 뒤".into())
                ]
            );
            assert!(editor.note_pick.is_none() && editor.first.is_none());
            assert_eq!(editor.selected, Some(owner));
            assert_eq!(editor.project.connections.len(), 1);
        }
    }
}
