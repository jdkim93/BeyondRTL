use super::*;
use crate::{disk::Watch, project_files};
impl Editor {
    fn root_editor_mut(&mut self) -> &mut Self {
        match self.parent {
            Some((ref mut parent, ..)) => parent.root_editor_mut(),
            None => self,
        }
    }
    pub(super) fn poll_external(&mut self, ctx: &Context) {
        let Some(w) = self.root_editor_mut().disk.as_mut() else {
            return;
        };
        w.poll();
        let pending = w.pending.is_some();
        let error = w.error.clone();
        if let Some(e) = &error {
            self.log.error("SAVE", e);
        }
        ctx.request_repaint_after(std::time::Duration::from_secs(1));
        let root = self.root();
        let busy = self.search.open
            || self.has_changes()
            || self.note_pick.is_some()
            || self.logic_dialog.open
            || root.review_source.is_some()
            || root.import_job.is_some()
            || root.rdl_job.is_some()
            || root.rtl.is_some()
            || root.import_review.preview_open()
            || root.compare_open
            || root.inbox_open
            || ctx.input(|i| i.pointer.any_down())
            || super::shortcuts::editing_text(ctx);
        if pending
            && root.disk.as_ref().and_then(|w| w.pending.as_ref()) == Some(&root.history.saved)
        {
            let disk = self.root_editor_mut().disk.as_mut().unwrap();
            *disk = disk.accepted();
            return;
        }
        if pending && !busy {
            self.apply_external();
            return;
        }
        if pending || error.is_some() {
            TopBottomPanel::top("disk_change").show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if let Some(err) = error {
                        ui.label(format!("External project unavailable: {err}"));
                    } else {
                        ui.label("project.json changed on disk.");
                        if ui.button("Reload disk version").clicked() && self.discard_workspace() {
                            self.apply_external();
                        }
                    }
                    if ui.button("Save local copy…").clicked() {
                        self.save_project(true);
                    }
                });
            });
        }
    }
    fn apply_external(&mut self) {
        let dir = self.root().directory.clone();
        let path = self.module_path();
        let (pan, zoom, selected, section) = (self.pan, self.zoom, self.selected, self.section);
        let Some(mut watch) = self.root_editor_mut().disk.take() else {
            return;
        };
        let Some(project) = watch.pending.take() else {
            self.root_editor_mut().disk = Some(watch);
            return;
        };
        let trace = std::mem::take(&mut self.trace_view);
        let show_trace = trace.open;
        let show_registers = self.registers.open;
        let log = self.log.clone();
        self.reset(project, dir);
        self.log = log;
        self.log.info("SAVE", "Reloaded external changes");
        self.disk = Some(watch.accepted());
        for id in &path {
            let Some(inst) = self.project.instances.get(id) else {
                break;
            };
            if !self.project.definitions[&inst.definition]
                .rtl_type
                .as_ref()
                .is_some_and(|k| self.project.modules.contains_key(k))
            {
                break;
            }
            self.enter_module(*id, None);
        }
        if self.module_path() == path {
            self.pan = pan;
            self.zoom = zoom;
            self.navigation = None;
            self.section = section;
            self.selected = selected.filter(|i| self.project.instances.contains_key(i));
        }
        self.registers.open = show_registers;
        self.trace_view = trace;
        self.trace_view.stale = true;
        if show_trace {
            self.begin_trace(None);
        }
        self.message = "Reloaded project.json from disk".into();
    }
    pub(super) fn open_disk(&mut self, dir: PathBuf) -> Result<(), String> {
        let path = project_files::data_dir(&dir).join("project.json");
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let project = Project::decode(&bytes)?;
        if !self.discard_workspace() {
            return Ok(());
        }
        self.reset(project, Some(dir.clone()));
        self.start_log(&dir);
        self.disk = Some(Watch::new(path, bytes.into()));
        if let Err(e) = crate::project_guides::ensure(&dir) {
            self.message = format!("Could not install project instructions: {e}");
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        time::{Duration, Instant},
    };
    fn wait(e: &mut Editor, ctx: &Context, until: impl Fn(&Editor) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(12);
        while !until(e) {
            let _ = ctx.run(Default::default(), |ctx| e.poll_external(ctx));
            assert!(
                Instant::now() < deadline,
                "external update timed out: {}",
                e.message
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    #[test]
    fn live_rewrites_invalid_json_conflict_and_guarded_save() {
        let root = tempfile::tempdir().unwrap();
        let mut base = Project::empty();
        let owner = base.place(Kind::Module, [0., 0.]);
        let def = base.instances[&owner].definition;
        base.definitions.get_mut(&def).unwrap().rtl_type = Some("logic".into());
        base.modules.insert("logic".into(), Project::example());
        project_files::create(root.path(), &base).unwrap();
        let rules = root.path().join(".github/instructions/rtl.instructions.md");
        fs::write(&rules, "old managed rules").unwrap();
        let custom = rules.with_file_name("local.instructions.md");
        fs::write(&custom, "my RTL rules").unwrap();
        let mut editor = Editor::with_project(Project::empty());
        editor.open_disk(root.path().into()).unwrap();
        assert_eq!(
            fs::read_to_string(rules).unwrap(),
            include_str!("../project_guides/rtl.instructions.md")
        );
        assert_eq!(fs::read_to_string(custom).unwrap(), "my RTL rules");
        editor.enter_module(owner, None);
        let path = root.path().join("siliconworks/project.json");
        let ctx = Context::default();
        let reformatted = serde_json::to_vec(&base).unwrap();
        editor.message = "unchanged diagram".into();
        fs::write(&path, &reformatted).unwrap();
        wait(&mut editor, &ctx, |e| {
            &*e.root().disk.as_ref().unwrap().baseline == reformatted.as_slice()
        });
        assert_eq!(editor.message, "unchanged diagram");
        fs::write(&path, "{").unwrap();
        wait(&mut editor, &ctx, |e| {
            e.root().disk.as_ref().unwrap().error.is_some()
        });
        assert_eq!(editor.module_path(), vec![owner]);
        assert!(editor.root().project == base);
        base.name = "external one".into();
        fs::write(&path, serde_json::to_vec(&base).unwrap()).unwrap();
        wait(&mut editor, &ctx, |e| {
            e.root().project.name == "external one"
        });
        assert_eq!(editor.module_path(), vec![owner]);
        editor.project.name = "nested local edit".into();
        editor.dirty = true;
        base.name = "external two".into();
        let external = serde_json::to_vec(&base).unwrap();
        fs::write(&path, &external).unwrap();
        wait(&mut editor, &ctx, |e| {
            e.root().disk.as_ref().unwrap().pending.is_some()
        });
        assert_eq!(editor.project.name, "nested local edit");
        editor.save_project(false);
        assert!(editor.message.contains("changed on disk"));
        assert_eq!(fs::read(&path).unwrap(), external);
        assert_eq!(editor.project.modules["logic"].name, "nested local edit");
        editor.apply_external();
        assert_eq!(editor.project.name, "external two");
        editor.project.name = "GUI change".into();
        editor.dirty = true;
        editor.save_project(false);
        assert_eq!(editor.message, "Project saved");
        assert_eq!(project_files::load(root.path()).unwrap().name, "GUI change");
        base.name = "external three".into();
        fs::write(&path, serde_json::to_vec(&base).unwrap()).unwrap();
        wait(&mut editor, &ctx, |e| e.project.name == "external three");
    }
}
