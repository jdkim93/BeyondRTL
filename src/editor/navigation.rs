//! Browser-style navigation is independent of design edits and Undo.
use super::*;
use std::collections::VecDeque;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Trail {
    session: Arc<()>,
    back: VecDeque<Location>,
    forward: VecDeque<Location>,
}
pub(super) struct Location {
    session: Arc<()>,
    module: Vec<Id>,
    tab: usize,
    zoom: f32,
    pan: Vec2,
    selected: Option<Id>,
    port: Option<End>,
    line: Option<Line>,
    note: Option<note_view::NoteView>,
    section: inspector::Section,
    properties: bool,
    register: Option<registers::RegisterView>,
    trace: Option<trace_view::Bookmark>,
}
impl Editor {
    pub(super) fn trail_id(&self) -> usize {
        Arc::as_ptr(&self.trail.session) as usize
    }
    fn tab(&self) -> usize {
        if self.trace_view.open {
            2
        } else if self.registers.open {
            1
        } else {
            0
        }
    }
    fn switch_tab(&mut self, tab: usize) {
        if self.tab() == tab {
            return;
        }
        self.note_pick = None;
        self.trace_view.open = false;
        self.close_registers();
        self.first = None;
        match tab {
            2 => self.begin_trace(None),
            1 => self.registers.open = true,
            _ => {}
        }
    }
    pub(super) fn location(&self) -> Location {
        Location {
            session: self.trail.session.clone(),
            module: self.module_path(),
            tab: self.tab(),
            zoom: self.zoom,
            pan: self.pan,
            selected: self.selected,
            port: self.focus_port,
            line: self.line,
            note: self.note_view,
            section: self.section,
            properties: self.properties,
            register: self.registers.open.then(|| self.registers.clone()),
            trace: self.trace_view.open.then(|| self.trace_view.bookmark()),
        }
    }
    pub(super) fn record_move(&mut self, prev: Location) {
        if !Arc::ptr_eq(&prev.session, &self.trail.session) {
            return;
        }
        if self.tab() != prev.tab || prev.module != self.module_path() {
            self.trail.forward.clear();
            if self.trail.back.len() >= 100 {
                self.trail.back.pop_front();
            }
            self.trail.back.push_back(prev);
        }
    }
    fn travel(&mut self, forward: bool) {
        let stack = if forward {
            &mut self.trail.forward
        } else {
            &mut self.trail.back
        };
        let Some(to) = stack.pop_back() else { return };
        let current = self.location();
        let root = self.root();
        let mut sheet = &root.project;
        for id in &to.module {
            let Some(child) = sheet
                .instances
                .get(id)
                .and_then(|i| sheet.definitions.get(&i.definition))
                .and_then(|d| d.rtl_type.as_ref())
                .and_then(|key| root.project.modules.get(key))
            else {
                self.message = "Navigation target no longer exists".into();
                return;
            };
            sheet = child;
        }
        if forward {
            self.trail.back.push_back(current)
        } else {
            self.trail.forward.push_back(current)
        }
        self.open_tree_target(hierarchy_tree::Target {
            module: to.module,
            block: None,
        });
        self.navigation = None;
        self.note_pick = None;
        self.first = None;
        self.selected = to
            .selected
            .filter(|id| self.project.instances.contains_key(id));
        self.focus_port = to.port.filter(|e| self.project.port(*e).is_some());
        self.line = to.line.filter(|line| match line {
            Line::Group(id) => self.project.groups.contains_key(id),
            Line::Signal(e) => self.project.port(*e).is_some(),
        });
        self.properties = to.properties;
        self.section = to.section;
        self.note_view = to
            .note
            .filter(|n| self.project.instances.contains_key(&n.owner));
        self.scroll_note = self.note_view.is_some();
        self.zoom = to.zoom;
        self.pan = to.pan;
        self.switch_tab(to.tab);
        if let Some(mut view) = to.register {
            view.jump = None;
            view.reveal = true;
            self.registers = view;
        }
        if let Some(mark) = to.trace {
            self.trace_view.restore_mark(mark);
        }
    }
    pub(super) fn workspace_navigation(&mut self, ctx: &Context) -> bool {
        let root = self.root();
        if !self.workspace_shortcuts_available(ctx)
            || self.note_pick.is_some()
            || root.import_job.is_some()
            || root.rtl_options.is_some()
            || root.rtl_top.is_some()
            || root.rdl_job.is_some()
        {
            return false;
        }
        for (button, forward) in [
            (PointerButton::Extra1, false),
            (PointerButton::Extra2, true),
        ] {
            if ctx.input(|i| i.pointer.button_pressed(button)) {
                self.travel(forward);
                return true;
            }
        }
        let command = ctx.input_mut(|i| {
            if i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::Tab) {
                Some((self.tab() + 2) % 3)
            } else if i.consume_key(Modifiers::CTRL, Key::Tab) {
                Some((self.tab() + 1) % 3)
            } else {
                [Key::Num1, Key::Num2, Key::Num3]
                    .into_iter()
                    .position(|k| i.consume_key(Modifiers::CTRL, k))
            }
        });
        if let Some(tab) = command {
            self.switch_tab(tab);
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn setup() -> (Editor, Id) {
        let mut p = Project::empty();
        let id = p.place(Kind::Module, [120., 100.]);
        let def = p.instances[&id].definition;
        p.definitions.get_mut(&def).unwrap().rtl_type = Some("sub".into());
        p.modules.insert("sub".into(), Project::example());
        (Editor::with_project(p), id)
    }
    #[test]
    fn mouse_history_tabs_and_close() {
        let (mut e, id) = setup();
        let dir = tempfile::tempdir().unwrap();
        crate::project_files::create(dir.path(), &e.project).unwrap();
        e.open_disk(dir.path().to_owned()).unwrap();
        let ctx = Context::default();
        e.zoom = 1.75;
        e.pan = vec2(82., 52.);
        let before = e.location();
        e.enter_module(id, None);
        e.record_move(before);
        let child = e.module_path();
        e.zoom = 0.4;
        let selected = e.selected;
        let event = |e: &mut Editor, event: Event| {
            let input = RawInput {
                events: vec![event],
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                let mark = e.location();
                if !e.workspace_navigation(ctx) {
                    e.record_move(mark);
                }
            });
        };
        let key = |e: &mut Editor, key, modifiers| {
            event(
                e,
                Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                },
            )
        };
        let mouse = |e: &mut Editor, button| {
            for pressed in [true, false] {
                event(
                    e,
                    Event::PointerButton {
                        pos: pos2(12., 12.),
                        button,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                );
            }
        };
        key(&mut e, Key::Num2, Modifiers::CTRL);
        assert_eq!(e.tab(), 1);
        mouse(&mut e, PointerButton::Extra1);
        assert_eq!(e.tab(), 0);
        assert_eq!(e.selected, selected);
        assert_eq!(e.zoom, 0.4);
        mouse(&mut e, PointerButton::Extra1);
        assert!(e.parent.is_none());
        assert_eq!(e.pan, vec2(82., 52.));
        mouse(&mut e, PointerButton::Extra2);
        assert_eq!(e.module_path(), child);
        key(&mut e, Key::Num3, Modifiers::CTRL);
        assert_eq!(e.tab(), 2);
        key(&mut e, Key::Tab, Modifiers::CTRL);
        assert_eq!(e.tab(), 0);
        key(&mut e, Key::Tab, Modifiers::CTRL | Modifiers::SHIFT);
        assert_eq!(e.tab(), 2);
        key(&mut e, Key::Num1, Modifiers::CTRL);
        assert_eq!(e.tab(), 0);
        assert!(!e.has_changes());
        e.close_project();
        assert!(
            e.trail.back.is_empty()
                && e.parent.is_none()
                && e.disk.is_none()
                && e.log.path().is_none()
        );
    }
    #[test]
    fn module_double_click_enters_only_a_defined_child() {
        let (mut e, id) = setup();
        let point = e.block_rect(id).center();
        double(&mut e, point);
        assert_eq!(e.descend, Some((id, None)));
    }
    #[test]
    fn group_double_click_unfolds_members() {
        let mut p = Project::empty();
        let a = p.place(Kind::Module, [50., 100.]);
        let b = p.place(Kind::Module, [550., 100.]);
        let g = p.create_group(a, b).unwrap();
        p.new_member(g, false, "data", 8).unwrap();
        let mut e = Editor::with_project(p);
        let pos = pos2(
            (e.block_rect(a).right() + e.block_rect(b).left()) * 0.5,
            100. + FIRST_PIN,
        );
        double(&mut e, pos);
        assert!(!e.project.groups[&g].collapsed);
    }
    #[test]
    fn group_socket_name_expands_instead_of_entering_module() {
        let (mut e, id) = setup();
        let other = e.project.place(Kind::Module, [550., 100.]);
        let g = e.project.create_group(id, other).unwrap();
        e.project.new_member(g, false, "request", 1).unwrap();
        let point = pos2(e.block_rect(id).right() - 23., 100. + FIRST_PIN);
        double(&mut e, point);
        assert!(!e.project.groups[&g].collapsed);
        assert_eq!(e.line, Some(Line::Group(g)));
        assert!(e.descend.is_none());
    }
    fn double(e: &mut Editor, point: Pos2) {
        let ctx = Context::default();

        for press in [None, Some(true), Some(false), Some(true), Some(false)] {
            let mut raw = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900., 600.))),
                ..Default::default()
            };
            raw.events.push(Event::PointerMoved(point));
            if let Some(pressed) = press {
                raw.events.push(Event::PointerButton {
                    pos: point,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                });
            }
            let _ = ctx.run(raw, |ctx| {
                CentralPanel::default()
                    .frame(Frame::NONE)
                    .show(ctx, |ui| e.canvas(ui));
            });
        }
    }
}
