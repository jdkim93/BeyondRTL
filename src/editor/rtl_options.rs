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
        Frame::NONE
            .fill(ui.visuals().faint_bg_color)
            .inner_margin(10.)
            .corner_radius(4.)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    Icon::Sheet.mark(ui, 18.);
                    ui.add(
                        Label::new(
                            RichText::new(
                                self.top.file_name().unwrap_or_default().to_string_lossy(),
                            )
                            .monospace()
                            .strong(),
                        )
                        .truncate(),
                    );
                });
                import_ui::path(ui, &self.top);
            });
        ui.add_space(4.);
        ui.horizontal(|ui| {
            ui.strong("Preprocessor file");
            ui.weak(if self.file.is_none() {
                "No file"
            } else if self.file == self.default {
                "Project default"
            } else {
                "Custom"
            });
        });
        if let Some(path) = &self.file {
            import_ui::path(ui, path);
        }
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
                .add_enabled(self.file != self.default, Button::new("Reset to default"))
                .clicked()
            {
                self.file = self.default.clone();
                reload = true;
            }
            if ui
                .add_enabled(self.file.is_some(), Button::new("Clear file"))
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
            ui.strong("Launch overrides");
            ui.monospace(overrides.join(", "));
        }
        match &self.preview {
            Ok(settings) => {
                ui.columns(2, |cols| {
                    options_list(
                        &mut cols[0],
                        "Effective defines",
                        settings.defines.len(),
                        settings.defines.iter().cloned(),
                        "No macros defined",
                    );
                    options_list(
                        &mut cols[1],
                        "Include directories",
                        settings.includes.len(),
                        settings.includes.iter().map(|p| p.display().to_string()),
                        "No additional directories",
                    );
                });
                let synthesis = settings
                    .defines
                    .iter()
                    .any(|s| s.split('=').next() == Some("SYNTHESIS"));
                ui.weak(if synthesis {
                    "SYNTHESIS is defined"
                } else {
                    "SYNTHESIS is undefined"
                });
            }
            Err(e) => {
                ui.colored_label(ui.visuals().error_fg_color, "Check the preprocessor file");
                ui.add(Label::new(e).wrap().selectable(true));
            }
        }
    }
}

fn options_list(
    ui: &mut Ui,
    title: &str,
    count: usize,
    values: impl Iterator<Item = String>,
    empty: &str,
) {
    ui.horizontal_wrapped(|ui| {
        ui.strong(title);
        ui.weak(count.to_string());
    });
    Frame::NONE
        .fill(ui.visuals().faint_bg_color)
        .inner_margin(9.)
        .corner_radius(4.)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            if count == 0 {
                ui.weak(empty);
            }
            for value in values {
                ui.add(
                    Label::new(RichText::new(&value).monospace())
                        .wrap()
                        .selectable(true),
                )
                .on_hover_text(value);
            }
        });
}

impl Editor {
    pub(super) fn show_rtl_options(&mut self, ctx: &Context) {
        let Some(mut dialog) = self.rtl_options.take() else {
            return;
        };
        let response = Modal::new("rtl_import_options".into()).show(ctx, |ui| {
            import_ui::header(ui, 660., Icon::Chip, "Import RTL");
            ui.separator();
            ScrollArea::vertical()
                .id_salt("rtl_options_body")
                .max_height((ctx.screen_rect().height() - 168.).clamp(120., 510.))
                .show(ui, |ui| {
                    dialog.options(ui, &self.launch_defines);
                });
            let hint = if dialog.preview.is_err() {
                "Fix the settings or clear the file to continue."
            } else if self.directory.is_some() {
                "Review changes before updating the project."
            } else {
                "Open the RTL for review."
            };
            import_ui::footer(ui, "Import".into(), dialog.preview.is_ok(), hint)
        });
        let (start, cancel) = response.inner;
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
            self.discovery_elapsed = std::time::Duration::ZERO;
            self.import_job = Some(crate::rtl::progress::Job::logged(
                self.log.clone(),
                false,
                move || {
                    crate::rtl::TopImport::configured(&path, settings).map(RtlImportStep::Choose)
                },
            ));
        } else if !response.should_close() && !cancel {
            self.rtl_options = Some(dialog);
        }
    }
}
