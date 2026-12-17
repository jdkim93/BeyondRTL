use super::*;

pub(super) fn action_ink(ui: &Ui, action: &str) -> Color32 {
    match (action, ui.visuals().dark_mode) {
        ("Add", true) => Color32::from_rgb(119, 207, 143),
        ("Add", false) => Color32::from_rgb(20, 115, 54),
        ("Remove", _) => ui.visuals().error_fg_color,
        ("Manual" | "Conflict", _) => ui.visuals().warn_fg_color,
        _ => ui.visuals().hyperlink_color,
    }
}
pub(super) fn primary(label: String) -> Button<'static> {
    Button::new(RichText::new(label).color(Color32::WHITE))
        .fill(Color32::from_rgb(0, 103, 175))
        .min_size(vec2(86., Icon::BUTTON_HEIGHT))
}

pub(super) fn header(ui: &mut Ui, width: f32, icon: Icon, title: &str) {
    ui.set_width((ui.ctx().screen_rect().width() - 56.).clamp(290., width));
    ui.spacing_mut().interact_size.y = Icon::BUTTON_HEIGHT;
    ui.horizontal(|ui| {
        icon.mark(ui, 23.);
        ui.heading(title);
    });
}

pub(super) fn path(ui: &mut Ui, path: &std::path::Path) {
    let full = path.display().to_string();
    ui.add(
        Label::new(RichText::new(&full).weak())
            .truncate()
            .selectable(true),
    )
    .on_hover_text(full);
}

pub(super) fn footer(ui: &mut Ui, action: String, enabled: bool, hint: &str) -> (bool, bool) {
    ui.separator();
    let mut apply = false;
    let mut cancel = false;
    ui.horizontal(|ui| {
        apply = ui.add_enabled(enabled, primary(action)).clicked();
        cancel = ui.button("Cancel").on_hover_text("Esc").clicked();
        ui.add(Label::new(RichText::new(hint).weak()).truncate())
            .on_hover_text(hint);
    });
    (apply, cancel)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rdl;

    fn draw(e: &mut Editor, ctx: &Context, size: Vec2, events: Vec<Event>) -> FullOutput {
        ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            |ctx| {
                e.show_rtl_options(ctx);
                e.import_preview(ctx);
            },
        )
    }

    fn label(frame: &FullOutput, name: &str) -> Pos2 {
        frame
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == name => {
                    let pos = t.pos + t.galley.size() * 0.5;
                    assert!(
                        s.clip_rect.contains(pos),
                        "{name} clipped at {pos:?} in {:?}",
                        s.clip_rect
                    );
                    Some(pos)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing {name}"))
    }

    #[test]
    fn import_dialogs_show_settings_and_apply_rdl_in_both_themes() {
        for (visuals, size) in [
            (Visuals::dark(), vec2(1280., 800.)),
            (Visuals::light(), vec2(840., 620.)),
        ] {
            let ctx = Context::default();
            ctx.set_visuals(visuals);
            let mut e = Editor::with_project(Project::empty());
            e.launch_defines = vec!["CHIP_REV=2".into()];
            e.rtl_options = Some(rtl_options::Dialog::new(
                "uart_top.v".into(),
                None,
                &e.launch_defines,
            ));
            for _ in 0..3 {
                draw(&mut e, &ctx, size, vec![]);
            }
            let frame = draw(&mut e, &ctx, size, vec![]);
            for text in [
                "Import RTL",
                "uart_top.v",
                "Effective defines",
                "Include directories",
                "CHIP_REV=2",
                "Import",
                "Cancel",
            ] {
                label(&frame, text);
            }
            let cancel = label(&frame, "Cancel");
            let click = |e: &mut Editor, pos| {
                for pressed in [true, false] {
                    draw(
                        e,
                        &ctx,
                        size,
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
            };
            click(&mut e, cancel);
            assert!(e.rtl_options.is_none() && e.import_job.is_none());
            let source = PathBuf::from("rdl/sample.rdl");
            let mut rows:Vec<rdl::Item>=serde_json::from_str(r#"[{"path":"top.ctrl.start","kind":"Field","address":0,"msb":0,"lsb":0,"access":"rw","reset":"0"}]"#).unwrap();
            let mut p = Project::empty();
            p.rdl.update(source.clone(), rows.clone()).unwrap();
            rows[0].reset = Some("1".into());
            rows[0].description = Some("Long field description. ".repeat(60));
            let plan = import_review::rdl_plan(&p, source, rows).unwrap().unwrap();
            let mut e = Editor::with_project(p.clone());
            e.stage_rdl(plan);
            for _ in 0..3 {
                draw(&mut e, &ctx, size, vec![]);
            }
            let frame = draw(&mut e, &ctx, size, vec![]);
            for text in [
                "Update Register Map",
                "top.ctrl.start",
                "Reset",
                "Project",
                "Imported RDL",
                "Affected notes  0",
            ] {
                label(&frame, text);
            }
            assert!(label(&frame, "0").x < label(&frame, "1").x);
            click(&mut e, label(&frame, "Apply all changes (1)"));
            assert!(!e.import_review.preview_open());
            assert_eq!(
                e.project.rdl.lookup(1).unwrap().1.reset.as_deref(),
                Some("1")
            );
            e.history_step(false);
            assert!(e.project == p);
        }
    }
}
