use super::*;
use crate::diagnostics::{
    Finding,
    Severity::{self, *},
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Tab {
    List,
    Follow,
    Output,
}
#[derive(Default)]
pub(super) struct Panel {
    pub open: Option<Tab>,
    pub selected: Option<usize>,
    pub refresh: bool,
    ready: bool,
    rows: Vec<Finding>,
    counts: [usize; 3],
    markers: BTreeMap<Vec<Id>, Vec<usize>>,
    filter: String,
    level: Option<Severity>,
    local: bool,
    expanded: BTreeSet<String>,
    last_failure: Option<String>,
    log: String,
    log_stamp: Option<(u64, std::time::SystemTime)>,
}
pub(super) fn tint(level: Severity, dark: bool) -> Color32 {
    match (level, dark) {
        (Error, true) => Color32::from_rgb(255, 117, 119),
        (Error, false) => Color32::from_rgb(182, 37, 52),
        (Warning, true) => Color32::from_rgb(255, 188, 79),
        (Warning, false) => Color32::from_rgb(159, 81, 0),
        (Info, true) => Color32::from_rgb(118, 189, 255),
        (Info, false) => Color32::from_rgb(23, 99, 177),
    }
}
pub(super) fn symbol(p: &Painter, c: Pos2, r: f32, level: Severity, filled: bool, dark: bool) {
    let color = tint(level, dark);
    let bg = if filled { color } else { Color32::TRANSPARENT };
    let ink = if !filled {
        color
    } else if dark {
        Color32::BLACK
    } else {
        Color32::WHITE
    };
    let pen = Stroke::new(1.4, ink);
    if level == Warning {
        p.add(Shape::convex_polygon(
            vec![
                c + vec2(0., -r * 1.2),
                c + vec2(-r, r * 0.8),
                c + vec2(r, r * 0.8),
            ],
            bg,
            Stroke::new(1.2, color),
        ));
    } else {
        p.circle(c, r, bg, Stroke::new(1.3, color));
    }
    if level == Error {
        for x in [-0.45, 0.45] {
            let d = vec2(x, 0.45) * r;
            p.line_segment([c - d, c + d], pen);
        }
    } else {
        let k = if level == Info { -1. } else { 1. };
        p.line_segment([c - vec2(0., 0.4 * r * k), c + vec2(0., 0.1 * r * k)], pen);
        p.circle_filled(c + vec2(0., 0.46 * r * k), 0.95, ink);
    }
}
impl Panel {
    pub fn selection_outside(&self, path: &[Id]) -> bool {
        self.selected
            .and_then(|i| self.rows.get(i))
            .is_some_and(|f| !f.ids.starts_with(path))
    }
    pub fn indicator(&self, path: &[Id]) -> Option<(Severity, bool)> {
        let i = *self.markers.get(path)?.first()?;
        Some((self.rows[i].severity, self.rows[i].ids == path))
    }
    pub fn mark(
        &self,
        ui: &mut Ui,
        p: &Painter,
        path: &[Id],
        port: Option<Id>,
        at: Pos2,
        z: f32,
        count: bool,
        interactive: bool,
    ) -> Option<usize> {
        let rows = self.markers.get(path)?;
        let i = *rows.iter().find(|&&i| {
            port.is_none() || (self.rows[i].ids == path && self.rows[i].port == port)
        })?;
        let item = &self.rows[i];
        let radius = (6.5 * z).clamp(4., 12.);
        symbol(
            p,
            at,
            radius,
            item.severity,
            item.ids == path,
            ui.visuals().dark_mode,
        );
        if count && rows.len() > 1 && z > 0.7 {
            p.text(
                at - vec2(radius + 3., 0.),
                Align2::RIGHT_CENTER,
                rows.len().to_string(),
                FontId::monospace(12. * z),
                tint(item.severity, ui.visuals().dark_mode),
            );
        }
        if !interactive {
            return None;
        }
        let hit = ui.interact(
            Rect::from_center_size(at, Vec2::splat(radius * 2.5)),
            ui.id().with(("problem", path, port)),
            Sense::click(),
        );
        hit.on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(format!(
                "{}\\n{}\\nTrace · {}",
                item.instance_path, item.message, item.trace
            ))
            .clicked()
            .then_some(i)
    }
    fn read_log(&mut self, path: Option<std::path::PathBuf>) {
        use std::io::{Read, Seek, SeekFrom};
        let Some(mut f) = path.and_then(|s| std::fs::File::open(s).ok()) else {
            self.log.clear();
            self.log_stamp = None;
            return;
        };
        let stamp = f
            .metadata()
            .ok()
            .and_then(|m| Some((m.len(), m.modified().ok()?)));
        if stamp.is_some() && stamp == self.log_stamp {
            return;
        }
        self.log_stamp = stamp;
        let mut data = vec![];
        if let Some((len, _)) = stamp {
            let _ = f.seek(SeekFrom::Start(len.saturating_sub(131072)));
        }
        let _ = f.read_to_end(&mut data);
        self.log = String::from_utf8_lossy(&data).into_owned();
    }
}
impl Editor {
    pub(super) fn refresh_problems(&mut self, ctx: &Context) {
        if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::M)) {
            self.problems.open = if self.problems.open == Some(Tab::List) {
                None
            } else {
                Some(Tab::List)
            };
        }
        let incoming = std::mem::take(&mut self.import_messages);
        if !incoming.is_empty() {
            self.problems.last_failure =
                incoming.iter().find(|s| s.starts_with("Error ·")).cloned();
            self.problems.refresh = true;
        }
        if self.problems.ready && !self.problems.refresh {
            return;
        }
        if self.problems.ready && ctx.input(|i| i.pointer.primary_down()) {
            return;
        }
        let snapshot = self.parent.is_some().then(|| self.design_snapshot());
        let snap = snapshot.as_ref().unwrap_or(&self.project);
        let report = crate::diagnostics::design(snap);
        let mut rows = report.analysis;
        for (severity, list) in [(Error, report.errors), (Warning, report.incomplete)] {
            for issue in list {
                let mut ids = vec![];
                let mut sheet = snap;
                let mut source = None;
                let mut output = false;
                let mut port = None;
                let mut names = issue.instance_path.split('/').skip(1).peekable();
                while let Some(name) = names.next() {
                    let Some((&id, inst)) = sheet.instances.iter().find(|(_, i)| i.name == name)
                    else {
                        break;
                    };
                    source = inst.rtl_source.clone();
                    ids.push(id);
                    let Some(d) = sheet.definitions.get(&inst.definition) else {
                        break;
                    };
                    if names.peek().is_none() {
                        port = issue
                            .field
                            .rsplit_once("/ports/")
                            .and_then(|(_, i)| d.ports.get(i.parse::<usize>().ok()?))
                            .map(|p| p.id);
                        if let Some((_, suffix)) = issue.field.rsplit_once("/connections/") {
                            let mut parts = suffix.split('/');
                            if let Some(w) = parts
                                .next()
                                .and_then(|v| sheet.connections.get(v.parse::<usize>().ok()?))
                            {
                                let end = if parts.next() == Some("from") {
                                    w.from
                                } else {
                                    w.to
                                };
                                if end.instance == id {
                                    port = Some(end.port);
                                }
                            }
                        }
                        output = d.ports.iter().any(|p| Some(p.id) == port && p.output);
                    } else if let Some(child) = d
                        .rtl_type
                        .as_ref()
                        .and_then(|ty| sheet.modules.get(ty).or_else(|| snap.modules.get(ty)))
                    {
                        sheet = child;
                    } else {
                        break;
                    }
                }
                rows.push(Finding {
                    severity,
                    source,
                    code: issue.code,
                    instance_path: issue.instance_path,
                    message: issue.message,
                    trace: if severity == Error {
                        "Invalid connection or structure"
                    } else if output {
                        "No load"
                    } else if port.is_some() {
                        "No driver"
                    } else {
                        "See details"
                    },
                    ids,
                    port,
                });
            }
        }
        let panel = &mut self.problems;
        if let Some(msg) = &panel.last_failure {
            rows.push(Finding {
                severity: Error,
                source: None,
                code: "import_failed",
                instance_path: "Last RTL import".into(),
                message: msg.clone(),
                trace: "Not imported",
                ids: vec![],
                port: None,
            });
        }
        rows.sort_by_key(|r| r.severity);
        let had_errors = panel.counts[0];
        panel.counts = [0; 3];
        panel.markers.clear();
        for (i, r) in rows.iter().enumerate() {
            panel.counts[r.severity as usize] += 1;
            for n in 1..=r.ids.len() {
                panel
                    .markers
                    .entry(r.ids[..n].to_vec())
                    .or_default()
                    .push(i);
            }
        }
        if panel.counts[0] > had_errors || (!incoming.is_empty() && panel.last_failure.is_some()) {
            panel.open = Some(Tab::List);
            panel.level = None;
            panel.filter.clear();
            panel.local = false;
        }
        panel.selected = panel.selected.filter(|&i| {
            rows.get(i)
                .zip(panel.rows.get(i))
                .is_some_and(|(a, b)| a.ids == b.ids && a.message == b.message)
        });
        panel.rows = rows;
        panel.refresh = false;
        panel.ready = true;
    }
    pub(super) fn problem_status(&mut self, ui: &mut Ui) {
        for level in [Error, Warning, Info] {
            let n = self.problems.counts[level as usize];
            let (rect, hit) = ui.allocate_exact_size(
                vec2(25. + 8. * n.to_string().len() as f32, 22.),
                Sense::click(),
            );
            if hit.hovered() {
                ui.painter()
                    .rect_filled(rect, 3., ui.visuals().widgets.hovered.bg_fill);
            }
            symbol(
                ui.painter(),
                rect.left_center() + vec2(9., 0.),
                6.,
                level,
                true,
                ui.visuals().dark_mode,
            );
            ui.painter().text(
                rect.right_center() - vec2(3., 0.),
                Align2::RIGHT_CENTER,
                n.to_string(),
                FontId::monospace(13.),
                ui.visuals().text_color(),
            );
            if hit
                .on_hover_text(format!("{level:?} · Diagnostics (Ctrl+Shift+M)"))
                .clicked()
            {
                self.problems.open = Some(Tab::List);
                self.problems.level = Some(level);
                self.problems.local = false;
                self.problems.filter.clear();
            }
        }
        ui.separator();
    }
    pub(super) fn problem_details(&mut self, ui: &mut Ui) {
        let mut path = self.module_path();
        if let Some(id) = self.selected {
            path.push(id);
        }
        let p = &mut self.problems;
        let Some(i) = p
            .selected
            .or_else(|| p.markers.get(&path)?.first().copied())
        else {
            return;
        };
        let Some(r) = p.rows.get(i) else { return };
        ui.push_id("problem_detail", |ui| {
            ui.colored_label(
                tint(r.severity, ui.visuals().dark_mode),
                format!("{:?} · {}", r.severity, r.code),
            );
            ui.label(&r.instance_path);
            if let Some(source) = &r.source {
                ui.label(format!("RTL · {source}"));
            }
            ui.label(&r.message);
            ui.label(format!("Trace · {}", r.trace));
            ui.horizontal_wrapped(|ui| {
                if ui.button("Show in Diagnostics").clicked() {
                    p.open = Some(Tab::List);
                    p.filter = r.instance_path.clone();
                    p.level = None;
                    p.local = false;
                }
                if ui.button("Copy").clicked() {
                    ui.ctx()
                        .copy_text(format!("{} · {}", r.instance_path, r.message));
                }
                if p.selected.is_some() && ui.button("Dismiss").clicked() {
                    p.selected = None;
                }
            });
            ui.separator();
        });
    }
}

impl Editor {
    pub(super) fn problem_panel(&mut self, ctx: &Context) {
        let Some(tab) = self.problems.open else {
            return;
        };
        let mut jump = None;
        TopBottomPanel::bottom("diagnostics")
            .resizable(true)
            .default_height(206.)
            .min_height(96.)
            .max_height((ctx.available_rect().height() * 0.6).max(96.))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    for (t, name) in [
                        (Tab::List, "Diagnostics"),
                        (Tab::Follow, "Follow-ups"),
                        (Tab::Output, "Output"),
                    ] {
                        if ui.selectable_label(tab == t, name).clicked() {
                            self.problems.open = Some(t);
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("×").clicked() {
                            self.problems.open = None;
                        }
                    });
                });
                ui.separator();
                match tab {
                    Tab::Follow => {
                        let p = &mut self.problems;
                        let blocked = p.rows.iter().filter(|r| r.trace == "Blocked").count();
                        if blocked > 0 {
                            if ui
                                .button(format!("Review blocked Trace paths ({blocked})"))
                                .clicked()
                            {
                                p.open = Some(Tab::List);
                                p.local = false;
                                p.level = None;
                                p.filter = "Blocked".into();
                            }
                            ui.separator();
                        }
                        self.inbox_content(ui);
                    }
                    Tab::Output => {
                        self.problems.read_log(self.root().log.path());
                        ui.small("Session log · latest 128 KiB");
                        ScrollArea::both().stick_to_bottom(true).show(ui, |ui| {
                            ui.monospace(&self.problems.log);
                        });
                        ctx.request_repaint_after(std::time::Duration::from_secs(1));
                    }
                    Tab::List => {
                        let here = self.module_path();
                        let p = &mut self.problems;
                        ui.horizontal_wrapped(|ui| {
                            ui.add(
                                TextEdit::singleline(&mut p.filter)
                                    .hint_text("Filter diagnostics…")
                                    .desired_width(205.),
                            );
                            for (choice, text) in [
                                (None, "All"),
                                (Some(Error), "Errors"),
                                (Some(Warning), "Warnings"),
                                (Some(Info), "Info"),
                            ] {
                                ui.selectable_value(&mut p.level, choice, text);
                            }
                            ui.checkbox(&mut p.local, "Current hierarchy");
                            if ui.button("Refresh").clicked() {
                                p.refresh = true;
                            }
                        });
                        if self.trace_view.open || self.registers.open {
                            if let Some(r) = p.selected.and_then(|i| p.rows.get(i)) {
                                ui.add(
                                    Label::new(format!(
                                        "{} · {} · {}",
                                        r.instance_path, r.trace, r.message
                                    ))
                                    .truncate(),
                                )
                                .on_hover_text(&r.message);
                            }
                        }
                        let mut groups = BTreeMap::new();
                        let query = p.filter.to_lowercase();
                        for (i, r) in p.rows.iter().enumerate() {
                            if p.local && !r.ids.starts_with(&here)
                                || p.level.is_some_and(|l| r.severity != l)
                            {
                                continue;
                            }
                            if !query.is_empty()
                                && !r
                                    .source
                                    .as_deref()
                                    .is_some_and(|s| s.to_lowercase().contains(&query))
                                && ![r.instance_path.as_str(), r.code, &r.message, r.trace]
                                    .iter()
                                    .any(|s| s.to_lowercase().contains(&query))
                            {
                                continue;
                            }
                            groups
                                .entry((r.severity, r.code, &r.message))
                                .or_insert_with(Vec::new)
                                .push(i);
                        }
                        let mut visible = vec![];
                        for (_, indices) in groups {
                            let head = indices[0];
                            let count = indices.len();
                            if count > 1 {
                                visible.push((head, count));
                                if !p.expanded.contains(&p.rows[head].message) {
                                    continue;
                                }
                            }
                            visible.extend(indices.into_iter().map(|i| (i, 1)));
                        }
                        if visible.is_empty() {
                            ui.weak("No matching diagnostics");
                        }
                        ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show_rows(ui, 23., visible.len(), |ui, range| {
                                for &(i, count) in &visible[range] {
                                    let row = &p.rows[i];
                                    let (r, res) = ui.allocate_exact_size(
                                        vec2(ui.available_width(), 23.),
                                        Sense::click(),
                                    );
                                    if res.hovered() || p.selected == Some(i) {
                                        ui.painter().rect_filled(
                                            r,
                                            3.,
                                            ui.visuals().widgets.hovered.bg_fill,
                                        );
                                    }
                                    symbol(
                                        ui.painter(),
                                        r.left_center() + vec2(10., 0.),
                                        6.,
                                        row.severity,
                                        true,
                                        ui.visuals().dark_mode,
                                    );
                                    let path = if count > 1 {
                                        format!(
                                            "{} {count} occurrences",
                                            if p.expanded.contains(&row.message) {
                                                "▼"
                                            } else {
                                                "▶"
                                            }
                                        )
                                    } else {
                                        row.instance_path.clone()
                                    };
                                    let split = (r.width() * 0.32).min(375.);
                                    let last =
                                        if r.width() > 770. && count == 1 && row.source.is_some() {
                                            r.width() - 180.
                                        } else {
                                            r.width()
                                        };
                                    for (x, end, text) in [
                                        (24., split, path.as_str()),
                                        (
                                            split + 7.,
                                            last,
                                            row.message.lines().next().unwrap_or(""),
                                        ),
                                        (last + 6., r.width(), row.source.as_deref().unwrap_or("")),
                                    ] {
                                        if end <= x {
                                            continue;
                                        }
                                        let clip = Rect::from_min_max(
                                            r.min + vec2(x, 0.),
                                            pos2(r.left() + end, r.bottom()),
                                        );
                                        ui.painter()
                                            .with_clip_rect(clip.intersect(ui.clip_rect()))
                                            .text(
                                                clip.left_center(),
                                                Align2::LEFT_CENTER,
                                                text,
                                                FontId::monospace(14.),
                                                ui.visuals().text_color(),
                                            );
                                    }
                                    let res = res
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .on_hover_text(format!(
                                            "{:?} · {}\n{}\n{}\nTrace · {}",
                                            row.severity,
                                            row.code,
                                            row.instance_path,
                                            row.message,
                                            row.trace
                                        ));
                                    res.context_menu(|ui| {
                                        for (title, text) in [
                                            ("Copy path", &row.instance_path),
                                            ("Copy message", &row.message),
                                        ] {
                                            if ui.button(title).clicked() {
                                                ctx.copy_text(text.clone());
                                                ui.close_menu();
                                            }
                                        }
                                    });
                                    if res.clicked() {
                                        if count > 1 {
                                            if !p.expanded.remove(&row.message) {
                                                p.expanded.insert(row.message.clone());
                                            }
                                        } else {
                                            p.selected = Some(i);
                                            self.properties = true;
                                            if res.double_clicked() {
                                                jump = Some((row.instance_path.clone(), row.port));
                                            }
                                        }
                                    }
                                }
                            });
                    }
                }
            });
        if let Some((path, port)) = jump {
            self.locate_diagnostic(&path);
            if let (Some(instance), Some(port)) = (self.selected, port) {
                self.focus_port = Some(End { instance, port });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn panel_reopens_on_error_and_renders_all_tabs() {
        let mut p = Project::empty();
        let m = p.place(Kind::Module, [200., 100.]);
        let def = p.instances[&m].definition;
        let input = p.add_port(m, false);
        let d = p.definitions.get_mut(&def).unwrap();
        d.trace_blocked = true;
        d.rtl_type = Some("broken".into());
        p.import_diagnostics
            .push("Black box broken: child.v:7 conflicting assignments".into());
        let mut e = Editor::with_project(p);
        let ctx = Context::default();
        e.refresh_problems(&ctx);
        assert!(e.problems.open == Some(Tab::List));
        assert_eq!(e.problems.indicator(&[m]), Some((Error, true)));
        assert!(e.problems.rows.iter().any(|r| r.port == Some(input)));
        assert!(e.problems.rows[0].message.contains("child.v:7"));
        for tab in [Tab::List, Tab::Follow, Tab::Output] {
            e.problems.open = Some(tab);
            e.selected = Some(m);
            let raw = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200., 800.))),
                ..Default::default()
            };
            let out = ctx.run(raw, |ctx| {
                TopBottomPanel::bottom("status").show(ctx, |ui| e.problem_status(ui));
                e.problem_panel(ctx);
                e.inspector(ctx);
                CentralPanel::default().show(ctx, |ui| e.canvas(ui));
            });
            assert!(!out.shapes.is_empty());
        }
        e.project.definitions.get_mut(&def).unwrap().trace_blocked = false;
        e.project.import_diagnostics.clear();
        e.problems.refresh = true;
        e.refresh_problems(&ctx);
        assert_eq!(e.problems.counts[0], 0);
        let a = e.project.place(Kind::Module, [0., 0.]);
        let src = End {
            instance: a,
            port: e.project.add_port(a, true),
        };
        let dst = End {
            instance: m,
            port: input,
        };
        e.project.connect(src, dst).unwrap();
        let width = e.project.connections[0].width;
        e.project.connections[0].width = 0;
        e.problems.refresh = true;
        e.refresh_problems(&ctx);
        assert!(e
            .problems
            .rows
            .iter()
            .any(|r| r.code == "wire_width" && r.port == Some(input)));
        e.project.connections[0].width = width;
        e.problems.refresh = true;
        e.refresh_problems(&ctx);
        assert!(!e.problems.rows.iter().any(|r| r.port == Some(input)));
    }
}
