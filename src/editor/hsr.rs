use super::registers::{NoteLink, NoteQuery};
use super::*;
use crate::hsr::{Attachment, Block, Criterion, Related};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::{NoteEntry, Part};

    #[test]
    fn verification_links_survive_edits_and_remain_occurrence_specific() {
        let mut p = Project::empty();
        let rx = p.place(Kind::Module, [0., 0.]);
        let def = p.instances[&rx].definition;
        let tx = p.instantiate(def, [300., 0.]);
        let mut module = Project::empty();
        let owner = module.place(Kind::Sequential, [0., 0.]);
        p.definitions.get_mut(&def).unwrap().rtl_type = Some("shared".into());
        p.modules.insert("shared".into(), module);
        for host in [rx, tx] {
            let n = p
                .notes
                .entry(host)
                .or_default()
                .children
                .entry(owner)
                .or_default();
            n.functions.push(NoteEntry::default());
            n.checks.push(vec![Part::Text("FIFO status".into())].into());
        }
        let mut e = Editor::with_project(p);
        e.place_hsr([20., 40.]);
        let id = e.hsr_selection.unwrap();
        let all = e.collect_note_links(NoteQuery::Verification);
        assert_eq!(all.len(), 2);
        let n = all.iter().find(|n| n.module == [rx]).unwrap();
        e.attach_verification(id, 0, n).unwrap();
        e.attach_verification(id, 0, n).unwrap();
        let c = &e.project.hsr[&id].criteria[0];
        assert_eq!(c.notes.len(), 1);
        assert!(!c.satisfied);
        let a = c.notes[0].clone();
        e.enter_module(rx, None);
        let checks = &mut e.project.notes.get_mut(&owner).unwrap().checks;
        checks[0].title = "Renamed".into();
        checks.insert(0, NoteEntry::default());
        e.place_hsr([10., 10.]);
        let child_id = e.hsr_selection.unwrap();
        e.leave_module();
        let bytes = serde_json::to_vec(&e.project).unwrap();
        let loaded = Project::decode(&bytes).unwrap();
        assert_eq!(loaded.hsr[&id].criteria[0].notes[0], a);
        let mut e = Editor::with_project(loaded);
        let found = e
            .collect_note_links(NoteQuery::Verification)
            .into_iter()
            .filter(|n| matches(&a, n))
            .collect::<Vec<_>>();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].index, 1);
        assert_eq!(found[0].title, "Renamed");
        e.enter_module(tx, None);
        assert!(e.project.hsr.is_empty());
        e.leave_module();
        e.enter_module(rx, None);
        assert!(e.project.hsr.contains_key(&child_id));
        e.project.notes.get_mut(&owner).unwrap().checks.remove(1);
        assert!(!e
            .collect_note_links(NoteQuery::Verification)
            .iter()
            .any(|n| matches(&a, n)));
    }
}

pub(super) fn bounds(block: &Block) -> Rect {
    Rect::from_min_size(pos2(block.position[0], block.position[1]), vec2(234., 64.))
}
fn note_label(link: &NoteLink) -> String {
    let title = if link.title.is_empty() {
        format!("Verification {}", link.index + 1)
    } else {
        link.title.clone()
    };
    format!("{} / {title}", link.path)
}
fn matches(a: &Attachment, n: &NoteLink) -> bool {
    a.module == n.module && a.owner == n.owner && n.note_id.as_ref() == Some(&a.note_id)
}
impl Editor {
    pub(super) fn hsr_bounds(&self) -> Rect {
        self.project
            .hsr
            .values()
            .fold(Rect::NOTHING, |r, b| r.union(bounds(b)))
    }
    pub(super) fn hsr_active(&self) -> bool {
        self.selected.is_none()
            && self.line.is_none()
            && self
                .hsr_selection
                .is_some_and(|id| self.project.hsr.contains_key(&id))
    }
    pub(super) fn place_hsr(&mut self, position: [f32; 2]) {
        let id = self.project.id();
        self.project.hsr.insert(
            id,
            Block {
                position,
                title: format!("HSR {id}"),
                requirements: String::new(),
                criteria: vec![Criterion::default()],
                related: vec![],
            },
        );
        self.choose(Tool::Select);
        self.select_hsr(id);
        self.dirty = true;
    }
    pub(super) fn select_hsr(&mut self, id: Id) {
        self.selected = None;
        self.line = None;
        self.hsr_selection = Some(id);
        self.properties = true;
        self.hsr_filter.clear();
    }
    pub(super) fn draw_hsrs(&mut self, ui: &mut Ui, p: &Painter, origin: Pos2, picking: bool) {
        let mut selected = None;
        let mut movement = None;
        let colors = self.theme.palette();
        for (&id, b) in &self.project.hsr {
            let r = bounds(b);
            let rect =
                Rect::from_min_size(origin + r.min.to_vec2() * self.zoom, r.size() * self.zoom);
            let active = self.hsr_active() && self.hsr_selection == Some(id);
            for target in &b.related {
                let owner = target.owner();
                if !self.project.instances.contains_key(&owner)
                    || self.project.review.hidden_blocks.contains(&owner)
                    || self.project.folded_member(owner)
                {
                    continue;
                }
                let at = match target {
                    Related::Instance(_) => self.screen_block(owner, origin).center(),
                    Related::Port(e) if self.project.port(*e).is_some() => {
                        origin + self.world_pin(*e).to_vec2() * self.zoom
                    }
                    _ => continue,
                };
                let end = if matches!(target, Related::Instance(_)) {
                    self.screen_block(owner, origin).clamp(rect.center())
                } else {
                    at
                };
                p.extend(Shape::dashed_line(
                    &[rect.clamp(at), end],
                    Stroke::new(
                        if active { 1.6 } else { 1. },
                        colors
                            .hsr
                            .0
                            .gamma_multiply(if active { 0.95 } else { 0.55 }),
                    ),
                    5.,
                    5.,
                ));
            }
            let clipped = p.with_clip_rect(rect.intersect(p.clip_rect()));
            clipped.rect(
                rect,
                4.,
                colors.hsr.1,
                Stroke::new(if active { 2.5 } else { 1. }, colors.hsr.0),
                StrokeKind::Inside,
            );
            clipped.text(
                rect.min + vec2(12., 8.) * self.zoom,
                Align2::LEFT_TOP,
                "$HSR",
                FontId::monospace(12. * self.zoom),
                colors.hsr.0,
            );
            clipped.text(
                rect.min + vec2(12., 30.) * self.zoom,
                Align2::LEFT_TOP,
                &b.title,
                FontId::proportional(16. * self.zoom),
                colors.text,
            );
            if picking || self.tool != Tool::Select {
                continue;
            }
            let resp = ui.interact(rect, ui.id().with(("hsr", id)), Sense::click_and_drag());
            if resp.clicked() || resp.drag_started() {
                selected = Some(id);
            }
            if resp.dragged_by(PointerButton::Primary) {
                movement = Some((id, resp.drag_delta() / self.zoom));
            }
            resp.on_hover_cursor(CursorIcon::Grab);
        }
        if let Some(id) = selected {
            self.select_hsr(id);
        }
        if let Some((id, d)) = movement {
            let at = &mut self.project.hsr.get_mut(&id).unwrap().position;
            at[0] += d.x;
            at[1] += d.y;
            self.dirty = true;
        }
    }
    // Find the deepest open sheet which owns the current occurrence's note tree.
    fn attach_verification(&mut self, id: Id, index: usize, link: &NoteLink) -> Result<(), String> {
        if !self
            .project
            .hsr
            .get(&id)
            .is_some_and(|b| index < b.criteria.len())
        {
            return Err("Criterion no longer exists".into());
        }
        let mut active = &mut *self;
        let mut prefix = active.module_path();
        while !link.module.starts_with(&prefix) {
            active = active
                .parent
                .as_mut()
                .ok_or("Occurrence no longer exists")?
                .0
                .as_mut();
            prefix.pop();
        }
        let mut tree = &mut active.project.notes;
        for segment in &link.module[prefix.len()..] {
            tree = &mut tree
                .get_mut(segment)
                .ok_or("Occurrence no longer exists")?
                .children;
        }
        let entry = tree
            .get_mut(&link.owner)
            .and_then(|n| n.checks.get_mut(link.index))
            .ok_or("Verification note no longer exists")?;
        let assigned = entry.note_id.is_none();
        let note_id = entry.verification_id()?.to_owned();
        active.dirty |= assigned;
        let attachment = Attachment {
            module: link.module.clone(),
            owner: link.owner,
            note_id,
            label: note_label(link),
        };
        let notes = &mut self.project.hsr.get_mut(&id).unwrap().criteria[index].notes;
        if !notes.iter().any(|a| {
            a.module == attachment.module
                && a.owner == attachment.owner
                && a.note_id == attachment.note_id
        }) {
            notes.push(attachment);
            self.dirty = true;
        }
        Ok(())
    }
    pub(super) fn hsr_properties(&mut self, ui: &mut Ui) {
        let Some(id) = self.hsr_selection else { return };
        let links = self.collect_note_links(NoteQuery::Verification);
        let mut attach = None;
        let mut jump = None;
        let mut trace = None;
        let b = self.project.hsr.get_mut(&id).unwrap();
        ui.small("$HSR");
        ui.label("Title");
        self.dirty |= ui.add(super::inspector_style::singleline(&mut b.title)).changed();
        ui.label("Requirements");
        self.dirty |= ui
            .add(TextEdit::multiline(&mut b.requirements).desired_width(f32::INFINITY))
            .changed();
        ui.separator();
        ui.strong("Criteria");
        let mut remove = None;
        for (i, c) in b.criteria.iter_mut().enumerate() {
            ui.push_id(("criterion", id, i), |ui| {
                ui.horizontal(|ui| {
                    ui.label(format!("Criterion {}", i + 1));
                    self.dirty |= ui.checkbox(&mut c.satisfied, "Satisfied").changed();
                    if ui.button("Remove").clicked() {
                        remove = Some(i);
                    }
                });
                self.dirty |= ui
                    .add(
                        TextEdit::multiline(&mut c.criterion)
                            .desired_rows(2)
                            .desired_width(f32::INFINITY)
                            .hint_text("Acceptance criterion"),
                    )
                    .changed();
                ui.label("Verification evidence");
                self.dirty |= ui
                    .add(
                        TextEdit::multiline(&mut c.evidence)
                            .desired_rows(2)
                            .desired_width(f32::INFINITY)
                            .hint_text("How was this checked?"),
                    )
                    .changed();
                c.notes.retain(|a| {
                    let found = links.iter().find(|n| matches(a, n));
                    let mut keep = true;
                    ui.horizontal_wrapped(|ui| {
                        if let Some(n) = found {
                            if ui.link(note_label(n)).clicked() {
                                jump = Some(n.clone());
                            }
                        } else {
                            ui.weak(format!("Missing verification note · {}", a.label));
                        }
                        if ui.button("Unlink").clicked() {
                            keep = false;
                            self.dirty = true;
                        }
                    });
                    keep
                });
                ui.menu_button("Attach verification note…", |ui| {
                    ui.add(
                        super::inspector_style::singleline(&mut self.hsr_filter)
                            .hint_text("Filter by path or title"),
                    );
                    let query = self.hsr_filter.to_lowercase();
                    ScrollArea::vertical().max_height(220.).show(ui, |ui| {
                        let mut any = false;
                        for n in &links {
                            let label = note_label(n);
                            if !label.to_lowercase().contains(&query)
                                || c.notes.iter().any(|a| matches(a, n))
                            {
                                continue;
                            }
                            any = true;
                            if ui.button(label).clicked() {
                                attach = Some((i, n.clone()));
                                self.hsr_filter.clear();
                                ui.close_menu();
                            }
                        }
                        if !any {
                            ui.weak("No matching verification notes");
                        }
                    });
                });
                ui.separator();
            });
        }
        if let Some(i) = remove {
            b.criteria.remove(i);
            self.dirty = true;
        }
        if ui.button("+ Criterion").clicked() {
            b.criteria.push(Criterion::default());
            self.dirty = true;
        }
        ui.separator();
        ui.strong("Related design items");
        let instances = &self.project.instances;
        let defs = &self.project.definitions;
        b.related.retain(|target| {
            let mut keep = true;
            ui.horizontal_wrapped(|ui| {
                let item = instances.get(&target.owner());
                let pin = match target {
                    Related::Port(e) => {
                        item.and_then(|i| defs[&i.definition].ports.iter().find(|p| p.id == e.port))
                    }
                    _ => None,
                };
                match (target, item, pin) {
                    (Related::Instance(_), Some(i), _) => {
                        ui.label(&i.name);
                    }
                    (Related::Port(e), Some(i), Some(pin)) => {
                        ui.label(format!("{}.{}", i.name, pin.name));
                        for (label, start) in [("From", true), ("To", false)] {
                            if ui.button(label).clicked() {
                                trace = Some((*e, start));
                            }
                        }
                    }
                    _ => {
                        ui.weak("Missing design item");
                    }
                }
                if ui.button("Unlink").clicked() {
                    keep = false;
                    self.dirty = true;
                }
            });
            keep
        });
        ui.menu_button("Link module or port…", |ui| {
            ScrollArea::vertical().max_height(240.).show(ui, |ui| {
                for (&owner, i) in instances {
                    let d = &defs[&i.definition];
                    ui.menu_button(&i.name, |ui| {
                        let mut add = |ui: &mut Ui, t, name: &str| {
                            if ui
                                .add_enabled(!b.related.contains(&t), Button::new(name))
                                .clicked()
                            {
                                b.related.push(t);
                                self.dirty = true;
                                ui.close_menu();
                            }
                        };
                        if d.kind == Kind::Module && d.boundary_output.is_none() {
                            add(ui, Related::Instance(owner), "Whole module");
                        }
                        for p in &d.ports {
                            add(
                                ui,
                                Related::Port(End {
                                    instance: owner,
                                    port: p.id,
                                }),
                                &p.name,
                            );
                        }
                    });
                }
            });
        });
        ui.separator();
        if ui.button("Remove HSR block").clicked() {
            self.project.hsr.remove(&id);
            self.hsr_selection = None;
            self.dirty = true;
            return;
        }
        if let Some((i, n)) = attach {
            if let Err(e) = self.attach_verification(id, i, &n) {
                self.message = e;
            }
        }
        if let Some(n) = jump {
            self.hsr_selection = None;
            self.registers.jump = Some(n);
        }
        if let Some(pin) = trace {
            self.begin_trace(Some(pin));
        }
    }
}
