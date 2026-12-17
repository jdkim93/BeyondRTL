//! Context-sensitive diagram and note commands.
use super::*;

const TOOL_KEYS: [Key; TOOLS.len()] = [
    Key::Num1,
    Key::Num2,
    Key::Num3,
    Key::Num4,
    Key::Num5,
    Key::Num6,
    Key::Num7,
    Key::Num8,
    Key::Num9,
];

pub(super) fn editing_text(ctx: &Context) -> bool {
    ctx.memory(|m| m.focused())
        .is_some_and(|id| TextEdit::load_state(ctx, id).is_some())
}

pub(super) fn pressed(ctx: &Context, key: Key) -> bool {
    ctx.input_mut(|i| i.modifiers.is_none() && i.consume_key(Modifiers::NONE, key))
}

// Holding a navigation key must not walk several levels or re-arm a completed pick.
pub(super) fn function_pressed(ctx: &Context, key: Key) -> bool {
    ctx.input_mut(|input| {
        let mut pressed = false;
        input.events.retain(|event| {
            if let Event::Key {
                key: actual,
                pressed: true,
                repeat,
                modifiers,
                ..
            } = event
            {
                if *actual == key && modifiers.is_none() {
                    pressed |= !repeat;
                    return false;
                }
            }
            true
        });
        pressed
    })
}

#[derive(Clone, Copy, Hash)]
pub(super) enum ColorTarget {
    Wire(End),
    Border(Id),
}
impl ColorTarget {
    pub(super) fn rgb(self, p: &Project, fallback: Color32) -> [u8; 3] {
        match self {
            Self::Wire(end) => p.review.color(end),
            Self::Border(id) => p.review.borders.get(&id).copied(),
        }
        .unwrap_or([fallback.r(), fallback.g(), fallback.b()])
    }
    pub(super) fn set(self, p: &mut Project, rgb: [u8; 3]) {
        match self {
            Self::Wire(end) => p.review.set_color(end, rgb),
            Self::Border(id) => {
                p.review.borders.insert(id, rgb);
            }
        }
    }
}
impl Editor {
    pub(super) fn navigation_shortcuts(&mut self, ctx: &Context) {
        if !self.shortcuts_available(ctx) || self.note_pick.is_some() || editing_text(ctx) {
            return;
        }
        if function_pressed(ctx, Key::F1) {
            if self.registers.open {
                self.close_registers();
            } else {
                self.ascend = self.parent.is_some();
            }
        } else if !self.registers.open && function_pressed(ctx, Key::F2) {
            if let Some(id) = self
                .selected
                .filter(|id| self.project.instances.contains_key(id))
            {
                self.descend = Some((id, None));
            }
        } else if function_pressed(ctx, Key::F3) {
            self.registers.open = true;
        }
    }

    pub(super) fn shortcuts_available(&self, ctx: &Context) -> bool {
        !self.trace_view.open && self.workspace_shortcuts_available(ctx)
    }
    pub(super) fn workspace_shortcuts_available(&self, ctx: &Context) -> bool {
        self.settings_dialog.is_none()
            && !self.search.open
            && !self.logic_dialog.open
            && !self.menu_open
            && !self.compare_open
            && self.rtl.is_none()
            && !self.import_review.preview_open()
            && !ctx.memory(|m| m.any_popup_open() || m.top_modal_layer().is_some())
    }

    pub(super) fn diagram_shortcuts(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx();
        let enabled = self.shortcuts_available(ctx) && !editing_text(ctx);
        if enabled {
            for (key, (tool, _, _)) in TOOL_KEYS.into_iter().zip(TOOLS) {
                if pressed(ctx, key) {
                    self.choose(tool);
                    break;
                }
            }
        }
        let target = match (self.line, self.selected) {
            (Some(Line::Signal(source)), _) => ColorTarget::Wire(source),
            (None, Some(id)) if self.project.instances.contains_key(&id) => ColorTarget::Border(id),
            _ => return,
        };
        let popup = ui.make_persistent_id(("diagram_color", self.module_path(), target));
        if enabled && pressed(ctx, Key::C) {
            let rect = ui.max_rect();
            let pos = ctx
                .pointer_hover_pos()
                .filter(|p| rect.contains(*p))
                .unwrap_or(rect.center());
            ctx.data_mut(|d| d.insert_temp(popup, pos));
            ctx.memory_mut(|m| m.open_popup(popup));
        }
        if ctx.memory(|m| m.is_popup_open(popup)) {
            let pos = ctx
                .data(|d| d.get_temp::<Pos2>(popup))
                .unwrap_or(ui.max_rect().center());
            let anchor = ui.interact(
                Rect::from_min_size(pos, Vec2::ZERO),
                popup.with("anchor"),
                Sense::hover(),
            );
            let mut color = target.rgb(&self.project, self.theme.palette().wire);
            if wire_palette::popup(ui, popup, &anchor, &mut color) {
                target.set(&mut self.project, color);
                self.dirty = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(ctx: &Context, editor: &mut Editor, key: Key, edit: bool) -> bool {
        let mut popup = false;
        let input = RawInput {
            events: vec![Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                if edit {
                    ui.text_edit_singleline(&mut String::new()).request_focus();
                }
                editor.diagram_shortcuts(ui);
                popup = ctx.memory(|m| m.any_popup_open());
            });
        });
        popup
    }

    #[test]
    fn navigation_returns_through_registers_then_parent_and_stops_at_root() {
        let mut project = Project::empty();
        let owner = project.place(Kind::Module, [0., 0.]);
        let def = project.instances[&owner].definition;
        project.definitions.get_mut(&def).unwrap().rtl_type = Some("child".into());
        project.modules.insert("child".into(), Project::example());
        let mut editor = Editor::with_project(project);
        let ctx = Context::default();
        let navigate = |editor: &mut Editor, key| {
            let input = RawInput {
                events: [false, true]
                    .map(|pressed| Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    })
                    .to_vec(),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| editor.navigation_shortcuts(ctx));
        };
        navigate(&mut editor, Key::F2);
        let (id, pin) = editor.descend.take().unwrap();
        editor.enter_module(id, pin);
        editor.pan = vec2(24., 76.);
        navigate(&mut editor, Key::F3);
        assert!(editor.registers.open);
        navigate(&mut editor, Key::F1);
        assert!(!editor.registers.open && !editor.ascend);
        assert_eq!(editor.pan, vec2(24., 76.));
        navigate(&mut editor, Key::F1);
        assert!(editor.ascend);
        editor.leave_module();
        navigate(&mut editor, Key::F1);
        assert!(!editor.ascend && editor.parent.is_none());
    }

    #[test]
    fn tool_keys_follow_toolbar_order_and_leave_text_fields_alone() {
        let ctx = Context::default();
        let mut editor = Editor::with_project(Project::starter_design());
        for (key, (tool, _, _)) in TOOL_KEYS.into_iter().zip(TOOLS) {
            frame(&ctx, &mut editor, key, false);
            assert!(editor.tool == tool);
        }
        frame(&ctx, &mut editor, Key::Num2, true);
        assert!(editor.tool == Tool::Hsr);
    }

    #[test]
    fn block_border_shortcut_and_persistence() {
        let mut p = Project::empty();
        let ids = [
            p.place(Kind::Module, [0., 0.]),
            p.place(Kind::Combi, [250., 0.]),
            p.place(Kind::Sequential, [500., 0.]),
            p.place_logic_block([750., 0.]),
        ];
        let mut e = Editor::with_project(p);
        for id in ids {
            e.selected = Some(id);
            let ctx = Context::default();
            assert!(frame(&ctx, &mut e, Key::C, false));
            assert!(!frame(&ctx, &mut e, Key::Escape, false));
            ColorTarget::Border(id).set(&mut e.project, [10, 20, 30]);
        }
        let mut reopened = Project::decode(&e.project.snapshot_bytes().unwrap()).unwrap();
        assert_eq!(reopened.review.borders.len(), 4);
        assert!(reopened.review.colors.is_empty());
        let graph = crate::trace::Graph::build(&reopened);
        assert_eq!(graph.borders[&vec![ids[0]]], [10, 20, 30]);
        reopened.remove(ids[0]);
        assert!(!reopened.review.borders.contains_key(&ids[0]));
        assert!(!frame(&Context::default(), &mut e, Key::C, true));
    }
    #[test]
    fn color_key_requires_selection_and_escape_closes_palette() {
        let ctx = Context::default();
        let mut editor = Editor::with_project(Project::starter_design());
        editor.selected = None;
        assert!(!frame(&ctx, &mut editor, Key::C, false));
        editor.line = Some(Line::Signal(End {
            instance: 1,
            port: 2,
        }));
        assert!(frame(&ctx, &mut editor, Key::C, false));
        assert!(!frame(&ctx, &mut editor, Key::Escape, false));
        assert!(editor
            .project
            .review
            .color(End {
                instance: 1,
                port: 2
            })
            .is_none());
    }
}
