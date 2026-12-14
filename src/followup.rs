//! Follow-ups belong to the occurrence note itself, so moving a note in its
//! list or changing its title cannot accidentally move work to a different note.
use crate::{
    model::{End, Id, Project},
    notes::{NoteEntry, NoteTree, Part, Target},
};
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Issue {
    pub target: Target,
    pub label: String,
    pub previous: String,
    pub current: Option<String>,
}
impl NoteEntry {
    pub fn prune_followups(&mut self) {
        self.followups.retain(|i| {
            self.body
                .iter()
                .any(|p| matches!(p,Part::Reference{target,..} if *target==i.target))
        });
    }
}
pub fn signature(root: &Project, sheet: &Project, owner: Id, target: Target) -> Option<String> {
    if let Target::Rdl(id) = target {
        let (_, r) = root.rdl.lookup(id)?;
        return Some(format!(
            "{} · {}{}",
            r.path,
            r.detail(),
            r.reset
                .as_ref()
                .map(|s| format!(" · reset {s}"))
                .unwrap_or_default()
        ));
    }
    let def = sheet
        .definitions
        .get(&sheet.instances.get(&owner)?.definition)?;
    let context = match target {
        Target::Child(_) | Target::ChildPin(_) => root.modules.get(def.rtl_type.as_ref()?)?,
        _ => sheet,
    };
    let end = match target {
        Target::Port(port) => End {
            instance: owner,
            port,
        },
        Target::LocalPin(e) | Target::ChildPin(e) => e,
        Target::LocalInstance(id) | Target::Child(id) => {
            let i = context.instances.get(&id)?;
            let d = &context.definitions[&i.definition];
            return Some(format!(
                "{} · {:?} · {}",
                i.name,
                d.kind,
                d.rtl_type.as_deref().unwrap_or(&d.name)
            ));
        }
        Target::Rdl(_) => unreachable!(),
    };
    let p = context.port(end)?;
    let mut s = format!(
        "{} {} · {} bit",
        if p.output { "OUT" } else { "IN" },
        p.name,
        p.width
    );
    if let Some((name, low)) = &p.rtl_span {
        if p.rtl_range.is_some() {
            s += &format!(" · {name}{}", p.slice(0, p.width));
        } else {
            s += &format!(" · {name}[{low}]");
        }
    }
    if let Some(w) = context.connections.iter().find(|w| w.to == end) {
        let from = context.port(w.from)?;
        s += &format!(
            " ← {}.{} ({} bit)",
            context.instances[&w.from.instance].name, from.name, w.width
        );
        if w.source_lsb != 0 || from.rtl_range.is_some() {
            s += &format!(" · source {}", from.slice(w.source_lsb, w.width));
        }
    }
    Some(s)
}
fn annotate(
    old: &Project,
    new: &Project,
    old_sheet: &Project,
    new_sheet: &Project,
    tree: &mut NoteTree,
    path: &str,
    out: &mut Vec<String>,
) {
    for (&owner, n) in tree {
        let owner_path = format!(
            "{path} / {}",
            new_sheet
                .instances
                .get(&owner)
                .map_or("?", |i| i.name.as_str())
        );
        for (index, entry) in n.functions.iter_mut().chain(&mut n.checks).enumerate() {
            let mut touched = false;
            for part in &entry.body {
                let Part::Reference { target, label } = part else {
                    continue;
                };
                let Some(previous) = signature(old, old_sheet, owner, *target) else {
                    continue;
                };
                let current = signature(new, new_sheet, owner, *target);
                if current.as_ref() == Some(&previous) {
                    continue;
                }
                if let Some(index) = entry.followups.iter().position(|i| i.target == *target) {
                    if current.as_ref() == Some(&entry.followups[index].previous) {
                        entry.followups.remove(index);
                        continue;
                    }
                    entry.followups[index].current = current;
                } else {
                    entry.followups.push(Issue {
                        target: *target,
                        label: label.clone(),
                        previous,
                        current,
                    });
                }
                touched = true;
            }
            if touched {
                out.push(format!(
                    "{} · {}",
                    owner_path,
                    if entry.title.is_empty() {
                        format!("Note {}", index + 1)
                    } else {
                        entry.title.clone()
                    }
                ));
            }
        }
        let child = |sheet: &Project, root: &Project| {
            sheet
                .instances
                .get(&owner)
                .and_then(|i| sheet.definitions.get(&i.definition))
                .and_then(|d| d.rtl_type.clone())
                .filter(|k| root.modules.contains_key(k))
        };
        if !n.children.is_empty() {
            if let (Some(a), Some(b)) = (child(old_sheet, old), child(new_sheet, new)) {
                annotate(
                    old,
                    new,
                    &old.modules[&a],
                    &new.modules[&b],
                    &mut n.children,
                    &owner_path,
                    out,
                );
            }
        }
    }
}
pub fn mark_changes(old: &Project, new: &mut Project) -> Vec<String> {
    let mut notes = std::mem::take(&mut new.notes);
    let mut affected = vec![];
    annotate(old, new, old, new, &mut notes, &new.name, &mut affected);
    new.notes = notes;
    affected
}

// Only explicitly deleting a note owner removes its own notes. Never attach
// its children to unrelated local IDs when changing the module specialization.
pub fn reconcile_owners(old: &Project, new: &mut Project) -> Result<Vec<String>, String> {
    fn list_removed(notes: &crate::notes::Notes, path: &str, out: &mut Vec<String>) {
        for e in notes.functions.iter().chain(&notes.checks) {
            out.push(format!("Remove owned note · {path} · {}", e.title));
        }
        for (id, n) in &notes.children {
            list_removed(n, &format!("{path} / #{id}"), out);
        }
    }
    fn walk(
        old: &Project,
        new: &Project,
        a: &Project,
        b: &Project,
        prior: &NoteTree,
        tree: &mut NoteTree,
        path: &str,
        out: &mut Vec<String>,
    ) -> Result<(), String> {
        for (&owner, n) in prior {
            let Some(inst) = a.instances.get(&owner) else {
                continue;
            };
            let label = format!("{path} / {}", inst.name);
            let Some(next) = b.instances.get(&owner) else {
                tree.remove(&owner);
                list_removed(n, &label, out);
                continue;
            };
            if n.children.is_empty() {
                continue;
            }
            let ka = &a.definitions[&inst.definition].rtl_type;
            let kb = &b.definitions[&next.definition].rtl_type;
            if ka != kb {
                return Err(format!("{label} contains occurrence notes. Review its child notes before changing module type."));
            }
            if let Some(k) = ka {
                if let (Some(sa), Some(sb), Some(nn)) =
                    (old.modules.get(k), new.modules.get(k), tree.get_mut(&owner))
                {
                    walk(old, new, sa, sb, &n.children, &mut nn.children, &label, out)?;
                }
            }
        }
        Ok(())
    }
    let mut tree = std::mem::take(&mut new.notes);
    let mut losses = vec![];
    walk(
        old,
        new,
        old,
        new,
        &old.notes,
        &mut tree,
        &new.name,
        &mut losses,
    )?;
    new.notes = tree;
    Ok(losses)
}
