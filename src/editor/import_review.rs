use super::*;
use crate::{
    rdl,
    rtl_changes::{self, Plan},
};
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct State {
    pub pending_source: Option<PathBuf>,
    pub source: String,
    pub imported: Option<Box<Project>>,
    preview: Option<Preview>,
    list: rtl_compare::List,
    attached: bool,
}
impl State {
    pub(super) fn preview_open(&self) -> bool {
        self.preview.is_some()
    }
}
struct Preview {
    changes: rdl_compare::Changes,
    plan: Plan,
    base: Project,
}

fn item_text(i: &rdl::Item) -> String {
    let mut parts = vec![i.detail()];
    for (key, value) in [
        ("name", &i.name),
        ("title", &i.doc_desc_title),
        ("remark", &i.doc_remark),
        ("internal", &i.doc_internal_only),
        ("reset", &i.reset),
        ("description", &i.description),
    ] {
        if let Some(value) = value {
            parts.push(format!("{key} {value}"));
        }
    }
    parts.join(" · ")
}
pub(super) fn rdl_plan(
    p: &Project,
    file: PathBuf,
    rows: Vec<rdl::Item>,
) -> Result<Option<(Plan, rdl_compare::Changes)>, String> {
    let old = p.rdl.sources.iter().find(|s| s.file == file);
    let mut next = p.clone();
    next.rdl.update(file.clone(), rows)?;
    if next.rdl == p.rdl {
        return Ok(None);
    }
    let new = next.rdl.sources.iter().find(|s| s.file == file).unwrap();
    let keys = old
        .into_iter()
        .flat_map(|s| s.items.keys())
        .chain(new.items.keys())
        .collect::<BTreeSet<_>>();
    let mut impacts = vec![];
    let mut changes = rdl_compare::Changes::new(file.clone());
    for id in keys {
        let a = old.and_then(|s| s.items.get(id));
        let b = new.items.get(id);
        if a == b {
            continue;
        }
        changes.push(*id, a, b);
        let item = a.or(b).unwrap();
        impacts.push(format!(
            "{}  ·  {} → {}",
            item.label(),
            a.map_or_else(|| "absent".into(), item_text),
            b.map_or_else(|| "removed".into(), item_text)
        ));
    }
    let notes = crate::followup::mark_changes(p, &mut next);
    Ok(Some((
        Plan {
            subject: file.display().to_string(),
            project: next,
            impacts,
            notes,
        },
        changes,
    )))
}

impl Editor {
    pub(super) fn remember_import_path(&mut self, path: &std::path::Path) {
        let root = self.root();
        let dir = root
            .review_source
            .as_ref()
            .and_then(|s| s.directory.as_ref())
            .or(root.directory.as_ref());
        self.import_review.pending_source =
            Some(dir.map_or_else(|| path.to_owned(), |d| rdl::source_path(d, path)));
    }
    pub(super) fn comparison_target(&self) -> &Self {
        if self.import_review.attached {
            self
        } else {
            self.review_source.as_deref().unwrap_or(self)
        }
    }
    pub(super) fn reviewing_source(&self) -> bool {
        !self.import_review.attached && self.review_source.is_some()
    }
    fn change_target(&mut self) -> &mut Self {
        if self.reviewing_source() {
            self.review_source.as_deref_mut().unwrap()
        } else {
            self
        }
    }
    pub(super) fn receive_rtl(
        &mut self,
        mut project: Project,
        path: PathBuf,
        top: String,
        warnings: Vec<String>,
    ) {
        self.rtl = None;
        self.return_to_root();
        if self.directory.is_none()
            && self
                .review_source
                .as_ref()
                .is_some_and(|s| s.directory.is_some())
        {
            if !self.leave_rtl_review() {
                return;
            }
        }
        let source = serde_json::to_string(&(path, top)).unwrap();
        if self.directory.is_some() {
            // Retain import-only warnings in the comparison, separate from project diagnostics.
            if !warnings.is_empty() && project.import_diagnostics != warnings {
                let known = project
                    .import_diagnostics
                    .iter()
                    .cloned()
                    .collect::<BTreeSet<_>>();
                project
                    .import_diagnostics
                    .extend(warnings.into_iter().filter(|s| !known.contains(s)));
            }
            self.import_review = State {
                source,
                attached: true,
                imported: Some(Box::new(project)),
                ..Default::default()
            };
            self.message.clear();
            self.open_comparison();
        } else if self.begin_review(project) {
            self.import_review.source = source;
            self.import_messages = warnings;
            let summary = crate::rtl::ImportSummary::new(&self.project);
            if summary.trace_blocked > 0 {
                self.message = format!("Imported with restrictions · {summary}");
            }
        }
    }
    pub(super) fn leave_rtl_review(&mut self) -> bool {
        self.return_to_root();
        if self.review_source.is_none() || !self.discard() {
            return false;
        }
        *self = *self.review_source.take().unwrap();
        true
    }
    pub(super) fn open_comparison(&mut self) {
        self.return_to_root();
        if self
            .review_source
            .as_ref()
            .is_some_and(|s| s.directory.is_some() && s.import_review.imported.is_some())
            && self.directory.is_none()
            && !self.leave_rtl_review()
        {
            return;
        }
        if self.import_review.imported.is_none() {
            return;
        }
        self.compare_open = true;
        self.import_review.list = Default::default();
        self.refresh_comparison();
    }
    pub(super) fn refresh_comparison(&mut self) {
        let Some(incoming) = self.import_review.imported.as_deref() else {
            return;
        };
        let source = self.comparison_target();
        self.changes = rtl_changes::compare(&source.project, incoming, &self.import_review.source);
        self.import_review.list.focus = None;
        self.import_review.list.summary = crate::rtl::ImportSummary::new(incoming);
        self.log
            .info("MERGE", format!("{} changes", self.changes.len()));
        for change in &self.changes {
            self.log.info(
                "MERGE",
                format!(
                    "{} · {}",
                    change.status(),
                    change.label().replace('\0', "ID ")
                ),
            );
        }
    }
    fn commit_import(&mut self, p: Project) {
        self.trace_view.stale = true;
        self.problems.refresh = true;
        self.note_view = None;
        self.first = None;
        self.navigation = Some(Navigate::Fit);
        self.project = p;
        self.history.dragging = false;
        self.history.record(&self.project, false);
        self.dirty = self.project != self.history.saved;
        self.index.sync(&self.project.connections);
        self.selected = self
            .selected
            .filter(|id| self.project.instances.contains_key(id));
        self.line = None;
        self.focus_port = None;
    }
    pub(super) fn stage_rdl(&mut self, (plan, changes): (Plan, rdl_compare::Changes)) {
        self.import_review.preview = Some(Preview {
            changes,
            plan,
            base: self.project.clone(),
        });
    }

    fn commit_plan(&mut self, plan: Plan) {
        self.log.info(
            "MERGE",
            format!(
                "Applied {} · {} impacted notes",
                plan.subject,
                plan.notes.len()
            ),
        );
        for impact in &plan.impacts {
            self.log.info("MERGE", impact);
        }
        self.commit_import(plan.project);
    }

    pub(super) fn review_comparison(&mut self, ctx: &Context) {
        if !self.compare_open || self.import_review.preview.is_some() {
            return;
        }
        let Some(incoming) = self.import_review.imported.as_deref() else {
            return;
        };
        let source = self.comparison_target();
        let title = source.project.name.clone();
        let saved = source.directory.is_some();
        let dirty = source.has_changes();
        let command = self.import_review.list.show(
            ctx,
            &title,
            incoming,
            &self.import_review.source,
            &mut self.changes,
            &self.message,
            dirty,
            saved,
            self.review_source.is_none(),
        );
        match command {
            rtl_compare::Command::Close => self.compare_open = false,
            rtl_compare::Command::Save => self.save(),
            rtl_compare::Command::View => {
                self.compare_open = false;
                let key = self.import_review.source.clone();
                let p = incoming.clone();
                if self.begin_review(p) {
                    self.import_review.source = key;
                }
            }
            rtl_compare::Command::Choose(keep, matching) => self.prepare_selection(keep, matching),
            rtl_compare::Command::None => {}
        }
    }
    fn prepare_selection(&mut self, keep: bool, matching: bool) {
        let Some(incoming) = self.import_review.imported.as_deref() else {
            return;
        };
        let source = self.comparison_target();
        let selected = self
            .changes
            .iter()
            .filter(|c| !matching && c.selected && !c.ambiguous)
            .collect::<Vec<_>>();
        if !matching && selected.is_empty() {
            return;
        }
        match rtl_changes::prepare(
            &source.project,
            incoming,
            &self.import_review.source,
            &selected,
            keep || matching,
        ) {
            Ok(plan) if keep || matching => {
                self.change_target().commit_import(plan.project);
                self.refresh_comparison();
                self.message = if matching {
                    "Matching values recorded · Save to keep this comparison baseline"
                } else {
                    "Project values kept · Save to remember this decision"
                }
                .into();
            }
            Ok(plan) => {
                let count = selected.len();
                let notes = plan.notes.len();
                self.change_target().commit_plan(plan);
                self.refresh_comparison();
                self.message = format!(
                    "Applied {count} · Affected notes {notes} · Ctrl+Z to undo · Ctrl+S to save"
                );
            }
            Err(e) => {
                self.log.error("MERGE", &e);
                self.message = e;
            }
        }
    }
    pub(super) fn import_preview(&mut self, ctx: &Context) {
        let Some(preview) = &mut self.import_review.preview else {
            return;
        };
        let response = Modal::new("import_impact_preview".into()).show(ctx, |ui| {
            preview.changes.show(ui, &preview.base, &preview.plan)
        });
        let (apply, cancel) = response.inner;
        if apply {
            self.apply_preview();
        } else if cancel || response.should_close() {
            self.log.info("MERGE", "Cancelled");
            self.import_review.preview = None;
        }
    }
    fn apply_preview(&mut self) {
        let Some(preview) = self.import_review.preview.take() else {
            return;
        };
        if self.project == preview.base {
            self.commit_plan(preview.plan);
            self.message = "Register map updated · Save to keep changes".into();
        } else {
            self.message = "Project changed since preview. Compare again before applying.".into();
        }
    }
    pub(super) fn inbox_content(&mut self, ui: &mut Ui) {
        let mut jump = None;
        let links = self.note_links(None);
        if links.is_empty() {
            ui.label("No notes need attention");
        }
        ScrollArea::vertical().max_height(420.).show(ui, |ui| {
            for link in links {
                let missing = link.reasons.iter().any(|i| i.current.is_none());
                ui.strong(if missing {
                    "Reconnect reference"
                } else {
                    "Check note"
                });
                ui.label(&link.path);
                ui.label(if link.title.is_empty() {
                    format!("Note {}", link.index + 1)
                } else {
                    link.title.clone()
                });
                ui.label(&link.body);
                for i in &link.reasons {
                    ui.label(format!(
                        "{}: {} → {}",
                        i.label,
                        i.previous,
                        i.current.as_deref().unwrap_or("removed")
                    ));
                }
                ui.horizontal(|ui| {
                    if ui.button("Open note").clicked() {
                        jump = Some((link.clone(), false));
                    }
                    if !missing && ui.button("Mark reviewed").clicked() {
                        jump = Some((link.clone(), true));
                    }
                });
                ui.separator();
            }
        });
        if let Some((link, done)) = jump {
            if !done {
                self.problems.open = None;
            }
            if done {
                let mut here = self.module_path();
                while !link.module.starts_with(&here) {
                    self.leave_module();
                    here.pop();
                }
                let mut tree = &mut self.project.notes;
                for id in link.module.into_iter().skip(here.len()) {
                    let Some(n) = tree.get_mut(&id) else { return };
                    tree = &mut n.children;
                }
                if let Some(n) = tree.get_mut(&link.owner) {
                    let entries = if link.kind == note_view::NoteKind::Function {
                        &mut n.functions
                    } else {
                        &mut n.checks
                    };
                    if let Some(e) = entries.get_mut(link.index) {
                        e.followups.clear();
                        self.history.dragging = false;
                        self.history.record(&self.project, false);
                        self.dirty = self.project != self.history.saved;
                    }
                }
            } else {
                self.open_register_note(link);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        model::Kind,
        notes::{Part, Target},
    };
    #[test]
    fn map_preview_note_tasks_history_reload_and_repair() {
        let mut p = Project::empty();
        let owner = p.place(Kind::Module, [0., 0.]);
        let file = PathBuf::from("rdl/sample.rdl");
        let rows:Vec<rdl::Item>=serde_json::from_str(r#"[{"path":"top.ctrl.a","kind":"Field","address":0,"msb":7,"lsb":7,"access":"rw"},{"path":"top.ctrl.b","kind":"Field","address":1,"msb":0,"lsb":0,"access":"rw"}]"#).unwrap();
        p.rdl.update(file.clone(), rows.clone()).unwrap();
        let refs: Vec<_> = p.rdl.sources[0]
            .items
            .iter()
            .map(|(&id, i)| Part::Reference {
                target: Target::Rdl(id),
                label: i.label(),
            })
            .collect();
        p.notes
            .entry(owner)
            .or_default()
            .checks
            .push(refs.clone().into());
        let mut editor = Editor::with_project(p.clone());
        let mut changed = vec![rows[0].clone()];
        changed[0].msb = Some(6);
        changed[0].lsb = Some(6);
        let (plan, changes) = rdl_plan(&p, file.clone(), changed.clone())
            .unwrap()
            .unwrap();
        assert_eq!(plan.notes.len(), 1);
        assert_eq!(plan.impacts.len(), 2);
        assert!(editor.project == p);
        editor.stage_rdl((plan, changes));
        editor.apply_preview();
        let issues = &editor.project.notes[&owner].checks[0].followups;
        assert_eq!(issues.len(), 2);
        assert!(issues.iter().any(|i| i.current.is_none()));
        assert_eq!(editor.note_links(None).len(), 1);
        editor.history_step(false);
        assert!(editor.project == p);
        assert!(editor.note_links(None).is_empty());
        editor.history_step(true);
        assert_eq!(editor.note_links(None).len(), 1);
        let dir = tempfile::tempdir().unwrap();
        editor.project.save(dir.path()).unwrap();
        let mut loaded = Project::load(dir.path()).unwrap();
        assert!(loaded == editor.project);
        assert!(rdl_plan(&loaded, file, changed).unwrap().is_none());
        let n = loaded.notes.get_mut(&owner).unwrap();
        n.checks[0].body.truncate(1);
        n.checks[0].prune_followups();
        assert_eq!(n.checks[0].followups.len(), 1);
        assert!(n.checks[0].followups[0].current.is_some());
    }
    #[test]
    fn uart_review_undo_targets_original_and_rdl_preview_finds_the_named_note() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/uart16550");
        let p = crate::project_files::load(&dir).unwrap();
        let map = &p.rdl.sources[0];
        let mut rows = map.items.values().cloned().collect::<Vec<_>>();
        rows.iter_mut()
            .find(|i| i.path == "uart16550.lcr.dlab")
            .unwrap()
            .access = Some("r".into());
        let (plan, _) = rdl_plan(&p, map.file.clone(), rows).unwrap().unwrap();
        assert!(plan.notes.iter().any(|l| l.contains("분주기 프로그래밍")));
        assert!(plan.notes.iter().all(|l| l.contains("regs")));
        let mut review = p.clone();
        let owner = *p
            .instances
            .iter()
            .find(|(_, i)| i.name == "regs")
            .unwrap()
            .0;
        let d = review
            .definitions
            .get_mut(&p.instances[&owner].definition)
            .unwrap();
        d.ports
            .iter_mut()
            .find(|q| q.name == "int_o")
            .unwrap()
            .width = 2;
        let mut e = Editor::with_project(p.clone());
        assert!(e.begin_review(review));
        e.compare_open = true;
        e.refresh_comparison();
        assert_eq!(e.changes.len(), 1);
        let source = e.review_source.as_mut().unwrap();
        let plan =
            rtl_changes::prepare(&source.project, &e.project, "", &[&e.changes[0]], true).unwrap();
        source.commit_import(plan.project);
        e.refresh_comparison();
        assert!(e.changes[0].reviewed);
        e.history_step(false);
        assert!(!e.changes[0].reviewed);
        assert!(e.review_source.as_ref().unwrap().project == p);
        e.history_step(true);
        assert!(e.changes[0].reviewed);
    }

    #[test]
    #[ignore = "requires RTL engines"]
    fn rtl_file_in_existing_empty_project_roundtrips() {
        let dir = tempfile::tempdir().unwrap();
        crate::project_files::create(dir.path(), &Project::empty()).unwrap();
        let file = dir.path().join("rtl/top.sv");
        std::fs::write(&file, "module top(input a,output y);assign y=~a;endmodule").unwrap();
        let mut e = Editor::with_project(Project::empty());
        for pass in 0..2 {
            e.open_disk(dir.path().to_owned()).unwrap();
            let (p, warnings) = crate::rtl::TopImport::open(&file)
                .unwrap()
                .design("top")
                .unwrap();
            e.receive_rtl(p, "rtl/top.sv".into(), "top".into(), warnings);
            assert!(e.compare_open);
            if pass == 0 {
                assert!(!e.changes.is_empty());
                for c in &mut e.changes {
                    c.selected = true;
                }
                e.prepare_selection(false, false);
                assert!(!e.import_review.preview_open(), "{}", e.message);
                assert!(!e.project.connections.is_empty());
                e.save();
                assert!(!e.has_changes(), "{}", e.message);
            }
            assert!(
                e.changes.is_empty(),
                "{:?}",
                e.changes.iter().map(|c| c.label()).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn attached_rtl_review_saves_only_applied_changes_and_remembers_kept_values() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = Project::empty();
        let id = p.place(Kind::Module, [0.; 2]);
        p.add_port(id, false);
        let def = p.instances[&id].definition;
        p.definitions.get_mut(&def).unwrap().ports[0].width = 1;
        crate::project_files::create(dir.path(), &p).unwrap();
        let mut e = Editor::with_project(Project::empty());
        e.open_disk(dir.path().to_owned()).unwrap();
        let mut rtl = p.clone();
        rtl.definitions.get_mut(&def).unwrap().ports[0].width = 8;
        let import =
            |e: &mut Editor| e.receive_rtl(rtl.clone(), "rtl/top.sv".into(), "top".into(), vec![]);
        import(&mut e);
        assert!(e.compare_open && e.review_source.is_none());
        assert_eq!(e.changes.len(), 1);
        let ctx = Context::default();
        let render = |e: &mut Editor| {
            for _ in 0..3 {
                let _ = ctx.run(
                    eframe::egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000., 720.))),
                        ..Default::default()
                    },
                    |ctx| e.review_comparison(ctx),
                );
            }
        };
        render(&mut e);
        e.changes[0].selected = true;
        e.save();
        let saved = || crate::project_files::load(dir.path()).unwrap();
        assert!(saved() == p);
        e.prepare_selection(true, false);
        assert!(e.changes[0].reviewed);
        e.save();
        e.open_disk(dir.path().to_owned()).unwrap();
        import(&mut e);
        assert!(e.changes[0].reviewed);
        e.changes[0].selected = true;
        e.prepare_selection(false, false);
        assert!(!e.import_review.preview_open(), "{}", e.message);
        assert!(e.changes.is_empty());
        render(&mut e);
        e.history_step(false);
        assert_eq!(e.changes.len(), 1);
        e.history_step(true);
        assert!(e.changes.is_empty());
        assert_eq!(saved().definitions[&def].ports[0].width, 1);
        e.save();
        assert_eq!(saved().definitions[&def].ports[0].width, 8);
    }
}
