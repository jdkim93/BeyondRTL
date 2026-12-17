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
                    .fill(ctx.style().visuals.window_fill)
                    .inner_margin(Margin::symmetric(12, 8)),
            )
            .resizable(true)
            .default_width(320.)
            .width_range(210.0..=ctx.screen_rect().width().max(420.) * 0.65)
            .show(ctx, |ui| {
                design::apply(ui);
                ui.heading("Properties");
                if !self.hsr_active()
                    && self.section == Section::Notes
                    && self.selected.is_some()
                    && self.line.is_none()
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
                        self.problem_details(ui);
                        if self.hsr_active() {
                            self.hsr_properties(ui);
                            return;
                        }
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
                        ui.horizontal(|ui| {
                            ui.label("Border");
                            let target = shortcuts::ColorTarget::Border(id);
                            let mut color = target.rgb(&self.project, self.theme.palette().wire);
                            let picker = ui.make_persistent_id(("border", self.module_path(), id));
                            if wire_palette::picker(ui, picker, &mut color) {
                                target.set(&mut self.project, color);
                                self.dirty = true;
                            }
                            if ui
                                .add_enabled(
                                    self.project.review.borders.contains_key(&id),
                                    Button::new("Reset"),
                                )
                                .clicked()
                            {
                                self.project.review.borders.remove(&id);
                                self.dirty = true;
                            }
                        });
                        if let Some(source) = &self.project.instances[&id].rtl_source {
                            ui.label(format!("RTL · {source}"));
                        }
                        if self.project.definitions[&def].removed(){
                            ui.strong(&self.project.instances[&id].name);
                            ui.label(&self.project.definitions[&def].name);
                            ui.label("Absent from optimized RTL. Shown for review only, excluded from Trace.");
                            return;
                        }
                        let boundary = self.project.definitions[&def].boundary_label();
                        if let Some(label) = boundary {
                            ui.label(self.instance_path());
                            ui.strong(label);
                        } else {
                            ui.label(format!(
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
                                if !self.project.logic_blocks.contains_key(&id)
                                    && ui.button("Reuse definition").clicked()
                                {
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
                        self.logic_properties(ui, id);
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
                                        ui.visuals().hyperlink_color
                                    } else {
                                        ui.visuals().text_color()
                                    }),
                                );
                                if active {
                                    let r = tab.rect.shrink2(vec2(4., 1.));
                                    ui.painter().line_segment(
                                        [r.left_bottom(), r.right_bottom()],
                                        Stroke::new(2., ui.visuals().hyperlink_color),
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
                            .size(design::DATA_TEXT_SIZE)
                            .color(ui.visuals().text_color()),
                        ),
                    );
                    self.dirty |= design::name_field(ui, &mut p.name, name_width)
                        .on_hover_text("Edit port name")
                        .changed();
                    if let Some(t) = p.real_type {
                        ui.monospace(t.label());
                        return;
                    }
                    if design::bit_width(ui, &mut p.width).changed() {
                        p.rtl_range = None;
                        trim = true;
                    }
                    ui.label(
                        RichText::new(p.slice(0,p.width))
                            .monospace()
                            .size(design::DATA_TEXT_SIZE)
                            .color(ui.visuals().text_color()),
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
                    if let Some(t) = self.project.port(w.from).and_then(|p| p.real_type) {
                        ui.label(t.label());
                    } else {
                        ui.label(format!("{} → {}", self.project.port(w.from).unwrap().slice(w.source_lsb,w.width), self.project.port(w.to).unwrap().slice(0,w.width)));
                    }
                    if ui.button("Disconnect").clicked() {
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
                self.cancel_note_pick(ui.ctx());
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
        if filter.is_some() && ui.button("All notes").clicked() {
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
                        let caption_response = ui.selectable_label(selected, caption);
                        if selected && self.scroll_note {
                            caption_response.scroll_to_me(Some(Align::Min));
                            self.scroll_note = false;
                        }
                        if caption_response
                            .on_hover_text("Show or hide references in this drawing")
                            .clicked()
                        {
                            self.note_view = Some(NoteView {
                                owner: id,
                                kind,
                                entry: (!selected).then_some(i),
                            });
                        }
                        let mut title_focused = false;
                        ui.horizontal(|ui| {
                            ui.label("Title");
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.button("Remove").clicked() {
                                    remove = Some(i);
                                }
                                let title = design::name_field(ui, &mut entry.title, ui.available_width());
                                title_focused = title.has_focus();
                                self.dirty |= title.changed();
                            });
                        });
                        let field = ui.make_persistent_id("note_text");
                        if selected {
                            if let Some(query)=self.search.highlight.take() {
                                let text=notes::render(&entry.body,&symbols);
                                if let Some((a,b))=super::search::match_range(&text,&query) {
                                    let mut state=TextEdit::load_state(ui.ctx(),field).unwrap_or_default();
                                    use eframe::egui::text::{CCursor,CCursorRange};
                                    state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(a),CCursor::new(b))));
                                    state.store(ui.ctx(),field);
                                    ui.memory_mut(|m|m.request_focus(field));
                                }
                            }
                        }
                        note_field(
                            ui,
                            &mut entry.body,
                            &symbols,
                            &mut self.dirty,
                            &mut jump,
                            kind == NoteKind::Function,
                        );
                        for issue in entry.followups.clone(){
                            if issue.current.is_some(){continue}
                            ui.label(format!("Missing reference · {}",issue.label));
                            ui.horizontal_wrapped(|ui|{
                                if ui.button("Replace reference").clicked(){
                                    let inside=matches!(issue.target,Target::Child(_)|Target::ChildPin(_)) && inside;
                                    self.start_pick(ui,field,id,kind==NoteKind::Verification,i,entry,&symbols,inside);
                                    if let Some(p)=&mut self.note_pick{p.replace=Some(issue.target);}
                                    self.registers.open=matches!(issue.target,Target::Rdl(_));
                                }
                                if ui.button("Unlink").clicked(){
                                    for part in &mut entry.body{if matches!(part,Part::Reference{target,..} if *target==issue.target){*part=Part::Text(issue.label.clone());}}
                                    entry.prune_followups();self.dirty=true;
                                }
                            });
                        }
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
                                        ui.visuals().warn_fg_color,
                                        format!("Unimplemented · {label}"),
                                    );
                                    let here = ui.button("Link in drawing").clicked();
                                    let within =
                                        inside && ui.button("Link inside module").clicked();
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
                            let active = title_focused || ui.memory(|m| m.has_focus(field))
                                || (selected && !super::shortcuts::editing_text(ui.ctx()));
                            let keys = active && self.shortcuts_available(ui.ctx()) && self.note_pick.is_none();
                            let mut action = None;
                            for (key, label, enabled) in [
                                (Key::F1, "F1  Drawing", true),
                                (Key::F2, "F2  Inside module", inside),
                                (Key::F3, "F3  Registers", true),
                            ] {
                                let clicked = ui.add_enabled(enabled, Button::new(label)).clicked();
                                if clicked || (keys && super::shortcuts::function_pressed(ui.ctx(), key) && enabled) {
                                    action = Some(key);
                                }
                            }
                            if let Some(key) = action {
                                self.start_pick(ui, field, id, kind == NoteKind::Verification, i, entry, &symbols, key == Key::F2);
                                self.registers.open = key == Key::F3;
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
                    let mut entry=notes::NoteEntry::default();
                    if kind==NoteKind::Verification {
                        if let Err(e)=entry.verification_id(){self.message=e;return}
                    }
                    entries.push(entry);
                    self.dirty = true;
                }
            });
            ui.separator();
        }
        notes::put(&mut self.project.notes, id, note);
        match jump {
            Some(Target::Rdl(key)) => self.show_register(key),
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
    if ui
        .data_mut(|d| d.remove_temp::<bool>(id.with("restore_focus")))
        .unwrap_or(false)
    {
        ui.memory_mut(|m| m.request_focus(id));
    }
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
    let mut layout = |ui: &Ui, current: &str, wrap_width: f32| {
        // TextEdit can request a layout after a keystroke, before show() returns.
        let mut updated;
        let visible = if current == old {
            parts.as_slice()
        } else {
            updated = parts.clone();
            notes::edit(&mut updated, symbols, &old, current);
            &updated
        };
        let mut job = eframe::egui::text::LayoutJob::default();
        job.wrap.max_width = wrap_width;
        let base = TextFormat {
            font_id: TextStyle::Body.resolve(ui.style()),
            color: ui.visuals().text_color(),
            ..Default::default()
        };
        job.append("", 0., base.clone());
        for part in visible {
            let (label, linked) = notes::display_part(part, symbols);
            let mut format = base.clone();
            if linked {
                format.color = ui.visuals().hyperlink_color;
            }
            job.append(label, 0., format);
        }
        ui.fonts(|fonts| fonts.layout_job(job))
    };
    let output = TextEdit::multiline(&mut text)
        .layouter(&mut layout)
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
    fn repeated_note_shortcuts_arm_once_per_click_and_return_to_the_same_note() {
        for key in [Key::F1, Key::F3] {
            let mut project = Project::example();
            let example =
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/uart16550");
            project.rdl = crate::project_files::load(&example).unwrap().rdl;
            let wire = project.connections[0].clone();
            let owner = wire.to.instance;
            project.notes.get_mut(&owner).unwrap().functions[0] = Default::default();
            let mut editor = Editor::with_project(project);
            editor.selected = Some(owner);
            editor.properties = true;
            editor.section = Section::Notes;
            editor.note_view = Some(NoteView {
                owner,
                kind: NoteKind::Function,
                entry: Some(0),
            });
            let ctx = Context::default();
            let frame = |editor: &mut Editor, events| {
                ctx.run(
                    RawInput {
                        events,
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1500., 900.))),
                        ..Default::default()
                    },
                    |ctx| {
                        if editor.registers.open {
                            editor.navigation_shortcuts(ctx);
                            editor.register_workspace(ctx);
                        } else {
                            editor.inspector(ctx);
                            editor.navigation_shortcuts(ctx);
                            CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                                if editor.note_pick.is_some() && !editor.registers.open {
                                    editor.note_pick_canvas(ui);
                                }
                            });
                        }
                    },
                )
            };
            let press = |down| Event::Key {
                key,
                physical_key: None,
                pressed: down,
                repeat: false,
                modifiers: Modifiers::NONE,
            };
            frame(&mut editor, vec![]);
            for count in 1..=2 {
                frame(&mut editor, vec![press(true)]);
                assert!(editor.note_pick.is_some());
                frame(&mut editor, vec![press(false)]);
                frame(&mut editor, vec![press(true)]);
                let output = frame(&mut editor, vec![press(false)]);
                assert!(editor.note_pick.is_some());
                assert_eq!(
                    editor.project.notes[&owner].functions[0].body.len(),
                    count - 1
                );
                let pos = if key == Key::F3 {
                    output
                        .shapes
                        .iter()
                        .find_map(|s| match &s.shape {
                            Shape::Text(t)
                                if t.pos.x < 100. && t.galley.text().starts_with("0x") =>
                            {
                                Some(t.pos + vec2(4., 4.))
                            }
                            _ => None,
                        })
                        .expect("register address cell")
                } else {
                    editor.block_rect(wire.from.instance).center() + editor.pan
                };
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
                assert!(
                    editor.note_pick.is_none(),
                    "{key:?} insertion {count} click {pos:?}"
                );
                assert!(!editor.registers.open);
                assert_eq!(editor.project.notes[&owner].functions[0].body.len(), count);
            }
        }
    }

    #[test]
    fn selected_note_function_keys_use_the_requested_reference_scope() {
        for (key, has_child, should_pick) in [
            (Key::F1, false, true),
            (Key::F2, false, false),
            (Key::F2, true, true),
            (Key::F3, false, true),
        ] {
            let mut project = Project::empty();
            let owner = project.place(Kind::Module, [0., 0.]);
            if has_child {
                let def = project.instances[&owner].definition;
                project.definitions.get_mut(&def).unwrap().rtl_type = Some("child".into());
                project.modules.insert("child".into(), Project::example());
            }
            project
                .notes
                .entry(owner)
                .or_default()
                .functions
                .push(Default::default());
            let mut editor = Editor::with_project(project);
            editor.note_view = Some(NoteView {
                owner,
                kind: NoteKind::Function,
                entry: Some(0),
            });
            let ctx = Context::default();
            let input = RawInput {
                events: vec![Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }],
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                CentralPanel::default().show(ctx, |ui| editor.notes_panel(ui, owner));
            });
            assert_eq!(editor.note_pick.is_some(), should_pick);
            assert_eq!(editor.registers.open, key == Key::F3);
        }
    }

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
                note_id: None,
                followups: vec![],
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
