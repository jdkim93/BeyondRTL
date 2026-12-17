use super::*;
use crate::trace_settings::Settings;

fn section(ui: &mut Ui, title: &str, content: impl FnOnce(&mut Ui)) {
    ui.label(RichText::new(title).strong().size(15.));
    Frame::NONE
        .fill(ui.visuals().faint_bg_color)
        .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
        .corner_radius(7.)
        .inner_margin(Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_min_width(408.);
            content(ui);
        });
}
fn port_limit(ui: &mut Ui, label: &str, value: &mut u16) {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_sized(
                [78., Icon::BUTTON_HEIGHT],
                DragValue::new(value).range(1..=65535),
            )
            .on_hover_text("Drag or click to type a port count");
            ui.weak("Stop at ≥");
        });
    });
}
fn contents(ui: &mut Ui, settings: &mut Settings) -> (bool, bool) {
    let mut apply = false;
    let mut cancel = false;
    ui.spacing_mut().item_spacing.y = 9.;
    section(ui, "Startup", |ui| {
        ui.checkbox(&mut settings.reopen_last, "Reopen last project on startup");
        ui.weak("Close Project starts the next session without a project.");
    });
    ui.add_space(5.);
    section(ui, "Black box Trace", |ui| {
        ui.weak("Stop internal Trace when either limit is reached.");
        port_limit(ui, "Input ports", &mut settings.limits.inputs);
        ui.separator();
        port_limit(ui, "Output ports", &mut settings.limits.outputs);
        ui.separator();
        ui.weak("Each bus counts as one port. External wires stay connected.");
        ui.weak("Failed or ambiguous blocks always stop internal Trace.");
    });
    ui.add_space(4.);
    ui.horizontal(|ui| {
        if ui.button("Defaults").clicked() {
            *settings = Settings::default();
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            apply = ui
                .add(
                    Button::new(RichText::new("Apply").color(Color32::WHITE))
                        .fill(Color32::from_rgb(32, 104, 182))
                        .min_size(vec2(78., Icon::BUTTON_HEIGHT)),
                )
                .clicked();
            cancel = ui.button("Cancel").clicked();
        });
    });
    (apply, cancel)
}
impl Editor {
    pub(super) fn show_tool_settings(&mut self, ctx: &Context) {
        let Some(mut settings) = self.settings_dialog else {
            return;
        };
        let mut open = true;
        let result = Window::new("Tool settings")
            .collapsible(false)
            .resizable(false)
            .default_width(438.)
            .open(&mut open)
            .show(ctx, |ui| contents(ui, &mut settings))
            .and_then(|r| r.inner);
        match result {
            Some((true, _)) => match settings.save() {
                Ok(()) => {
                    open = false;
                    let mut editor = &mut *self;
                    loop {
                        editor.problems.refresh = true;
                        editor.trace_view.stale = true;
                        let Some((parent, ..)) = &mut editor.parent else {
                            break;
                        };
                        editor = parent;
                    }
                    if self.trace_view.open {
                        self.begin_trace(None)
                    }
                    self.message = "Tool settings saved".into();
                }
                Err(e) => self.message = format!("Cannot save settings: {e}"),
            },
            Some((_, true)) => open = false,
            _ => {}
        }
        self.settings_dialog = open.then_some(settings);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn startup_restores_disk_folder_and_respects_close_and_explicit_launch() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("last.json");
        let folder = temp.path().join("설계");
        let mut settings = Settings::default();
        assert!(settings.startup(&file, None).is_none());
        let mut app = Editor::with_project(Project::empty());
        std::fs::create_dir(&folder).unwrap();
        crate::project_files::create(&folder, &Project::empty()).unwrap();
        app.open_disk(folder.clone()).unwrap();
        assert!(app.begin_review(Project::empty()));
        settings.remember(&file, app.saved_workspace()).unwrap();
        let mut restarted = Editor::with_project(Project::empty());
        restarted
            .open_disk(settings.startup(&file, None).unwrap())
            .unwrap();
        assert_eq!(restarted.saved_workspace(), Some(folder.as_path()));
        assert_eq!(
            settings.startup(&file, Some(temp.path().to_owned())),
            Some(temp.path().to_owned())
        );
        settings.reopen_last = false;
        assert!(settings.startup(&file, None).is_none());
        settings.reopen_last = true;
        restarted.close_project();
        settings
            .remember(&file, restarted.saved_workspace())
            .unwrap();
        assert!(settings.startup(&file, None).is_none());
        std::fs::write(&file, b"broken").unwrap();
        assert!(settings.startup(&file, None).is_none());
    }
    #[test]
    fn settings_draw_both_sections() {
        let ctx = Context::default();
        let mut e = Editor::with_project(Project::empty());
        e.settings_dialog = Some(Settings::default());
        for dark in [true, false] {
            ctx.set_visuals(if dark {
                Visuals::dark()
            } else {
                Visuals::light()
            });
            for _ in 0..2 {
                let _ = ctx.run(Default::default(), |ctx| e.show_tool_settings(ctx));
            }
            let frame = ctx.run(Default::default(), |ctx| e.show_tool_settings(ctx));
            for label in [
                "Startup",
                "Black box Trace",
                "Input ports",
                "Output ports",
                "Apply",
                "Cancel",
            ] {
                assert!(
                    frame
                        .shapes
                        .iter()
                        .any(|s| matches!(&s.shape,Shape::Text(t) if t.galley.text()==label)),
                    "{label}"
                );
            }
        }
    }
}
