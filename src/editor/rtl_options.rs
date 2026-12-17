use super::*;
use crate::rtl::defines::{default_file, Settings};
use std::path::Path;

pub(super) struct Dialog {
    top: PathBuf,
    default: Option<PathBuf>,
    file: Option<PathBuf>,
    preview: Result<Settings, String>,
}

impl Dialog {
    pub(super) fn new(top: PathBuf, project: Option<&Path>, overrides: &[String]) -> Self {
        let file = default_file(&top, project);
        let preview = Settings::load(file.as_deref(), overrides);
        Self {
            top,
            default: file.clone(),
            file,
            preview,
        }
    }

    fn options(&mut self, ui: &mut Ui, overrides: &[String]) {
        ui.strong("Top file");
        ui.label(self.top.display().to_string());
        ui.separator();
        ui.strong("Preprocessor file");
        ui.label(
            self.file
                .as_deref()
                .map_or_else(|| "None".to_owned(), |p| p.display().to_string()),
        );
        ui.horizontal_wrapped(|ui| {
            let mut reload = false;
            if ui.button("Browse…").clicked() {
                let mut picker = rfd::FileDialog::new().add_filter("Defines", &["f", "txt"]);
                if let Some(dir) = self.file.as_ref().unwrap_or(&self.top).parent() {
                    picker = picker.set_directory(dir);
                }
                if let Some(path) = picker.pick_file() {
                    self.file = Some(path);
                    reload = true;
                }
            }
            if ui
                .add_enabled(self.file != self.default, Button::new("Project default"))
                .clicked()
            {
                self.file = self.default.clone();
                reload = true;
            }
            if ui
                .add_enabled(self.file.is_some(), Button::new("No file"))
                .clicked()
            {
                self.file = None;
                reload = true;
            }
            if reload || ui.button("Reload").clicked() {
                self.preview = Settings::load(self.file.as_deref(), overrides);
            }
        });
        ui.separator();
        if !overrides.is_empty() {
            ui.label(format!("Launch overrides · {}", overrides.join(", ")));
        }
        ScrollArea::vertical()
            .max_height(230.)
            .show(ui, |ui| match &self.preview {
                Ok(settings) => {
                    ui.strong("Effective defines");
                    if settings.defines.is_empty() {
                        ui.label("None · SYNTHESIS is undefined");
                    }
                    for spec in &settings.defines {
                        ui.monospace(spec);
                    }
                    if !settings.includes.is_empty() {
                        ui.strong("Additional include directories");
                        for dir in &settings.includes {
                            ui.label(dir.display().to_string());
                        }
                    }
                }
                Err(e) => {
                    ui.colored_label(ui.visuals().error_fg_color, e);
                }
            });
    }
}

impl Editor {
    pub(super) fn show_rtl_options(&mut self, ctx: &Context) {
        let Some(mut dialog) = self.rtl_options.take() else {
            return;
        };
        let mut open = true;
        let mut start = false;
        let mut cancel = false;
        Window::new("Import RTL")
            .open(&mut open)
            .default_width(480.)
            .show(ctx, |ui| {
                dialog.options(ui, &self.launch_defines);
                ui.separator();
                ui.horizontal(|ui| {
                    start = ui
                        .add_enabled(dialog.preview.is_ok(), Button::new("Import"))
                        .clicked();
                    cancel = ui.button("Cancel").clicked();
                });
            });
        if start {
            let Ok(settings) = dialog.preview else { return };
            let path = dialog.top;
            self.log.start();
            self.log.info(
                "RTL",
                format!(
                    "Import {} · defines {:?} · includes {:?}",
                    path.display(),
                    settings.defines,
                    settings.includes
                ),
            );
            self.remember_import_path(&path);
            self.message = "Reading top RTL file…".into();
            self.import_job = Some(crate::rtl::progress::Job::logged(
                self.log.clone(),
                false,
                move || {
                    crate::rtl::TopImport::configured(&path, settings).map(RtlImportStep::Choose)
                },
            ));
        } else if open && !cancel {
            self.rtl_options = Some(dialog);
        }
    }
}
