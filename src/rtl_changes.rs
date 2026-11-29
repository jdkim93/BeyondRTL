//! Compare structural names across independent ID spaces. Only additions have
//! an automatic apply action. Existing ports, wires and occurrence notes keep their IDs.
use crate::model::{End, Id, Instance, Project};
use std::collections::{BTreeMap, BTreeSet};
type Scope = Option<String>;
fn sheet<'a>(p: &'a Project, scope: &Scope) -> Option<&'a Project> {
    match scope {
        Some(key) => p.modules.get(key),
        None => Some(p),
    }
}
fn key(i: &Instance) -> &str {
    i.rtl_cell.as_deref().unwrap_or(&i.name)
}
type Pin = (String, String, bool, u16);
type Link = (Pin, Pin, u16);
fn pin(p: &Project, e: End) -> Pin {
    let q = p.port(e).unwrap();
    (
        key(&p.instances[&e.instance]).to_owned(),
        q.name.clone(),
        q.output,
        q.width,
    )
}
fn links(p: &Project) -> BTreeSet<Link> {
    p.connections
        .iter()
        .map(|w| (pin(p, w.from), pin(p, w.to), w.width))
        .collect()
}
fn endpoint(p: &Project, pin: &Pin) -> Option<End> {
    let mut hits = p
        .instances
        .iter()
        .filter(|(_, i)| key(i) == pin.0)
        .flat_map(|(&id, i)| {
            p.definitions[&i.definition]
                .ports
                .iter()
                .filter(move |q| q.name == pin.1 && q.output == pin.2 && q.width == pin.3)
                .map(move |q| End {
                    instance: id,
                    port: q.id,
                })
        });
    let first = hits.next()?;
    hits.next().is_none().then_some(first)
}
enum Action {
    Block(Id),
    Wire(Link),
    Inspect,
}
pub struct Change {
    scope: Scope,
    text: String,
    action: Action,
}
impl Change {
    pub fn label(&self) -> String {
        format!(
            "{}  ·  {}",
            self.scope.as_deref().unwrap_or("Top"),
            self.text
        )
    }
    pub fn can_apply(&self) -> bool {
        !matches!(self.action, Action::Inspect)
    }
    pub fn apply(&self, original: &mut Project, review: &Project) -> Result<(), String> {
        let mut next = original.clone();
        let src = sheet(review, &self.scope).ok_or("Missing source module")?;
        let dst = match &self.scope {
            Some(k) => next
                .modules
                .get_mut(k)
                .ok_or("Missing destination module")?,
            None => &mut next,
        };
        match &self.action {
            Action::Inspect => return Err("Inspect this structural difference manually".into()),
            Action::Wire((a, b, width)) => {
                let ends = (
                    endpoint(dst, a).ok_or("Add the matching source block and port first")?,
                    endpoint(dst, b).ok_or("Add the matching destination block and port first")?,
                );
                if dst.connections.iter().any(|w| w.to == ends.1) {
                    return Err("The destination already has a driver".into());
                }
                let mut wire = dst.connection_candidate(ends.0, ends.1)?;
                if *width > wire.width {
                    return Err("Port width differs from imported wire".into());
                }
                wire.width = *width;
                dst.connections.push(wire);
            }
            Action::Block(id) => {
                let inst = src
                    .instances
                    .get(id)
                    .ok_or("Source block changed. Reopen the comparison.")?;
                let def = &src.definitions[&inst.definition];
                if dst.instances.values().any(|i| key(i) == key(inst)) {
                    return Err("Instance already exists".into());
                }
                let compatible = dst
                    .definitions
                    .iter()
                    .find(|(_, d)| {
                        d.kind == def.kind
                            && d.rtl_type == def.rtl_type
                            && d.name == def.name
                            && d.boundary_output == def.boundary_output
                            && d.ports
                                .iter()
                                .map(|p| (&p.name, p.width, p.output, &p.rtl_span))
                                .eq(def
                                    .ports
                                    .iter()
                                    .map(|p| (&p.name, p.width, p.output, &p.rtl_span)))
                    })
                    .map(|(&id, _)| id);
                let at = src.layout[id];
                let added = if let Some(existing) = compatible {
                    dst.instantiate(existing, at)
                } else {
                    let added = dst.place(def.kind, at);
                    let did = dst.instances[&added].definition;
                    let mut schema = def.clone();
                    for pin in &mut schema.ports {
                        pin.id = dst.add_port(added, pin.output);
                    }
                    dst.definitions.insert(did, schema);
                    added
                };
                let added = dst.instances.get_mut(&added).unwrap();
                added.name = inst.name.clone();
                added.rtl_cell = inst.rtl_cell.clone();
                let mut pending = def.rtl_type.iter().cloned().collect::<Vec<_>>();
                while let Some(k) = pending.pop() {
                    if next.modules.contains_key(&k) {
                        continue;
                    }
                    if let Some(child) = review.modules.get(&k) {
                        pending.extend(
                            child
                                .definitions
                                .values()
                                .filter_map(|d| d.rtl_type.clone()),
                        );
                        next.modules.insert(k, child.clone());
                    }
                }
            }
        }
        next.validate()?;
        *original = next;
        Ok(())
    }
}
pub fn compare(original: &Project, review: &Project) -> Vec<Change> {
    let mut result = Vec::new();
    for scope in std::iter::once(None).chain(
        review
            .modules
            .keys()
            .chain(original.modules.keys())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(|s| Some(s.clone())),
    ) {
        let mut add = |text: String, action| {
            result.push(Change {
                scope: scope.clone(),
                text,
                action,
            })
        };
        let (a, b) = match (sheet(original, &scope), sheet(review, &scope)) {
            (Some(a), Some(b)) => (a, b),
            (None, Some(_)) => {
                add("New module definition".into(), Action::Inspect);
                continue;
            }
            _ => {
                add("Only in original project".into(), Action::Inspect);
                continue;
            }
        };
        let mut old = BTreeMap::<_, Vec<_>>::new();
        for inst in a.instances.values() {
            old.entry(key(inst)).or_default().push(inst);
        }
        let mut names = BTreeSet::new();
        for (&id, inst) in &b.instances {
            let name = key(inst);
            names.insert(name);
            match old.get(name).map(Vec::as_slice) {
                None => add(format!("New block {name}"), Action::Block(id)),
                Some([previous]) => {
                    let d = &a.definitions[&previous.definition];
                    let e = &b.definitions[&inst.definition];
                    let ports = |def: &crate::model::Definition| {
                        def.ports
                            .iter()
                            .map(|p| (p.name.clone(), p.output, p.width, p.rtl_span.clone()))
                            .collect::<BTreeSet<_>>()
                    };
                    if d.kind != e.kind
                        || d.name != e.name
                        || d.rtl_type != e.rtl_type
                        || ports(d) != ports(e)
                    {
                        add(format!("Changed type or ports · {name}"), Action::Inspect);
                    }
                }
                _ => add(format!("Ambiguous block · {name}"), Action::Inspect),
            }
        }
        for name in old.keys().filter(|n| !names.contains(**n)) {
            add(format!("Only in original · {name}"), Action::Inspect);
        }
        let before = links(a);
        let after = links(b);
        let occupied: BTreeSet<_> = before.iter().map(|(_, sink, _)| sink).collect();
        for (set, other, new) in [(&after, &before, true), (&before, &after, false)] {
            for (from, to, width) in set.difference(other) {
                let conflict = new && occupied.contains(to);
                let prefix = if conflict {
                    "Driver or wire width changed"
                } else if new {
                    "New wire"
                } else {
                    "Only in original"
                };
                add(
                    format!(
                        "{prefix} · {}.{} → {}.{} ({} bits)",
                        from.0, from.1, to.0, to.1, width
                    ),
                    if new && !conflict {
                        Action::Wire((from.clone(), to.clone(), *width))
                    } else {
                        Action::Inspect
                    },
                );
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Kind;
    #[test]
    fn applying_additions_preserves_user_data_and_rejects_conflicting_wires() {
        let mut original = Project::example();
        let existing = original.instances.keys().copied().next().unwrap();
        original
            .notes
            .entry(existing)
            .or_default()
            .functions
            .push(vec![crate::notes::Part::Text("review".into())].into());
        let mut imported = original.clone();
        let wire = imported.connections[0].clone();
        let new = imported.place(Kind::Combi, [332., 154.]);
        let input = imported.add_port(new, false);
        imported
            .connect(
                wire.from,
                End {
                    instance: new,
                    port: input,
                },
            )
            .unwrap();
        let notes = original.notes.clone();
        let layout = original.layout.clone();
        let changes = compare(&original, &imported);
        assert_eq!(changes.len(), 2);
        for change in &changes {
            change.apply(&mut original, &imported).unwrap();
        }
        assert!(compare(&original, &imported).is_empty());
        assert!(original.notes == notes && layout.iter().all(|(k, v)| original.layout[k] == *v));
        let after = original.clone();
        assert!(changes
            .last()
            .unwrap()
            .apply(&mut original, &imported)
            .is_err());
        assert!(original == after);
    }
}
