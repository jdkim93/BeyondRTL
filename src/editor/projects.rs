use super::*;
use crate::{project_files, rdl};

pub(super) type RdlJob = std::thread::JoinHandle<Result<(PathBuf, Vec<rdl::Item>), String>>;

impl Editor {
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
    pub(super) fn begin_review(&mut self, project: Project) {
        self.rtl = None;
        self.return_to_root();
        if self.review_source.is_some() && !self.discard() {
            return;
        }
        let review = Self::with_project(project);
        let mut previous = std::mem::replace(self, review);
        self.theme = previous.theme;
        self.grid = previous.grid;
        self.grid_pattern = previous.grid_pattern;
        self.review_source = Some(
            previous
                .review_source
                .take()
                .unwrap_or_else(|| Box::new(previous)),
        );
        self.navigation = Some(Navigate::Fit);
        self.message = "RTL review · Save As Project to keep a separate copy".into();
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
        let result = if new {
            project_files::create(&dir, &saved)
        } else {
            project_files::save(&dir, &saved)
        };
        match result {
            Ok(()) => {
                self.directory = Some(dir);
                self.project = saved;
                self.history.current = self.project.clone();
                self.history.saved = self.project.clone();
                self.dirty = false;
                self.message = "Project saved".into()
            }
            Err(e) => self.message = e,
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
            Ok(()) => self.reset(project, Some(dir)),
            Err(e) => self.message = e,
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
            Ok(Ok(result)) => result,
            Ok(Err(e)) => {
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
        let count = rows.len();
        match self.project.rdl.update(source, rows) {
            Ok(()) => {
                self.history.record(&self.project, false);
                self.dirty = self.project != self.history.saved;
                self.message =
                    format!("Imported {count} registers and fields · Save to keep changes");
            }
            Err(e) => self.message = e,
        }
    }
    pub(super) fn rdl_details(&mut self, ctx: &Context) {
        let Some(id) = self.rdl_detail else { return };
        let Some((source, item)) = self.project.rdl.lookup(id) else {
            self.rdl_detail = None;
            return;
        };
        let mut open = true;
        Window::new("SystemRDL reference")
            .open(&mut open)
            .resizable(true)
            .show(ctx, |ui| {
                ui.strong(&item.path);
                ui.label(item.detail());
                ui.weak(source.file.display().to_string());
            });
        if !open {
            self.rdl_detail = None;
        }
    }
    pub(super) fn project_menu(&mut self, ui: &mut Ui) {
        if ui.button("New Project…").clicked() {
            ui.close_menu();
            self.new_project();
        }
        if ui.button("Open Project…").clicked() {
            ui.close_menu();
            self.open();
        }
        ui.separator();
        if ui
            .add_enabled(
                self.root().import_job.is_none() && self.root().rdl_job.is_none(),
                Button::new("Import RTL Folder…"),
            )
            .clicked()
        {
            ui.close_menu();
            if let Some(dir) = self
                .browse("rtl")
                .set_title("Choose an RTL source folder")
                .pick_folder()
            {
                self.return_to_root();
                self.message = "Reading RTL with Yosys…".into();
                self.import_job = Some(std::thread::spawn(move || {
                    crate::rtl::Netlist::folder(&dir)
                }));
            }
        }
        if ui.button("Open Yosys Netlist…").clicked() {
            ui.close_menu();
            if let Some(path) = self
                .browse("rtl")
                .add_filter("Yosys JSON", &["json"])
                .pick_file()
            {
                match crate::rtl::Netlist::read(&path) {
                    Ok(n) => {
                        self.return_to_root();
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
        if ui.button("Save     Ctrl+S").clicked() {
            ui.close_menu();
            self.save()
        }
        if ui.button("Save As Project…").clicked() {
            ui.close_menu();
            self.save_project(true)
        }
        if self.root().review_source.is_some() {
            ui.separator();
            if ui.button("Compare with original project…").clicked() {
                ui.close_menu();
                self.return_to_root();
                self.compare_open = true;
                self.changes = crate::rtl_changes::compare(
                    &self.review_source.as_ref().unwrap().project,
                    &self.project,
                );
            }
            if ui.button("Return to original project").clicked() {
                ui.close_menu();
                self.return_to_root();
                if self.discard() {
                    *self = *self.review_source.take().unwrap();
                }
            }
        }
    }
    pub(super) fn review_comparison(&mut self, ctx: &Context) {
        if !self.compare_open {
            return;
        }
        let Some(source) = self.review_source.as_mut() else {
            return;
        };
        let mut open = true;
        Window::new("Compare RTL review with original project")
            .open(&mut open)
            .resizable(true)
            .show(ctx, |ui| {
                let changes = &self.changes;
                let mut applied = false;
                ui.label(format!(
                    "{} → {}   ·   {} differences",
                    self.project.name,
                    source.project.name,
                    changes.len()
                ));
                ScrollArea::vertical().max_height(400.).show_rows(
                    ui,
                    20.,
                    changes.len(),
                    |ui, range| {
                        for change in &changes[range] {
                            ui.horizontal(|ui| {
                                if change.can_apply() && ui.small_button("Apply").clicked() {
                                    match change.apply(&mut source.project, &self.project) {
                                        Ok(()) => {
                                            source.history.record(&source.project, false);
                                            source.dirty = true;
                                            applied = true;
                                            self.message =
                                                "Applied to the original project in memory".into();
                                        }
                                        Err(e) => self.message = e,
                                    }
                                }
                                ui.label(change.label());
                            });
                        }
                    },
                );
                if applied {
                    self.changes = crate::rtl_changes::compare(&source.project, &self.project);
                }
            });
        self.compare_open = open;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
