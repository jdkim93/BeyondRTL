//! Instance navigation retains the parent selection, viewport and edit history.
use super::*;
impl Editor {
    pub(super) fn enter_module(&mut self, id: Id, boundary: Option<End>) {
        let inst = &self.project.instances[&id];
        let name = inst.name.clone();
        let Some(key) = self.project.definitions[&inst.definition].rtl_type.clone() else {
            return;
        };
        let Some(project) = self.project.modules.get(&key) else {
            return;
        };
        let mut child = Self::with_project(project.clone());
        child.project.notes = self
            .project
            .notes
            .get(&id)
            .map(|n| n.children.clone())
            .unwrap_or_default();
        child.project.hsr = self
            .project
            .notes
            .get(&id)
            .map(|n| n.hsr.clone())
            .unwrap_or_default();
        child.log = self.log.clone();
        child.section = self.section;
        child.project.rdl = self.project.rdl.clone();
        child.project.modules = self.project.modules.clone();
        child.project.modules.remove(&key);
        child.history = History::new(&child.project);
        child.navigation = Some(Navigate::Fit);
        child.theme = self.theme;
        child.properties = true;
        child.grid = self.grid;
        child.grid_pattern = self.grid_pattern;
        if let Some(pin) = boundary {
            child.index.sync(&child.project.connections);
            let source = if child.project.port(pin).is_some_and(|p| p.output) {
                Some(pin)
            } else {
                child.index.driver(pin)
            };
            child.line = source.map(Line::Signal);
            child.navigation = Some(Navigate::Instance(pin.instance));
        }
        child.registers = std::mem::take(&mut self.registers);
        child.trace_view = std::mem::take(&mut self.trace_view);
        child.search = std::mem::take(&mut self.search);
        child.trail = std::mem::take(&mut self.trail);
        child.tree = std::mem::take(&mut self.tree);
        let mut path = self.module_path();
        path.push(id);
        child.tree.expand_path(&path);
        self.note_pick = None;
        child.problems = std::mem::take(&mut self.problems);
        // Do not retain GPU textures for every ancestor in the navigation stack.
        self.wire_cache = Default::default();
        let parent = std::mem::replace(self, child);
        self.parent = Some((Box::new(parent), key, name, id));
    }
    pub(super) fn leave_module(&mut self) {
        let Some((mut parent, key, _, id)) = self.parent.take() else {
            return;
        };
        self.project.rdl = parent.project.modules[&key].rdl.clone();
        let descendants = std::mem::take(&mut self.project.modules);
        let mut owned = parent.project.notes.remove(&id).unwrap_or_default();
        owned.hsr = std::mem::replace(
            &mut self.project.hsr,
            parent.project.modules[&key].hsr.clone(),
        );
        owned.children = std::mem::replace(
            &mut self.project.notes,
            parent.project.modules[&key].notes.clone(),
        );
        crate::notes::put(&mut parent.project.notes, id, owned);
        let child = std::mem::replace(&mut self.project, Project::empty());
        for (k, v) in descendants {
            parent.project.modules.insert(k, v);
        }
        parent.project.modules.insert(key, child);
        if parent.project != parent.history.current {
            parent.history.record(&parent.project, false);
            parent.dirty = parent.project != parent.history.saved;
        }
        parent.problems = std::mem::take(&mut self.problems);
        parent.theme = self.theme;
        parent.registers = std::mem::take(&mut self.registers);
        parent.trace_view = std::mem::take(&mut self.trace_view);
        parent.search = std::mem::take(&mut self.search);
        parent.trail = std::mem::take(&mut self.trail);
        parent.tree = std::mem::take(&mut self.tree);
        *self = *parent;
    }
    pub(super) fn instance_path(&self) -> String {
        match &self.parent {
            Some((parent, _, name, _)) => format!("{} / {}", parent.instance_path(), name),
            None => self.project.name.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_notes_are_owned_by_each_uart_path_after_reload_and_undo() {
        use crate::notes::Part;
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("examples/uart16550/siliconworks");
        let mut e = Editor::with_project(Project::load(&dir).unwrap());
        fn descend(e: &mut Editor, path: &[&str]) {
            for name in path {
                let id = *e
                    .project
                    .instances
                    .iter()
                    .find(|(_, i)| i.name == *name)
                    .unwrap()
                    .0;
                e.enter_module(id, None);
            }
        }
        let rx = ["regs", "receiver", "fifo_rx", "rfifo"];
        let tx = ["regs", "transmitter", "fifo_tx", "tfifo"];
        descend(&mut e, &rx);
        let block = *e.project.instances.keys().next().unwrap();
        e.project
            .notes
            .entry(block)
            .or_default()
            .checks
            .push(vec![Part::Text("RX only".into())].into());
        for _ in rx {
            e.leave_module();
        }
        descend(&mut e, &tx);
        assert!(!e.project.notes.contains_key(&block));
        for _ in tx {
            e.leave_module();
        }
        e.history_step(false);
        descend(&mut e, &rx);
        assert!(!e.project.notes.contains_key(&block));
        for _ in rx {
            e.leave_module();
        }
        e.history_step(true);
        let temp = tempfile::tempdir().unwrap();
        e.project.save(temp.path()).unwrap();
        let mut e = Editor::with_project(Project::load(temp.path()).unwrap());
        descend(&mut e, &rx);
        assert_eq!(
            e.project.notes[&block].checks[0].body,
            vec![Part::Text("RX only".into())]
        );
    }
    #[test]
    fn full_uart_both_instance_paths_render_down_to_shared_ram() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("examples/uart16550/siliconworks");
        let root = Project::load(&dir).unwrap();
        let mut editor = Editor::with_project(root.clone());
        let ctx = Context::default();
        for path in [
            ["regs", "receiver", "fifo_rx", "rfifo"],
            ["regs", "transmitter", "fifo_tx", "tfifo"],
        ] {
            for name in path {
                let (&id, _) = editor
                    .project
                    .instances
                    .iter()
                    .find(|(_, i)| i.name == name)
                    .unwrap();
                editor.enter_module(id, None);
                assert!(editor.instance_path().ends_with(name));
                assert!(editor.project.connections.len() > 0);
                assert!(editor
                    .project
                    .definitions
                    .values()
                    .any(|d| d.kind == Kind::Sequential));
                let output = ctx.run(
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280., 800.))),
                        ..Default::default()
                    },
                    |ctx| {
                        CentralPanel::default().show(ctx, |ui| editor.canvas(ui));
                    },
                );
                assert!(output.shapes.len() > editor.project.instances.len());
                for w in &editor.project.connections {
                    let a = editor.world_pin(w.from);
                    let b = editor.world_pin(w.to);
                    assert!(
                        editor
                            .router
                            .path((w.from.instance, w.to.instance), a, b, None)
                            .is_some(),
                        "unrouted wire in {}",
                        editor.instance_path()
                    );
                }
            }
            assert_eq!(editor.project.name, "raminfr");
            for _ in path {
                editor.leave_module();
            }
            assert!(editor.project == root);
        }
    }
}
