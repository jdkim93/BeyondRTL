use super::*;
use crate::{project_files, rdl};

pub(super) type RdlJob = std::thread::JoinHandle<Result<(PathBuf, Vec<rdl::Item>), String>>;

impl Editor {
    pub(super) fn start_log(&mut self, dir: &std::path::Path) {
        match crate::session_log::Log::open(dir) {
            Ok(log) => self.log = log,
            Err(e) => {
                self.log = Default::default();
                self.message = format!("Session log unavailable: {e}");
            }
        }
    }
    fn validate_logged(&mut self) {
        let r = crate::diagnostics::design(&self.design_snapshot());
        self.log.info(
            "VALIDATION",
            format!(
                "{} errors · {} incomplete",
                r.errors.len(),
                r.incomplete.len()
            ),
        );
        for (level, items) in [("ERROR", &r.errors), ("WARN", &r.incomplete)] {
            for i in items {
                self.log.write(
                    level,
                    "VALIDATION",
                    format!("{} {} {}", i.code, i.instance_path, i.field),
                );
            }
        }
        self.diagnostics = Some(r);
    }
    pub(super) fn root(&self) -> &Self {
        match &self.parent {
            Some((parent, ..)) => parent.root(),
            None => self,
        }
    }
    pub(super) fn return_to_root(&mut self) {
        while self.parent.is_some() {
            self.leave_module();
        }
    }
    pub(super) fn discard_workspace(&self) -> bool {
        self.discard()
            && self
                .root()
                .review_source
                .as_ref()
                .is_none_or(|original| original.discard())
    }
    fn browse(&self, sub: &str) -> rfd::FileDialog {
        let root = self.root();
        let folder = root
            .directory
            .as_ref()
            .or_else(|| root.review_source.as_ref()?.directory.as_ref());
        let dialog = rfd::FileDialog::new();
        if let Some(root) = folder {
            let path = root.join(sub);
            dialog.set_directory(if path.is_dir() { path } else { root.clone() })
        } else {
            dialog
        }
    }
    pub(super) fn begin_review(&mut self, project: Project) -> bool {
        self.rtl = None;
        self.return_to_root();
        if self.review_source.is_some() && !self.discard() {
            return false;
        }
        let mut review = Self::with_project(project.clone());
        review.import_review.imported = Some(Box::new(project));
        let mut previous = std::mem::replace(self, review);
        self.log = previous.log.clone();
        self.theme = previous.theme;
        self.grid = previous.grid;
        self.grid_pattern = previous.grid_pattern;
        self.launch_defines = previous.launch_defines.clone();
        self.review_source = Some(
            previous
                .review_source
                .take()
                .unwrap_or_else(|| Box::new(previous)),
        );
        self.navigation = Some(Navigate::Fit);
        self.message = "RTL review · Save As Project to keep a separate copy".into();
        true
    }
    pub(super) fn save_project(&mut self, as_new: bool) {
        self.return_to_root();
        let new = as_new || self.directory.is_none();
        let folder = if new {
            self.browse("")
                .set_title("Save as a new project")
                .pick_folder()
        } else {
            self.directory.clone()
        };
        let Some(dir) = folder else { return };
        let mut saved = self.project.clone();
        for source in &mut saved.rdl.sources {
            if source.file.is_absolute() {
                source.file = rdl::source_path(&dir, &source.file);
            }
        }
        for (key, records) in std::mem::take(&mut saved.rtl_review) {
            let normalized = serde_json::from_str::<(PathBuf, String)>(&key)
                .ok()
                .filter(|(path, _)| path.is_absolute())
                .map(|(path, module)| {
                    serde_json::to_string(&(rdl::source_path(&dir, &path), module)).unwrap()
                })
                .unwrap_or(key);
            if saved.rtl_review.insert(normalized, records).is_some() {
                self.message = "Two review sources resolve to the same location".into();
                return;
            }
        }
        let result = if new {
            project_files::create(&dir, &saved).map(|bytes| {
                let path = project_files::data_dir(&dir).join("project.json");
                (crate::disk::Watch::new(path, bytes), None)
            })
        } else if let Some(d) = self.disk.as_ref() {
            crate::disk::save(&d.path, &d.baseline, &saved)
                .map(|(bytes, backup)| (crate::disk::Watch::new(d.path.clone(), bytes), backup))
        } else {
            Err("No disk baseline. Use Save As Project.".into())
        };
        match result {
            Ok((watch, backup)) => {
                self.disk = Some(watch);
                if new {
                    self.start_log(&dir);
                }
                self.log.info("SAVE", format!("Saved {}", dir.display()));
                self.directory = Some(dir);
                self.project = saved;
                self.history.current = self.project.clone();
                self.history.saved = self.project.clone();
                self.dirty = false;
                self.message = backup.map_or_else(
                    || "Project saved".into(),
                    |p| format!("Concurrent external version preserved at {}", p.display()),
                );
            }
            Err(e) => {
                self.log.error("SAVE", &e);
                self.message = e
            }
        }
    }
    fn new_project(&mut self) {
        let Some(dir) = self
            .browse("")
            .set_title("Choose or create a project folder")
            .pick_folder()
        else {
            return;
        };
        if !self.discard_workspace() {
            return;
        }
        let mut project = Project::empty();
        if let Some(name) = dir.file_name() {
            project.name = name.to_string_lossy().into_owned();
        }
        match project_files::create(&dir, &project) {
            Ok(bytes) => {
                let watch = crate::disk::Watch::new(
                    project_files::data_dir(&dir).join("project.json"),
                    bytes,
                );
                self.reset(project, Some(dir.clone()));
                self.start_log(&dir);
                self.disk = Some(watch);
            }
            Err(e) => self.message = e,
        }
    }
    fn audit_snapshot(&self) -> Project {
        let mut snapshot = self.design_snapshot();
        // The open child owns the latest occurrence notes until navigation
        // returns to its parent. Overlay them without moving the user's view.
        let mut open = Vec::new();
        let mut current = self;
        while let Some((parent, _, _, id)) = &current.parent {
            open.push((*id, &current.project));
            current = parent;
        }
        let mut tree = &mut snapshot.notes;
        for (id, sheet) in open.into_iter().rev() {
            let owner = tree.entry(id).or_default();
            owner.hsr = sheet.hsr.clone();
            owner.children = sheet.notes.clone();
            tree = &mut owner.children;
        }
        snapshot
    }
    fn export_audit_project(&mut self) {
        let Some(dir) = self
            .browse("")
            .set_title("Choose a folder for the audit project")
            .pick_folder()
        else {
            return;
        };
        match crate::audit::save(&self.audit_snapshot(), &dir) {
            Ok(()) => {
                self.message = format!(
                    "Exported audit project to {}",
                    dir.join("project.json").display()
                )
            }
            Err(e) => self.message = format!("Audit export failed: {e}"),
        }
    }
    fn import_rdl(&mut self) {
        let Some(file) = self
            .browse("rdl")
            .add_filter("SystemRDL entry file", &["rdl"])
            .pick_file()
        else {
            return;
        };
        self.return_to_root();
        self.log.info("RDL", format!("Reading {}", file.display()));
        self.rdl_job = Some(std::thread::spawn(move || {
            rdl::read(&file).map(|rows| (file, rows))
        }));
        self.message = "Reading SystemRDL…".into();
    }
    pub(super) fn poll_rdl(&mut self, ctx: &Context) {
        let Some(job) = self.root().rdl_job.as_ref() else {
            return;
        };
        if !job.is_finished() {
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
            return;
        }
        self.return_to_root();
        let (file, rows) = match self.rdl_job.take().unwrap().join() {
            Ok(Ok(result)) => {
                self.log.info("RDL", format!("{} entries", result.1.len()));
                result
            }
            Ok(Err(e)) => {
                self.log.error("RDL", &e);
                self.message = e;
                return;
            }
            Err(_) => {
                self.message = "RDL import worker stopped".into();
                return;
            }
        };
        let source = self
            .directory
            .as_ref()
            .map_or_else(|| file.clone(), |dir| rdl::source_path(dir, &file));
        match super::import_review::rdl_plan(&self.project, source, rows) {
            Ok(Some(plan)) => self.stage_plan(plan, false),
            Ok(None) => self.message = "Register map is up to date".into(),
            Err(e) => {
                self.log.error("RDL", &e);
                self.message = e
            }
        }
    }
    fn locate_diagnostic(&mut self, path: &str) {
        let snapshot = self.design_snapshot();
        let Some(rest) = path
            .strip_prefix(&snapshot.name)
            .and_then(|s| s.strip_prefix('/'))
        else {
            return;
        };
        let mut sheet = &snapshot;
        let mut route = vec![];
        let mut names = rest.split('/').peekable();
        while let Some(name) = names.next() {
            let mut found = sheet.instances.iter().filter(|(_, inst)| inst.name == name);
            let Some((&id, instance)) = found.next() else {
                return;
            };
            if found.next().is_some() {
                self.message = "Ambiguous instance path".into();
                return;
            }
            if names.peek().is_none() {
                self.trace_view.open = false;
                self.registers.open = false;
                self.open_tree_target(hierarchy_tree::Target {
                    module: route,
                    block: Some(id),
                });
                return;
            }
            let Some(key) = sheet
                .definitions
                .get(&instance.definition)
                .and_then(|def| def.rtl_type.as_ref())
            else {
                return;
            };
            let Some(child) = sheet.modules.get(key).or_else(|| snapshot.modules.get(key)) else {
                return;
            };
            sheet = child;
            route.push(id);
        }
    }
    pub(super) fn diagnostics_window(&mut self, ctx: &Context) {
        let Some(report) = &self.diagnostics else {
            return;
        };
        let mut open = true;
        let mut rerun = false;
        let mut locate = None;
        Window::new("Design diagnostics")
            .open(&mut open)
            .resizable(true)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(format!(
                        "{} errors · {} incomplete",
                        report.errors.len(),
                        report.incomplete.len()
                    ));
                    rerun = ui.button("Run again").clicked();
                });
                ScrollArea::vertical().max_height(450.).show(ui, |ui| {
                    for (label, items) in [
                        ("Error", &report.errors),
                        ("Incomplete", &report.incomplete),
                    ] {
                        for item in items {
                            let text =
                                format!("{label} · {} · {}", item.instance_path, item.message);
                            if matches!(item.code, "undriven" | "open_input" | "unconnected_port") {
                                if ui.link(text).clicked() {
                                    locate = Some(item.instance_path.clone());
                                }
                            } else {
                                ui.label(text);
                            }
                            ui.weak(&item.field);
                        }
                    }
                });
            });
        if !open {
            self.diagnostics = None
        } else if let Some(path) = locate {
            self.locate_diagnostic(&path);
        } else if rerun {
            self.validate_logged();
        }
    }
    fn confirm_save_before_close(&mut self) -> bool {
        if !self.has_changes() {
            return true;
        }
        match rfd::MessageDialog::new()
            .set_title("Close Project")
            .set_description(format!(
                "Save changes to {} before closing?",
                self.root().project.name
            ))
            .set_buttons(rfd::MessageButtons::YesNoCancel)
            .show()
        {
            rfd::MessageDialogResult::Yes => {
                self.save_project(false);
                !self.has_changes()
            }
            rfd::MessageDialogResult::No => true,
            _ => false,
        }
    }
    pub(super) fn close_project(&mut self) {
        if !self.confirm_save_before_close() {
            return;
        }
        self.return_to_root();
        if let Some(source) = self.review_source.as_mut() {
            if !source.confirm_save_before_close() {
                self.message = source.message.clone();
                return;
            }
        }
        self.reset(Project::starter_design(), None);
        self.message = "Project closed · Open or create a project".into();
    }
    pub(super) fn project_menu(&mut self, ui: &mut Ui) {
        let idle = self.root().import_job.is_none() && self.root().rdl_job.is_none();
        if ui.add_enabled(idle, Button::new("New Project…")).clicked() {
            ui.close_menu();
            self.new_project();
        }
        if ui.add_enabled(idle, Button::new("Open Project…")).clicked() {
            ui.close_menu();
            self.open();
        }
        if ui.add_enabled(idle, Button::new("Close Project")).clicked() {
            ui.close_menu();
            self.close_project();
        }
        if ui
            .add_enabled(self.log.path().is_some(), Button::new("Open Log"))
            .clicked()
        {
            ui.close_menu();
            if let Some(path) = self.log.path() {
                if let Err(e) = std::process::Command::new(if cfg!(windows) {
                    "notepad.exe"
                } else {
                    "xdg-open"
                })
                .arg(path)
                .spawn()
                {
                    self.message = e.to_string();
                }
            }
        }
        ui.separator();
        if ui
            .add_enabled(
                self.root().import_job.is_none()
                    && self.root().rdl_job.is_none()
                    && self.root().rtl_top.is_none()
                    && self.root().rtl_options.is_none(),
                Button::new("Import RTL…"),
            )
            .clicked()
        {
            ui.close_menu();
            if let Some(path) = self
                .browse("rtl")
                .set_title("Choose the top RTL file")
                .add_filter("Verilog / SystemVerilog", &["v", "sv"])
                .pick_file()
            {
                self.return_to_root();
                let project = self.directory.as_deref()
                    .or_else(|| self.review_source.as_ref()?.directory.as_deref());
                self.rtl_options = Some(rtl_options::Dialog::new(path, project, &self.launch_defines));
            }
        }
        if ui
            .add_enabled(idle, Button::new("Open Yosys Netlist…"))
            .clicked()
        {
            ui.close_menu();
            if let Some(path) = self
                .browse("rtl")
                .add_filter("Yosys JSON", &["json"])
                .pick_file()
            {
                match crate::rtl::Netlist::read(&path) {
                    Ok(n) => {
                        self.return_to_root();
                        self.remember_import_path(&path);
                        self.rtl = Some(n)
                    }
                    Err(e) => self.message = e,
                }
            }
        }
        if ui
            .add_enabled(
                self.root().rdl_job.is_none() && self.root().import_job.is_none(),
                Button::new("Import SystemRDL…"),
            )
            .clicked()
        {
            ui.close_menu();
            self.import_rdl();
        }
        ui.separator();
        if ui.button("Validate Design…").clicked() {
            ui.close_menu();
            self.validate_logged();
        }
        if ui.button("Save     Ctrl+S").clicked() {
            ui.close_menu();
            self.save()
        }
        if ui.button("Save As Project…").clicked() {
            ui.close_menu();
            self.save_project(true)
        }
        if ui.button("Export Review Copy…")
            .on_hover_text("Save verification notes, HSRs and public trace relationships to a separate project.json.")
            .clicked() {
            ui.close_menu();
            self.export_audit_project()
        }
        if self.root().review_source.is_some() {
            ui.separator();
            if ui.button("Compare with original project…").clicked() {
                ui.close_menu();
                self.return_to_root();
                self.compare_open = true;
                self.refresh_comparison();
            }
            if ui
                .add_enabled(idle, Button::new("Return to original project"))
                .clicked()
            {
                ui.close_menu();
                self.return_to_root();
                if self.discard() {
                    *self = *self.review_source.take().unwrap();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn audit_includes_unsaved_verification_on_the_open_occurrence() {
        let mut root = Project::empty();
        let host = root.place(Kind::Module, [0., 0.]);
        let definition = root.instances[&host].definition;
        root.definitions.get_mut(&definition).unwrap().rtl_type = Some("unit".into());
        let mut sheet = Project::empty();
        let owner = sheet.place(Kind::Combi, [0., 0.]);
        root.modules.insert("unit".into(), sheet);
        let mut editor = Editor::with_project(root);
        editor.enter_module(host, None);
        editor
            .project
            .notes
            .entry(owner)
            .or_default()
            .checks
            .push(crate::notes::NoteEntry {
                title: "Live check".into(),
                ..Default::default()
            });
        editor.place_hsr([0., 0.]);
        let copy = crate::audit::project(&editor.audit_snapshot()).unwrap();
        assert_eq!(
            copy.notes[&host].children[&owner].checks[0].title,
            "Live check"
        );
        assert_eq!(copy.notes[&host].hsr.len(), 1);
        assert_eq!(editor.module_path(), vec![host]);
    }
    #[test]
    fn replacing_a_review_keeps_unsaved_original_project() {
        let mut editor = Editor::with_project(Project::example());
        editor.project.name = "Unsaved name".into();
        editor.dirty = true;
        editor.begin_review(Project::empty());
        assert!(editor.review_source.is_some());
        editor.begin_review(Project::example());
        let original = editor.review_source.unwrap();
        assert_eq!(original.project.name, "Unsaved name");
        assert!(original.dirty);
    }
}
