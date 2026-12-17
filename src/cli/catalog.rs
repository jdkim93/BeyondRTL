use super::*;
use crate::{hsr::Related, notes::NoteTree, rdl};
use std::path::PathBuf;

fn child(base: &[Id], id: Id) -> Path {
    let mut v = base.to_vec();
    v.push(id);
    v
}
fn local(p: &Project, base: &[Id], id: Id) -> Path {
    let mut path = base.to_vec();
    path.extend(p.logic_owner(id));
    path.push(id);
    path
}
pub(super) fn group(p: &Project, path: &[Id], id: Id, a: &Args) -> Value {
    let b = &p.groups[&id];
    let mut members = p
        .connections
        .iter()
        .filter(|w| w.group == Some(id))
        .peekable();
    let mut row = json!({"key":format!("{}:group:{id}",key(path)),"scope":key(path),"name":b.name,"siw_id":b.siw_id,"abstract":members.peek().is_none(),"blocks":b.blocks.map(|i|key(&local(p,path,i)))});
    if a.has("details") {
        a.page(&mut row, "members", members)
    } else {
        row["member_count"] = json!(members.count())
    }
    row
}
// Search and a root listing need occurrence names but no influence edges.
pub(super) fn hierarchy(root: &Project, recursive: bool) -> Graph {
    fn visit(
        g: &mut Graph,
        p: &Project,
        root: &Project,
        path: &[Id],
        stack: &mut BTreeSet<String>,
        recursive: bool,
    ) {
        for (&id, inst) in &p.instances {
            let d = &p.definitions[&inst.definition];
            if d.removed() {
                continue;
            }
            let block = local(p, path, id);
            g.names
                .insert(block.clone(), p.display_name(id).into_owned());
            g.roles.insert(block.clone(), p.block_role(id));
            if p.logic_blocks.contains_key(&id) {
                g.virtual_groups.insert(block.clone());
            }
            if recursive {
                if let Some(t) = &d.rtl_type {
                    if let Some(inner) = p.modules.get(t).or_else(|| root.modules.get(t)) {
                        if stack.insert(t.clone()) {
                            visit(g, inner, root, &block, stack, true);
                            stack.remove(t);
                        }
                    }
                }
            }
        }
    }
    let mut g = Graph::default();
    g.names.insert(vec![], root.name.clone());
    visit(&mut g, root, root, &[], &mut BTreeSet::new(), recursive);
    g
}
// A module occurrence selects a shared sheet and its own note tree.
fn sheets<'a>(root: &'a Project, g: &Graph) -> Vec<(Path, &'a Project, Option<&'a Notes>)> {
    let mut out = vec![(vec![], root, None::<&Notes>)];
    let mut index = 0;
    while index < out.len() {
        let (path, p, n) = &out[index];
        let path = path.clone();
        let p = *p;
        let notes = if path.is_empty() {
            Some(&root.notes)
        } else {
            n.map(|n| &n.children)
        };
        for (&id, i) in &p.instances {
            if let Some(inner) = p.definitions[&i.definition]
                .rtl_type
                .as_ref()
                .and_then(|t| p.modules.get(t).or_else(|| root.modules.get(t)))
            {
                let next = local(p, &path, id);
                if g.names.contains_key(&next) {
                    out.push((next, inner, notes.and_then(|v| v.get(&id))))
                }
            }
        }
        index += 1;
    }
    out
}
pub(super) fn by_id(root: &Project, g: &Graph, id: &str, a: &Args) -> Result<Value, String> {
    let filter = a.get("scope").map(|s| scope(g, s)).transpose()?;
    let mut hits = vec![];
    for (path, p, _) in sheets(root, g) {
        if filter.as_ref().is_some_and(|v| v != &path) {
            continue;
        }
        for (&i, b) in &p.logic_blocks {
            if b.siw_id.as_deref() == Some(id) {
                hits.push((path.clone(), p, i, true))
            }
        }
        for (&i, b) in &p.groups {
            if b.siw_id.as_deref() == Some(id) {
                hits.push((path.clone(), p, i, false))
            }
        }
    }
    if hits.len() > 1 {
        return Err("Ambiguous siw_id. Select the owning sheet with --scope.".into());
    }
    let (path, p, i, block) = one(hits.into_iter(), id)?;
    if block {
        inspect(root, g, &child(&path, i), a)
    } else {
        Ok(group(p, &path, i, a))
    }
}

fn target_key(root: &Project, p: &Project, base: &[Id], owner: Id, t: Target) -> String {
    let path = local(p, base, owner);
    let nested = |id| {
        p.definitions[&p.instances[&owner].definition]
            .rtl_type
            .as_ref()
            .and_then(|ty| root.modules.get(ty))
            .map_or_else(|| child(&path, id), |inner| local(inner, &path, id))
    };
    match t {
        Target::Rdl(i) => format!("rdl:{i}"),
        Target::Port(i) => format!("{}#{i}", key(&path)),
        Target::LocalInstance(i) => key(&local(p, base, i)),
        Target::Child(i) => key(&nested(i)),
        Target::LocalPin(e) => format!("{}#{}", key(&local(p, base, e.instance)), e.port),
        Target::ChildPin(e) => format!("{}#{}", key(&nested(e.instance)), e.port),
    }
}
fn rdl_rows(p: &Project) -> impl Iterator<Item = Value> + '_ {
    p.rdl.sources.iter().flat_map(|s|s.items.iter().map(move |(id,i)|json!({"type":match i.kind{rdl::Kind::Field=>"field",rdl::Kind::Register=>"register"},"key":format!("rdl:{id}"),"path":i.path,"source":s.file,"item":i,"access":i.sw_mode(),"effects":i.effects().collect::<Vec<_>>()})))
}
pub(super) fn registers(p: &Project, a: &Args) -> Result<Value, String> {
    let mut out = json!({});
    let q = a.pos.get(1).map(|s| s.to_lowercase()).unwrap_or_default();
    a.page(
        &mut out,
        "items",
        rdl_rows(p)
            .filter(|r| r["path"].as_str().unwrap().to_lowercase().contains(&q) || r["key"] == q),
    );
    Ok(out)
}
pub(super) fn query(root: &Project, g: &Graph, a: &Args, refs: bool) -> Result<Value, String> {
    let text = &a.pos[1];
    let q = text.to_lowercase();
    let filter = a
        .get("scope")
        .map(|s| scope(g, s))
        .transpose()?
        .unwrap_or_default();
    let ty = a.get("type");
    if ty.is_some_and(|s| {
        !matches!(
            s,
            "module" | "logic" | "port" | "note" | "group" | "hsr" | "register" | "field"
        )
    }) {
        return Err(HELP.into());
    }
    let mut count = 0usize;
    let mut keys = vec![];
    let mut rows = vec![];
    let mut add =
        |kind: &str, k: String, label: String, body: &str, targets: Vec<String>, detail: Value| {
            if refs {
                if k == *text || label == *text {
                    keys.push(k.clone())
                }
                if targets.is_empty() {
                    return;
                }
            } else if ty.is_some_and(|t| t != kind)
                || ![&label, &k, body]
                    .iter()
                    .any(|s| s.to_lowercase().contains(&q))
            {
                return;
            }
            if !refs {
                count += 1;
                if count <= a.offset || rows.len() >= a.limit {
                    return;
                }
            }
            rows.push(json!({"type":kind,"key":k,"path":label,"targets":targets,"detail":detail}));
        };
    if filter.is_empty() {
        for r in rdl_rows(root) {
            add(
                r["type"].as_str().unwrap(),
                r["key"].as_str().unwrap().into(),
                r["path"].as_str().unwrap().into(),
                &r["item"].to_string(),
                vec![],
                r.clone(),
            );
        }
    }
    for (base, p, parent) in sheets(root, g) {
        let notes = if base.is_empty() {
            Some(&root.notes)
        } else {
            parent.map(|n| &n.children)
        };
        if base.starts_with(&filter) {
            for (&id, b) in &p.groups {
                add(
                    "group",
                    format!("{}:group:{id}", key(&base)),
                    format!("{}/{}", g.path_name(&base), b.name),
                    b.siw_id.as_deref().unwrap_or(""),
                    vec![],
                    json!({"siw_id":b.siw_id}),
                );
            }
            let hsrs = if base.is_empty() {
                Some(&root.hsr)
            } else {
                parent.map(|n| &n.hsr)
            };
            for (id, h) in hsrs.into_iter().flatten() {
                let mut targets = h
                    .related
                    .iter()
                    .map(|r| match r {
                        Related::Instance(i) => key(&local(p, &base, *i)),
                        Related::Port(e) => {
                            format!("{}#{}", key(&local(p, &base, e.instance)), e.port)
                        }
                    })
                    .collect::<Vec<_>>();
                for n in h.criteria.iter().flat_map(|c| &c.notes) {
                    targets.push(format!(
                        "{}:check:{}",
                        key(&child(&n.module, n.owner)),
                        n.note_id
                    ))
                }
                add(
                    "hsr",
                    format!("{}:hsr:{id}", key(&base)),
                    format!("{}/{}", g.path_name(&base), h.title),
                    &json!(h).to_string(),
                    targets,
                    json!(h),
                );
            }
        }
        for (&id, i) in &p.instances {
            let path = local(p, &base, id);
            if !path.starts_with(&filter) || !g.names.contains_key(&path) {
                continue;
            }
            let label = g.path_name(&path);
            let d = &p.definitions[&i.definition];
            let sid = p
                .logic_blocks
                .get(&id)
                .and_then(|b| b.siw_id.as_deref())
                .unwrap_or("");
            add(
                if d.kind == crate::model::Kind::Module {
                    "module"
                } else {
                    "logic"
                },
                key(&path),
                label.clone(),
                &format!("{} {sid}", d.name),
                vec![],
                json!({"kind":d.kind,"siw_id":sid,"source":i.rtl_source}),
            );
            if refs || ty.is_none_or(|t| t == "port") {
                let prefix = key(&path);
                for port in &d.ports {
                    let name = format!("{label}.{}", port.name);
                    if refs && name != *text && !text.starts_with(&prefix) {
                        continue;
                    }
                    add(
                        "port",
                        format!("{prefix}#{}", port.id),
                        name,
                        "",
                        vec![],
                        Value::Null,
                    );
                }
            }
            if let Some(n) = notes.and_then(|tree| tree.get(&id)) {
                for (kind, entries) in [("function", &n.functions), ("check", &n.checks)] {
                    for (idx, e) in entries.iter().enumerate() {
                        let targets = e
                            .body
                            .iter()
                            .filter_map(|part| {
                                if let Part::Reference { target, .. } = part {
                                    Some(target_key(root, p, &base, id, *target))
                                } else {
                                    None
                                }
                            })
                            .collect();
                        let body = e
                            .body
                            .iter()
                            .map(|part| match part {
                                Part::Text(s)
                                | Part::Pending(s)
                                | Part::Reference { label: s, .. } => s.as_str(),
                            })
                            .collect::<String>();
                        let suffix = e.note_id.clone().unwrap_or_else(|| idx.to_string());
                        add(
                            "note",
                            format!("{}:{kind}:{suffix}", key(&path)),
                            format!("{label}/{}", e.title),
                            &body,
                            targets,
                            json!({"kind":kind,"owner":key(&path),"index":idx,"text":body}),
                        );
                    }
                }
            }
        }
    }
    let mut out = json!({});
    if refs {
        let k = one(keys.into_iter(), text)?;
        rows.retain(|r| r["targets"].as_array().unwrap().iter().any(|t| t == &k));
        out["target"] = json!(k);
        a.page(&mut out, "results", rows);
    } else {
        a.window(&mut out, "results", rows, count);
    }
    Ok(out)
}

pub(super) fn report(r: crate::diagnostics::Report, a: &Args) -> Result<Value, String> {
    let mut out = json!({"valid":r.valid});
    a.page(&mut out, "analysis", r.analysis);
    a.page(&mut out, "errors", r.errors);
    a.page(&mut out, "incomplete", r.incomplete);
    Ok(out)
}
pub(super) fn issues(p: &Project, a: &Args) -> Result<Value, String> {
    fn visit(root: &Project, p: &Project, tree: &NoteTree, base: &[Id], rows: &mut Vec<Value>) {
        for (&id, n) in tree {
            let path = local(p, base, id);
            for (kind, list) in [("function", &n.functions), ("check", &n.checks)] {
                for (idx, e) in list.iter().enumerate() {
                    let pending = e
                        .body
                        .iter()
                        .filter_map(|part| match part {
                            Part::Pending(s) => Some(s),
                            _ => None,
                        })
                        .collect::<Vec<_>>();
                    if !pending.is_empty() || !e.followups.is_empty() {
                        rows.push(json!({"owner":key(&path),"kind":kind,"title":e.title,"index":idx,"pending":pending,"followups":e.followups}))
                    }
                }
            }
            if let Some(inner) = p
                .instances
                .get(&id)
                .and_then(|i| p.definitions[&i.definition].rtl_type.as_ref())
                .and_then(|ty| p.modules.get(ty).or_else(|| root.modules.get(ty)))
            {
                visit(root, inner, &n.children, &path, rows);
            }
        }
    }
    let mut out = report(crate::diagnostics::design(p), a)?;
    let mut rows = vec![];
    visit(p, p, &p.notes, &[], &mut rows);
    a.page(&mut out, "notes", rows);
    Ok(out)
}
pub(super) fn rdl_diff(
    p: &Project,
    file: PathBuf,
    rows: Vec<rdl::Item>,
    a: &Args,
) -> Result<Value, String> {
    let old = p.rdl.sources.iter().find(|s| s.file == file);
    let mut next = p.clone();
    next.rdl.update(file.clone(), rows)?;
    let new = next
        .rdl
        .sources
        .iter()
        .find(|s| s.file == file)
        .ok_or("Missing RDL map")?;
    let ids = old
        .into_iter()
        .flat_map(|s| s.items.keys())
        .chain(new.items.keys())
        .collect::<BTreeSet<_>>();
    let mut counts = std::collections::BTreeMap::new();
    let mut changes = vec![];
    for id in ids {
        let before = old.and_then(|s| s.items.get(id));
        let after = new.items.get(id);
        if before == after {
            continue;
        }
        let status = if before.is_none() {
            "added"
        } else if after.is_none() {
            "removed"
        } else {
            "changed"
        };
        *counts.entry(status).or_insert(0usize) += 1;
        if a.has("details") {
            changes.push(
                json!({"key":format!("rdl:{id}"),"status":status,"project":before,"rdl":after}),
            )
        }
    }
    let mut out = json!({"file":file,"known_source":old.is_some(),"summary":{"total":counts.values().sum::<usize>(),"by_status":counts}});
    if a.has("details") {
        a.page(&mut out, "changes", changes)
    }
    a.page(
        &mut out,
        "affected_notes",
        crate::followup::mark_changes(p, &mut next),
    );
    Ok(out)
}
