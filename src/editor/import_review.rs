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
    show_reviewed: bool,
}
impl State {
    pub(super) fn preview_open(&self) -> bool { self.preview.is_some() }
}
struct Preview {
    plan: Plan,
    base: Project,
    original: bool,
}

fn item_text(i: &rdl::Item) -> String {
    let mut parts = vec![i.detail()];
    for (key, value) in [("name", &i.name), ("title", &i.doc_desc_title), ("remark", &i.doc_remark),
        ("internal", &i.doc_internal_only), ("reset", &i.reset), ("description", &i.description)] {
        if let Some(value) = value { parts.push(format!("{key} {value}")); }
    }
    parts.join(" · ")
}
pub(super) fn rdl_plan(
    p: &Project,
    file: PathBuf,
    rows: Vec<rdl::Item>,
) -> Result<Option<Plan>, String> {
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
    for id in keys {
        let a = old.and_then(|s| s.items.get(id));
        let b = new.items.get(id);
        if a == b {
            continue;
        }
        let item = a.or(b).unwrap();
        impacts.push(format!(
            "{}  ·  {} → {}",
            item.label(),
            a.map_or_else(|| "absent".into(), item_text),
            b.map_or_else(|| "removed".into(), item_text)
        ));
    }
    let notes = crate::followup::mark_changes(p, &mut next);
    Ok(Some(Plan {
        subject: file.display().to_string(),
        project: next,
        impacts,
        notes,
    }))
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
    pub(super) fn refresh_comparison(&mut self) {
        if let Some(source) = &self.review_source {
            self.changes = rtl_changes::compare(
                &source.project,
                self.import_review
                    .imported
                    .as_deref()
                    .unwrap_or(&self.project),
                &self.import_review.source,
            );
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
    }
    fn commit_import(&mut self, p: Project) {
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
    pub(super) fn stage_plan(&mut self, plan: Plan, original: bool) {
        let base = if original {
            self.review_source.as_ref().unwrap().project.clone()
        } else {
            self.project.clone()
        };
        self.import_review.preview = Some(Preview {
            plan,
            base,
            original,
        });
    }
    pub(super) fn review_comparison(&mut self, ctx: &Context) {
        if !self.compare_open || self.import_review.preview.is_some() {
            return;
        }
        let Some(source) = &self.review_source else {
            return;
        };
        let mut open = true;
        let mut decision = None;
        Window::new("Compare with original project").open(&mut open).default_width(760.).show(ctx,|ui|{
            ui.label(format!("{}   /   {}",source.project.name,self.project.name));
            if let Ok((path,module))=serde_json::from_str::<(PathBuf,String)>(&self.import_review.source){ui.weak(format!("{} · {module}",path.display()));}
            ui.horizontal_wrapped(|ui|{
                ui.checkbox(&mut self.import_review.show_reviewed,"Include reviewed");
                if ui.button("Select visible").clicked(){for c in &mut self.changes{c.selected=!c.ambiguous && (self.import_review.show_reviewed || !c.reviewed);}}
                if ui.button("Clear").clicked(){for c in &mut self.changes{c.selected=false}}
            });
            let show=self.import_review.show_reviewed;
            let visible=self.changes.iter_mut().filter(|c|show||!c.reviewed).collect::<Vec<_>>();
            if visible.is_empty(){ui.label("No pending differences");}
            let mut visible=visible;
            ScrollArea::vertical().max_height(360.).show_rows(ui,44.,visible.len(),|ui,range|{
                for c in &mut visible[range]{ui.vertical(|ui|{
                    let label=format!("{}  ·  {}",c.status(),c.label());ui.add_enabled(!c.ambiguous,Checkbox::new(&mut c.selected,label));
                    ui.label(c.values());
                });}
            });
            ui.separator();
            let n=self.changes.iter().filter(|c|c.selected && (show||!c.reviewed)).count();
            ui.horizontal_wrapped(|ui|{
                if ui.add_enabled(n>0,Button::new(format!("Preview RTL changes ({n})"))).clicked(){decision=Some((false,false))}
                if ui.add_enabled(n>0,Button::new("Keep project")).clicked(){decision=Some((true,false))}
                if ui.button("Record matching items").on_hover_text("Save a common baseline for equal items. Unreviewed differences stay pending.").clicked(){decision=Some((false,true))}
                if ui.button("Decide later").clicked(){self.compare_open=false;}
            });
            ui.label(&self.message);
        });
        self.compare_open &= open;
        if let Some((keep, common_only)) = decision {
            let selected = self
                .changes
                .iter()
                .filter(|c| {
                    !common_only && c.selected && (self.import_review.show_reviewed || !c.reviewed)
                })
                .collect::<Vec<_>>();
            match rtl_changes::prepare(
                &source.project,
                self.import_review
                    .imported
                    .as_deref()
                    .unwrap_or(&self.project),
                &self.import_review.source,
                &selected,
                keep,
            ) {
                Ok(plan) if keep || common_only => {
                    self.review_source
                        .as_mut()
                        .unwrap()
                        .commit_import(plan.project);
                    self.refresh_comparison();
                    self.message = "Review decision recorded in the original project".into();
                }
                Ok(plan) => self.stage_plan(plan, true),
                Err(e) => {
                    self.log.error("MERGE", &e);
                    self.message = e
                }
            }
        }
    }
    pub(super) fn import_preview(&mut self, ctx: &Context) {
        let Some(preview) = &self.import_review.preview else {
            return;
        };
        let mut apply = false;
        let mut cancel = false;
        let response = Modal::new("import_impact_preview".into()).show(ctx, |ui| {
            ui.set_max_width(760.);
            ui.heading(if preview.original {
                "Apply RTL changes"
            } else {
                "Update register map"
            });
            ui.label(&preview.plan.subject);
            ui.label(format!("{} affected notes", preview.plan.notes.len()));
            ScrollArea::vertical()
                .id_salt("import_impacts")
                .max_height(380.)
                .show(ui, |ui| {
                    for name in &preview.plan.notes {
                        ui.strong(name);
                    }
                    for change in &preview.plan.impacts {
                        ui.label(change);
                    }
                });
            ui.horizontal(|ui| {
                apply = ui.button("Apply").clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        if apply {
            let preview = self.import_review.preview.take().unwrap();
            let dest = if preview.original {
                self.review_source.as_deref_mut().unwrap()
            } else {
                &mut *self
            };
            if dest.project == preview.base {
                dest.log.info(
                    "MERGE",
                    format!(
                        "Applied {} · {} impacted notes",
                        preview.plan.subject,
                        preview.plan.notes.len()
                    ),
                );
                for impact in &preview.plan.impacts {
                    dest.log.info("MERGE", impact);
                }
                dest.commit_import(preview.plan.project);
                self.message = if preview.original {
                    "Changes applied · Return to original project to view follow-ups and save"
                } else {
                    "Register map updated · Save to keep changes"
                }
                .into();
            } else {
                self.message =
                    "Project changed since preview. Compare again before applying.".into();
            }
            if preview.original {
                self.refresh_comparison();
            }
        } else if cancel || response.should_close() {
            self.log.info("MERGE", "Cancelled");
            self.import_review.preview = None;
        }
    }
    pub(super) fn inbox_window(&mut self, ctx: &Context) {
        if !self.inbox_open {
            return;
        }
        let mut open = true;
        let mut jump = None;
        Window::new("Follow-ups")
            .open(&mut open)
            .default_width(520.)
            .show(ctx, |ui| {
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
            });
        self.inbox_open = open;
        if let Some((link, done)) = jump {
            self.inbox_open = done;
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
        let plan = rdl_plan(&p, file.clone(), changed.clone())
            .unwrap()
            .unwrap();
        assert_eq!(plan.notes.len(), 1);
        assert_eq!(plan.impacts.len(), 2);
        assert!(editor.project == p);
        editor.commit_import(plan.project);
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
        let plan = rdl_plan(&p, map.file.clone(), rows).unwrap().unwrap();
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
}
