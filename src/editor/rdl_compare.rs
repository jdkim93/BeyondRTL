//! Structured SystemRDL preview. Filtering never changes the update scope.
use super::*;
use crate::{
    rdl::{Item, Kind as RdlKind},
    rtl_changes::Plan,
};

struct Row {
    id: Id,
    action: &'static str,
    kind: &'static str,
    path: String,
    search: String,
}

#[derive(Default)]
pub(super) struct Changes {
    file: PathBuf,
    rows: Vec<Row>,
    selected: Option<Id>,
    filter: String,
    notes: bool,
}

impl Changes {
    pub(super) fn new(file: PathBuf) -> Self {
        Self {
            file,
            ..Default::default()
        }
    }
    pub(super) fn push(&mut self, id: Id, a: Option<&Item>, b: Option<&Item>) {
        let item = b.or(a).unwrap();
        let action = if a.is_none() {
            "Add"
        } else if b.is_none() {
            "Remove"
        } else {
            "Modify"
        };
        let kind = if item.kind == RdlKind::Field {
            "Field"
        } else {
            "Register"
        };
        self.rows.push(Row {
            id,
            action,
            kind,
            path: item.path.clone(),
            search: format!("{kind} {action} {}", item.path).to_lowercase(),
        });
    }

    pub(super) fn show(&mut self, ui: &mut Ui, base: &Project, plan: &Plan) -> (bool, bool) {
        import_ui::header(ui, 1040., Icon::Register, "Update Register Map");
        import_ui::path(ui, &self.file);
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(
                &mut self.notes,
                false,
                format!("Changes  {}", self.rows.len()),
            );
            ui.selectable_value(
                &mut self.notes,
                true,
                format!("Affected notes  {}", plan.notes.len()),
            );
            if !self.notes {
                ui.separator();
                ui.add(
                    TextEdit::singleline(&mut self.filter)
                        .hint_text("Filter by path, type or action")
                        .desired_width(230.),
                );
                if !self.filter.is_empty() && ui.button("Clear").clicked() {
                    self.filter.clear();
                }
            }
        });
        let height = (ui.ctx().screen_rect().height() - 225.).clamp(130., 475.);
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        if self.notes {
            let mut body = ui.new_child(UiBuilder::new().max_rect(area));
            ScrollArea::vertical()
                .id_salt("affected_notes")
                .show(&mut body, |ui| {
                    if plan.notes.is_empty() {
                        ui.weak("No notes need review.");
                    }
                    for note in &plan.notes {
                        ui.add(Label::new(note).wrap().selectable(true));
                        ui.separator();
                    }
                });
        } else {
            let query = self.filter.trim().to_lowercase();
            let rows: Vec<_> = self
                .rows
                .iter()
                .filter(|r| r.search.contains(&query))
                .collect();
            if !rows.iter().any(|r| Some(r.id) == self.selected) {
                self.selected = rows.first().map(|r| r.id);
            }
            let split = area.left() + area.width() * 0.36;
            ui.painter().vline(
                split,
                area.y_range(),
                ui.visuals().widgets.noninteractive.bg_stroke,
            );
            let mut list = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_max(
                area.min,
                pos2(split - 8., area.bottom()),
            )));
            list.spacing_mut().item_spacing.y = 0.;
            if rows.is_empty() {
                list.weak("No matching changes");
            }
            ScrollArea::vertical()
                .id_salt(("rdl_rows", &self.file, &query))
                .auto_shrink([false, false])
                .show_rows(&mut list, 48., rows.len(), |ui, range| {
                    for row in &rows[range] {
                        let (rect, hit) =
                            ui.allocate_exact_size(vec2(ui.available_width(), 48.), Sense::click());
                        if hit.clicked() {
                            self.selected = Some(row.id);
                        }
                        let selected = self.selected == Some(row.id);
                        let p = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
                        if selected || hit.hovered() {
                            p.rect_filled(
                                rect,
                                3.,
                                if selected {
                                    ui.visuals().selection.bg_fill
                                } else {
                                    ui.visuals().widgets.hovered.weak_bg_fill
                                },
                            );
                        }
                        let ink = if selected && ui.visuals().dark_mode {
                            Color32::WHITE
                        } else {
                            ui.visuals().text_color()
                        };
                        let name = row.path.rsplit('.').next().unwrap_or_default();
                        p.text(
                            rect.min + vec2(8., 5.),
                            Align2::LEFT_TOP,
                            name,
                            FontId::monospace(15.),
                            ink,
                        );
                        let color = if selected {
                            ink
                        } else {
                            import_ui::action_ink(ui, row.action)
                        };
                        p.text(
                            rect.min + vec2(8., 26.),
                            Align2::LEFT_TOP,
                            format!("{}  ·  {}  ·  {}", row.action, row.kind, row.path),
                            FontId::proportional(13.),
                            color,
                        );
                        p.hline(
                            rect.x_range(),
                            rect.bottom() - 0.5,
                            ui.visuals().widgets.noninteractive.bg_stroke,
                        );
                        hit.on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(&row.path);
                    }
                });
            if let Some(row) = rows.iter().find(|r| Some(r.id) == self.selected) {
                let mut view = ui.new_child(
                    UiBuilder::new()
                        .max_rect(Rect::from_min_max(pos2(split + 12., area.top()), area.max)),
                );
                ScrollArea::vertical()
                    .id_salt(("rdl_detail", &self.file, row.id))
                    .show(&mut view, |ui| {
                        ui.add(
                            Label::new(RichText::new(&row.path).strong())
                                .wrap()
                                .selectable(true),
                        );
                        ui.colored_label(
                            import_ui::action_ink(ui, row.action),
                            format!("{} · {}", row.action, row.kind),
                        );
                        let old = base.rdl.lookup(row.id).map(|(_, item)| item);
                        let new = plan.project.rdl.lookup(row.id).map(|(_, item)| item);
                        values(ui, old, new);
                    });
            }
        }
        import_ui::footer(
            ui,
            format!("Apply all changes ({})", self.rows.len()),
            true,
            "Updates the entire map, including filtered items. Ctrl+S saves.",
        )
    }
}

fn values(ui: &mut Ui, old: Option<&Item>, new: Option<&Item>) {
    let props = |i: Option<&Item>| {
        i.map(|i| {
            [
                Some(format!("0x{:X}", i.address)),
                i.width.map(|n| n.to_string()),
                i.msb.zip(i.lsb).map(|(m, l)| format!("[{m}:{l}]")),
                i.access.as_ref().map(|_| i.sw_mode().to_owned()),
                i.reset.clone(),
                i.onread.clone(),
                i.onwrite.clone(),
                i.name.clone(),
                i.doc_desc_title.clone(),
                i.doc_remark.clone(),
                i.doc_internal_only.clone(),
                i.description.clone(),
            ]
        })
        .unwrap_or_default()
    };
    let (a, b) = (props(old), props(new));
    let names = [
        "Address",
        "Width",
        "Bits",
        "Access",
        "Reset",
        "On read",
        "On write",
        "Name",
        "Title",
        "Remark",
        "Internal mask",
        "Description",
    ];
    let first = (ui.available_width() * 0.23).min(108.);
    let cell = (ui.available_width() - first - ui.spacing().item_spacing.x * 2.).max(60.) / 2.;
    ui.separator();
    ui.horizontal_top(|ui| {
        ui.allocate_ui(vec2(first, 18.), |ui| {
            ui.weak("Property");
        });
        for label in [
            if old.is_none() {
                "Not in project"
            } else {
                "Project"
            },
            if new.is_none() {
                "Not in RDL"
            } else {
                "Imported RDL"
            },
        ] {
            ui.allocate_ui(vec2(cell, 18.), |ui| {
                ui.strong(label);
            });
        }
    });
    // Put modified properties above unchanged context, especially long descriptions.
    for changed in [true, false] {
        for (index, key) in names.iter().enumerate() {
            let pair = [a[index].as_deref(), b[index].as_deref()];
            if pair == [None, None] || (pair[0] != pair[1]) != changed {
                continue;
            }
            ui.separator();
            ui.horizontal_top(|ui| {
                ui.allocate_ui(vec2(first, 18.), |ui| {
                    ui.add(Label::new(RichText::new(*key).strong()).wrap());
                });
                for (value, action) in pair.into_iter().zip(["Remove", "Add"]) {
                    ui.allocate_ui(vec2(cell, 18.), |ui| {
                        ui.set_max_width(cell);
                        let mut text = RichText::new(value.unwrap_or("—"));
                        if changed && value.is_some() {
                            text = text.color(import_ui::action_ink(ui, action));
                        }
                        ui.add(Label::new(text).wrap().selectable(true));
                    });
                }
            });
        }
    }
}
