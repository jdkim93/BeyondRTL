use super::*;
use std::collections::BTreeSet;
#[derive(Default)]
pub(super) struct LogicDialog {
    pub open: bool,
    pub host: Option<Id>,
    name: String,
    members: BTreeSet<Id>,
}
impl Editor {
    pub(super) fn set_group_open(&mut self, id: Id, open: bool) {
        let Some(g) = self.project.logic_blocks.get(&id) else {
            return;
        };
        if g.paths.is_some() || g.expanded == open {
            return;
        }
        if open && !g.members.is_empty() {
            let bounds = g
                .members
                .iter()
                .fold(Rect::NOTHING, |r, m| r.union(self.block_rect(*m)));
            let [x, y] = self.project.layout[&id];
            let offset = pos2(x + 46., y + self.block_rect(id).height() + 18.) - bounds.min;
            self.project
                .logic_blocks
                .get_mut(&id)
                .unwrap()
                .member_offset = [offset.x, offset.y];
        }
        self.project.logic_blocks.get_mut(&id).unwrap().expanded = open;
        self.dirty = true;
    }
    pub(super) fn edit_logic(&mut self, host: Option<Id>) {
        self.logic_dialog = LogicDialog {
            open: true,
            host,
            name: host
                .map(|id| self.project.instances[&id].name.clone())
                .unwrap_or_else(|| "logic_block".into()),
            members: host
                .map(|id| self.project.logic_blocks[&id].members.clone())
                .unwrap_or_default(),
        };
    }
    pub(super) fn logic_window(&mut self, ctx: &Context) {
        if !self.logic_dialog.open {
            return;
        }
        let mut save = false;
        let mut open = true;
        Window::new("Logic block").open(&mut open).show(ctx, |ui| {
            ui.label("Function name");
            ui.add(super::inspector_style::singleline(
                &mut self.logic_dialog.name,
            ));
            ui.label("Member logic");
            ScrollArea::vertical().max_height(260.).show(ui, |ui| {
                for (&id, i) in &self.project.instances {
                    let d = &self.project.definitions[&i.definition];
                    if d.kind == Kind::Module
                        || d.boundary_output.is_some()
                        || self.project.logic_blocks.contains_key(&id)
                        || self
                            .project
                            .logic_owner(id)
                            .is_some_and(|o| Some(o) != self.logic_dialog.host)
                    {
                        continue;
                    }
                    let mut checked = self.logic_dialog.members.contains(&id);
                    if ui.checkbox(&mut checked, &i.name).changed() {
                        if checked {
                            self.logic_dialog.members.insert(id);
                        } else {
                            self.logic_dialog.members.remove(&id);
                        }
                    }
                }
            });
            save = ui
                .add_enabled(
                    !self.logic_dialog.name.trim().is_empty(),
                    Button::new("Apply"),
                )
                .clicked();
        });
        self.logic_dialog.open = open;
        if save {
            let mut draft = std::mem::take(&mut self.logic_dialog);
            let id = draft.host.unwrap_or_else(|| {
                let pos = self
                    .project
                    .layout
                    .values()
                    .map(|p| p[1])
                    .fold(0., f32::max);
                self.project.place_logic_block([80., pos + 180.])
            });
            if let Err(err) = self
                .project
                .configure_logic(id, std::mem::take(&mut draft.members))
            {
                self.message = err;
                return;
            }
            self.project.instances.get_mut(&id).unwrap().name = draft.name;
            self.selected = Some(id);
            self.line = None;
            self.first = None;
            self.properties = true;
            self.navigation = Some(Navigate::Instance(id));
            self.dirty = true;
        }
    }
    pub(super) fn logic_properties(&mut self, ui: &mut Ui, id: Id) {
        if !self.project.logic_blocks.contains_key(&id) {
            return;
        }
        if let Some(paths) = &self.project.logic_blocks[&id].paths {
            let count: usize = paths.iter().map(|p| p.to.len()).sum();
            ui.label(format!("RTL logic · {count} bit-range mappings"))
                .on_hover_text(
                    "Trace uses the saved input and output mappings. Reimport RTL to update them.",
                );
            return;
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("Edit members").clicked() {
                self.edit_logic(Some(id));
            }
            let mut open = self.project.logic_blocks[&id].expanded;
            if ui.checkbox(&mut open, "Show members").changed() {
                self.set_group_open(id, open);
            }
            if ui.button("Ungroup").clicked() {
                match self.project.dissolve_logic(id) {
                    Ok(()) => {
                        self.selected = None;
                        self.dirty = true;
                    }
                    Err(e) => self.message = e,
                }
            }
        });
        let Some(g) = self.project.logic_blocks.get(&id) else {
            return;
        };
        let defs = &self.project.definitions;
        let ports = &defs[&self.project.instances[&id].definition].ports;
        let mut edit = None;
        ui.collapsing("Internal port bindings", |ui| {
            for p in ports {
                ui.menu_button(&p.name, |ui| {
                    for m in &g.members {
                        let inst = &self.project.instances[m];
                        for q in &defs[&inst.definition].ports {
                            if q.output != p.output {
                                continue;
                            }
                            let e = End {
                                instance: *m,
                                port: q.id,
                            };
                            let mut bound = g.bindings.get(&p.id).is_some_and(|v| v.contains(&e));
                            let available = !g
                                .bindings
                                .iter()
                                .any(|(&other, v)| other != p.id && v.contains(&e));
                            if ui
                                .add_enabled(
                                    available,
                                    Checkbox::new(&mut bound, format!("{}.{}", inst.name, q.name)),
                                )
                                .changed()
                            {
                                edit = Some((p.id, e, bound, p.output));
                            }
                        }
                    }
                });
            }
        });
        if let Some((pin, end, add, out)) = edit {
            let v = self
                .project
                .logic_blocks
                .get_mut(&id)
                .unwrap()
                .bindings
                .entry(pin)
                .or_default();
            if add {
                if out {
                    v.clear()
                }
                v.push(end)
            } else {
                v.retain(|e| *e != end)
            }
            self.project.expose_crossings();
            self.dirty = true;
        }
    }
}
