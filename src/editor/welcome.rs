//! Startup actions and a user-local recent list, independent of automatic reopen.
use super::*;
use crate::trace_settings::Settings;
use std::path::Path;

#[derive(Default)]
pub(super) struct Start {
    recent: Vec<PathBuf>,
}

fn file() -> Option<PathBuf> {
    Settings::last_path().map(|p| p.with_file_name("recent-projects.json"))
}

impl Start {
    pub(super) fn load() -> Self {
        let recent = file()
            .and_then(|p| crate::app_paths::read_setting(&p).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self { recent }
    }
    fn push(&mut self, path: PathBuf) {
        self.recent.retain(|p| p != &path);
        self.recent.insert(0, path);
        self.recent.truncate(8);
    }
    fn persist(&self) {
        if let Some(p) = file() {
            if let Err(e) = crate::trace_settings::write_json(&p, &self.recent) {
                eprintln!("Could not save recent projects: {e}");
            }
        }
    }
}

pub(super) fn remember(path: &Path) {
    if cfg!(test) {
        return;
    }
    if let Ok(path) = std::path::absolute(path) {
        let mut start = Start::load();
        start.push(path);
        start.persist();
    }
}

enum Action {
    New,
    Open,
    Rtl,
    Netlist,
    Settings,
    Example,
    Recent(PathBuf),
    Forget(usize),
}

fn link(ui: &mut Ui, icon: Icon, text: &str) -> bool {
    let (rect, hit) = ui.allocate_exact_size(vec2(ui.available_width(), 28.), Sense::click());
    let color = ui.visuals().hyperlink_color;
    if hit.hovered() || hit.has_focus() {
        ui.painter()
            .rect_filled(rect, 3., ui.visuals().widgets.hovered.weak_bg_fill);
    }
    icon.paint(
        ui.painter(),
        Rect::from_center_size(rect.left_center() + vec2(13., 0.), vec2(20., 20.)),
        color,
    );
    ui.painter().text(
        rect.left_center() + vec2(32., 0.),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(16.),
        color,
    );
    hit.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn actions(ui: &mut Ui, next: &mut Option<Action>) {
    ui.label(RichText::new("Start").size(21.));
    ui.add_space(4.);
    for (icon, name, action) in [
        (Icon::Sheet, "New Project…", Action::New),
        (Icon::Folder, "Open Project…", Action::Open),
        (Icon::Chip, "Import RTL…", Action::Rtl),
        (Icon::Wire, "Open Yosys Netlist…", Action::Netlist),
        (Icon::Properties, "Tool settings…", Action::Settings),
    ] {
        if link(ui, icon, name) {
            *next = Some(action);
        }
    }
    ui.add_space(20.);
    ui.label(RichText::new("Example").size(19.));
    if link(ui, Icon::LogicBlock, "Request Controller") {
        *next = Some(Action::Example);
    }
}

impl Start {
    fn recent(&self, ui: &mut Ui, next: &mut Option<Action>) {
        ui.label(RichText::new("Recent").size(21.));
        ui.add_space(4.);
        if self.recent.is_empty() {
            ui.weak("Open or create a project to see it here.");
        }
        for (index, path) in self.recent.iter().enumerate() {
            let name = path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy();
            ui.horizontal(|ui| {
                let (rect, hit) = ui.allocate_exact_size(
                    vec2((ui.available_width() - 38.).max(100.), 44.),
                    Sense::click(),
                );
                if hit.hovered() || hit.has_focus() {
                    ui.painter()
                        .rect_filled(rect, 3., ui.visuals().widgets.hovered.weak_bg_fill);
                }
                let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
                painter.text(
                    rect.min + vec2(4., 2.),
                    Align2::LEFT_TOP,
                    name,
                    FontId::proportional(16.),
                    ui.visuals().hyperlink_color,
                );
                painter.text(
                    rect.min + vec2(4., 24.),
                    Align2::LEFT_TOP,
                    path.display().to_string(),
                    FontId::proportional(13.),
                    ui.visuals().weak_text_color(),
                );
                if hit
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(path.display().to_string())
                    .clicked()
                {
                    *next = Some(Action::Recent(path.clone()));
                }
                if ui
                    .small_button("×")
                    .on_hover_text("Remove from Recent only")
                    .clicked()
                {
                    *next = Some(Action::Forget(index));
                }
            });
            ui.add_space(5.);
        }
    }
}

impl Editor {
    pub(super) fn has_comparison(&self) -> bool {
        self.import_review.imported.is_some()
            && !self
                .review_source
                .as_ref()
                .is_some_and(|s| s.welcome.is_some())
    }
    pub(super) fn back_label(&self) -> &'static str {
        if self
            .review_source
            .as_ref()
            .is_some_and(|s| s.welcome.is_some())
        {
            "Back to Start"
        } else {
            "Back to Project"
        }
    }
    pub(super) fn welcome_page(&mut self, ctx: &Context) {
        let Some(start) = self.welcome.as_ref() else {
            return;
        };
        let mut next = None;
        let idle = self.import_job.is_none()
            && self.rtl_options.is_none()
            && self.rtl_top.is_none()
            && self.rtl.is_none()
            && self.settings_dialog.is_none();
        CentralPanel::default().show(ctx, |ui| {
            ScrollArea::vertical().show(ui, |ui| {
                let x = ((ui.available_width() - 860.) / 2.).max(12.);
                ui.add_space((ctx.screen_rect().height() * 0.14).min(140.));
                ui.horizontal_top(|ui| {
                    ui.add_space(x);
                    ui.vertical(|ui| {
                        ui.set_width((ui.available_width() - x).max(250.));
                        ui.horizontal(|ui| {
                            crate::icons::app_mark(ui, 42.);
                            ui.label(RichText::new("BeyondRTL").size(38.));
                        });
                        ui.weak(RichText::new("RTL design and review").size(18.));
                        ui.add_space(30.);
                        ui.add_enabled_ui(idle, |ui| {
                            if ui.available_width() > 640. {
                                ui.columns(2, |cols| {
                                    actions(&mut cols[0], &mut next);
                                    start.recent(&mut cols[1], &mut next);
                                });
                            } else {
                                actions(ui, &mut next);
                                ui.add_space(20.);
                                start.recent(ui, &mut next);
                            }
                        });
                        if !self.message.is_empty() {
                            ui.add_space(16.);
                            ui.label(&self.message);
                        }
                    });
                });
            });
        });
        match next {
            Some(Action::New) => self.new_project(),
            Some(Action::Open) => self.open(),
            Some(Action::Rtl) => self.pick_rtl(),
            Some(Action::Netlist) => self.pick_netlist(),
            Some(Action::Settings) => self.settings_dialog = Some(Settings::load()),
            Some(Action::Example) => self.reset(Project::starter_design(), None),
            Some(Action::Recent(path)) => self.open_project(path),
            Some(Action::Forget(i)) => {
                let start = self.welcome.as_mut().unwrap();
                start.recent.remove(i);
                start.persist();
            }
            None => return,
        }
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn welcome_recent_click_close_and_standalone_import() {
        let dir = tempfile::tempdir().unwrap();
        crate::project_files::create(dir.path(), &Project::empty()).unwrap();
        let mut start = Start::default();
        for i in 0..12 {
            start.push(PathBuf::from(format!("proj{i}")));
        }
        start.push(dir.path().to_owned());
        start.push(dir.path().to_owned());
        assert_eq!(start.recent.len(), 8);
        assert_eq!(start.recent[1], PathBuf::from("proj11"));
        let ctx = Context::default();
        let mut editor = Editor::with_project(Project::empty());
        editor.welcome = Some(start);
        let show = |e: &mut Editor, events| {
            ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1150., 860.))),
                    events,
                    ..Default::default()
                },
                |ctx| e.welcome_page(ctx),
            )
        };
        for visuals in [Visuals::dark(), Visuals::light()] {
            ctx.set_visuals(visuals);
            show(&mut editor, vec![]);
            let out = show(&mut editor, vec![]);
            for text in [
                "BeyondRTL",
                "Recent",
                "New Project…",
                "Open Project…",
                "Import RTL…",
                "Request Controller",
            ] {
                assert!(
                    out.shapes
                        .iter()
                        .any(|s| matches!(&s.shape,Shape::Text(t) if t.galley.text()==text)),
                    "{text}"
                );
            }
        }
        let out = show(&mut editor, vec![]);
        let pos = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t)
                    if t.galley.text() == dir.path().file_name().unwrap().to_string_lossy() =>
                {
                    Some(t.pos + vec2(6., 6.))
                }
                _ => None,
            })
            .unwrap();
        for pressed in [true, false] {
            show(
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
        assert_eq!(editor.directory.as_deref(), Some(dir.path()));
        assert!(editor.welcome.is_none());
        editor.close_project();
        assert!(editor.welcome.is_some() && editor.project.instances.is_empty());
        editor.receive_rtl(Project::example(), "top.v".into(), "top".into(), vec![]);
        assert!(!editor.has_comparison() && editor.welcome.is_none());
        assert!(editor.leave_rtl_review());
        assert!(editor.welcome.is_some());
    }
}
