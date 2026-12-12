//! Compare normalized structural facts, never IDs from independently imported
//! netlists. A decision keeps both observations when the user accepts a divergence.
use crate::model::{Definition, End, Id, Instance, Kind, Project};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Value {
    Module,
    Block(Kind, String, Option<String>, Option<bool>),
    Port(bool, u16, Option<(String, usize)>),
    Driver(String, String, u16, #[serde(default)] u16),
    Ambiguous,
}
impl Value {
    fn text(&self) -> String {
        match self {
            Self::Module => "module definition".into(),
            Self::Block(k, n, _, _) => format!("{k:?} {n}"),
            Self::Port(o, w, span) => format!(
                "{} {w} bit{}",
                if *o { "OUT" } else { "IN" },
                span.as_ref()
                    .map(|(n, l)| format!(" · {n}[{l}]"))
                    .unwrap_or_default()
            ),
            Self::Driver(i, p, w, lsb) => format!(
                "{i}.{p}[{}:{lsb}] ({w} bit)",
                u32::from(*lsb) + u32::from(*w).saturating_sub(1)
            ),
            Self::Ambiguous => "ambiguous name".into(),
        }
    }
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Reviewed {
    rtl: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kept: Option<OptionValue>,
    object: Option<[Id; 2]>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    contents: BTreeMap<String, Value>,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct OptionValue {
    value: Option<Value>,
}
pub type Baselines = BTreeMap<String, BTreeMap<String, Reviewed>>;
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Debug)]
enum Object {
    Module,
    Block(String),
    Port(String, String),
    Driver(String, String),
}
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Debug)]
struct Key(Option<String>, Object);
impl Key {
    fn encode(&self) -> String {
        serde_json::to_string(self).unwrap()
    }
    fn label(&self) -> String {
        let scope = self.0.as_deref().unwrap_or("Top");
        match &self.1 {
            Object::Module => format!("{scope} · module"),
            Object::Block(b) => format!("{scope} / {b}"),
            Object::Port(b, p) => format!("{scope} / {b}.{p}"),
            Object::Driver(b, p) => format!("{scope} / {b}.{p} · driver"),
        }
    }
}
fn sheet<'a>(p: &'a Project, scope: &Option<String>) -> Option<&'a Project> {
    match scope {
        Some(k) => p.modules.get(k),
        None => Some(p),
    }
}
fn block_name(i: &Instance) -> &str {
    i.rtl_cell.as_deref().unwrap_or(&i.name)
}
type Facts = BTreeMap<Key, (Value, [Id; 2])>;
fn facts(root: &Project) -> Facts {
    let mut out = Facts::new();
    for (scope, p) in
        std::iter::once((None, root)).chain(root.modules.iter().map(|(k, v)| (Some(k.clone()), v)))
    {
        let mut add = |object, value, id| {
            let entry = out.entry(Key(scope.clone(), object));
            entry
                .and_modify(|pair| *pair = (Value::Ambiguous, [0, 0]))
                .or_insert((value, id));
        };
        if scope.is_some() {
            add(Object::Module, Value::Module, [0, 0]);
        }
        for (&id, i) in &p.instances {
            let d = &p.definitions[&i.definition];
            let b = block_name(i);
            add(
                Object::Block(b.into()),
                Value::Block(
                    d.kind,
                    d.name.clone(),
                    d.rtl_type.clone(),
                    d.boundary_output,
                ),
                [id, 0],
            );
            for q in &d.ports {
                add(
                    Object::Port(b.into(), q.name.clone()),
                    Value::Port(q.output, q.width, q.rtl_span.clone()),
                    [id, q.id],
                );
            }
        }
        for w in &p.connections {
            let a = &p.instances[&w.from.instance];
            let b = &p.instances[&w.to.instance];
            add(
                Object::Driver(block_name(b).into(), p.port(w.to).unwrap().name.clone()),
                Value::Driver(
                    block_name(a).into(),
                    p.port(w.from).unwrap().name.clone(),
                    w.width,
                    w.source_lsb,
                ),
                [w.to.instance, w.to.port],
            );
        }
    }
    out
}
// A one-sided block or module appears as one row. Keep its reviewed contents
// as well so a later port or internal wiring change reopens that row.
fn contents(key: &Key, old: &Facts, new: &Facts) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    let side = match (old.contains_key(key), new.contains_key(key)) {
        (true, false) => old,
        (false, true) => new,
        _ => return out,
    };
    if !matches!(key.1, Object::Module | Object::Block(_)) {
        return out;
    }
    for (k, (v, _)) in side {
        if k.0 != key.0 {
            continue;
        }
        let child = match (&key.1, &k.1) {
            (Object::Module, _) => k != key,
            (Object::Block(b), Object::Port(n, _)) => b == n,
            _ => false,
        };
        if child {
            out.insert(k.encode(), v.clone());
        }
    }
    out
}
fn block(p: &Project, name: &str) -> Result<Id, String> {
    let mut hits = p.instances.iter().filter(|(_, i)| block_name(i) == name);
    let id = *hits
        .next()
        .ok_or_else(|| format!("Missing block {name}"))?
        .0;
    if hits.next().is_some() {
        return Err(format!("Ambiguous block {name}"));
    }
    Ok(id)
}
fn pin(p: &Project, b: &str, n: &str) -> Result<End, String> {
    let instance = block(p, b)?;
    let mut hits = p.definitions[&p.instances[&instance].definition]
        .ports
        .iter()
        .filter(|q| q.name == n);
    let port = hits
        .next()
        .ok_or_else(|| format!("Missing port {b}.{n}"))?
        .id;
    if hits.next().is_some() {
        return Err(format!("Ambiguous port {b}.{n}"));
    }
    Ok(End { instance, port })
}
#[derive(Clone)]
pub struct Change {
    key: Key,
    local: Option<Value>,
    rtl: Option<Value>,
    previous: Option<Reviewed>,
    pub reviewed: bool,
    pub selected: bool,
    pub ambiguous: bool,
}
impl Change {
    pub fn label(&self) -> String {
        self.key.label()
    }
    pub fn status(&self) -> &'static str {
        if self.ambiguous {
            return "Match manually";
        }
        if self.reviewed {
            return "Reviewed";
        }
        if let Some(base) = &self.previous {
            let local = base.kept.as_ref().map_or(&base.rtl, |k| &k.value);
            match (local != &self.local, base.rtl != self.rtl) {
                (true, true) => return "Conflict",
                (true, false) => return "Project changed",
                (false, true) => return "RTL changed",
                _ => {}
            }
        }
        match (&self.local, &self.rtl) {
            (None, _) => "RTL only",
            (_, None) => "Project only",
            _ => "Different",
        }
    }
    pub fn values(&self) -> String {
        fn text(v: &Option<Value>) -> String {
            v.as_ref().map_or_else(|| "absent".into(), Value::text)
        }
        let mut s = format!(
            "Project: {}   /   RTL: {}",
            text(&self.local),
            text(&self.rtl)
        );
        if let Some(b) = &self.previous {
            s += &format!("   /   Prior RTL: {}", text(&b.rtl))
        }
        s
    }
}
pub fn compare(a: &Project, b: &Project, source: &str) -> Vec<Change> {
    let old = facts(a);
    let new = facts(b);
    let baseline = a.rtl_review.get(source);
    let mut out = vec![];
    for key in old.keys().chain(new.keys()).collect::<BTreeSet<_>>() {
        let local = old.get(key);
        let rtl = new.get(key);
        let v = local.map(|x| &x.0);
        let r = rtl.map(|x| &x.0);
        let parent = key.0.as_ref();
        if key.1 != Object::Module
            && parent.is_some_and(|k| !a.modules.contains_key(k) || !b.modules.contains_key(k))
        {
            continue;
        }
        let mut ambiguous = v == Some(&Value::Ambiguous) || r == Some(&Value::Ambiguous);
        if let Object::Port(block, _) | Object::Driver(block, _) = &key.1 {
            let owner = Key(key.0.clone(), Object::Block(block.clone()));
            ambiguous |= [old.get(&owner), new.get(&owner)]
                .into_iter()
                .flatten()
                .any(|x| x.0 == Value::Ambiguous);
            if matches!(key.1, Object::Port(..))
                && (!old.contains_key(&owner) || !new.contains_key(&owner))
            {
                continue;
            }
        }
        for (value, map) in [(v, &old), (r, &new)] {
            if let Some(Value::Driver(owner, port, _, _)) = value {
                for object in [
                    Object::Block(owner.clone()),
                    Object::Port(owner.clone(), port.clone()),
                ] {
                    ambiguous |= map
                        .get(&Key(key.0.clone(), object))
                        .is_some_and(|(v, _)| *v == Value::Ambiguous);
                }
            }
        }
        if v == r && !ambiguous {
            continue;
        }
        let previous = baseline.and_then(|m| m.get(&key.encode())).cloned();
        let reviewed = previous.as_ref().is_some_and(|p| {
            p.rtl.as_ref() == r
                && p.kept.as_ref().is_some_and(|k| k.value.as_ref() == v)
                && p.object == local.map(|x| x.1)
                && p.contents == contents(key, &old, &new)
        });
        out.push(Change {
            key: key.clone(),
            local: v.cloned(),
            rtl: r.cloned(),
            previous,
            reviewed,
            selected: false,
            ambiguous,
        });
    }
    out
}
fn install_def(p: &mut Project, id: Id, d: &Definition) {
    let did = p.instances[&id].definition;
    let mut schema = d.clone();
    for q in &mut schema.ports {
        q.id = p.add_port(id, q.output);
    }
    p.definitions.insert(did, schema);
}
fn apply_one(root: &mut Project, src: &Project, c: &Change) -> Result<(), String> {
    let Key(scope, obj) = &c.key;
    if matches!(obj, Object::Module) {
        let k = scope.as_ref().ok_or("Unknown module")?;
        if let Some(m) = src.modules.get(k) {
            root.modules.entry(k.clone()).or_insert_with(|| m.clone());
        } else {
            root.modules.remove(k);
        }
        return Ok(());
    }
    let s = sheet(src, scope).ok_or("Missing RTL module")?;
    let p = match scope {
        Some(k) => root
            .modules
            .get_mut(k)
            .ok_or("Missing destination module")?,
        None => root,
    };
    match obj {
        Object::Block(name) => {
            if c.rtl.is_none() {
                if let Ok(id) = block(p, name) {
                    p.remove(id);
                }
                return Ok(());
            }
            let si = &s.instances[&block(s, name)?];
            let def = &s.definitions[&si.definition];
            if c.local.is_none() {
                let reuse = p
                    .definitions
                    .iter()
                    .find(|(_, d)| {
                        d.name == def.name
                            && d.rtl_type == def.rtl_type
                            && d.kind == def.kind
                            && d.boundary_output == def.boundary_output
                            && d.ports
                                .iter()
                                .map(|q| (&q.name, q.output, q.width, &q.rtl_span))
                                .eq(def
                                    .ports
                                    .iter()
                                    .map(|q| (&q.name, q.output, q.width, &q.rtl_span)))
                    })
                    .map(|(k, _)| *k);
                let at = s.layout[&block(s, name)?];
                let id = if let Some(d) = reuse {
                    p.instantiate(d, at)
                } else {
                    let id = p.place(def.kind, at);
                    install_def(p, id, def);
                    id
                };
                let dst = p.instances.get_mut(&id).unwrap();
                dst.name = si.name.clone();
                dst.rtl_cell = si.rtl_cell.clone();
                dst.rtl_source.clone_from(&si.rtl_source);
            } else {
                let id = block(p, name)?;
                p.instances.get_mut(&id).unwrap().rtl_source.clone_from(&si.rtl_source);
                let did = p.instances[&id].definition;
                let dst = p.definitions.get_mut(&did).unwrap();
                if dst.rtl_type != def.rtl_type
                    && p.notes.get(&id).is_some_and(|n| !n.children.is_empty())
                {
                    return Err(
                        "Resolve notes inside the old module before changing its type".into(),
                    );
                }
                dst.kind = def.kind;
                dst.name = def.name.clone();
                dst.rtl_type = def.rtl_type.clone();
                dst.boundary_output = def.boundary_output;
            }
        }
        Object::Port(b, n) => {
            let owner = block(p, b)?;
            let did = p.instances[&owner].definition;
            let existing = pin(p, b, n).ok();
            if let Some(Value::Port(output, width, span)) = &c.rtl {
                let id = existing
                    .map(|e| e.port)
                    .unwrap_or_else(|| p.add_port(owner, *output));
                let q = p
                    .definitions
                    .get_mut(&did)
                    .unwrap()
                    .ports
                    .iter_mut()
                    .find(|q| q.id == id)
                    .unwrap();
                q.name = n.clone();
                q.output = *output;
                q.width = *width;
                q.rtl_span = span.clone();
            } else if let Some(e) = existing {
                p.definitions
                    .get_mut(&did)
                    .unwrap()
                    .ports
                    .retain(|q| q.id != e.port);
            }
            let wires = std::mem::take(&mut p.connections);
            p.connections = wires
                .into_iter()
                .filter_map(|mut w| {
                    let a = p.port(w.from)?;
                    let b = p.port(w.to)?;
                    if !a.output || b.output {
                        return None;
                    }
                    w.width = w.width.min(w.available_width(a.width, b.width));
                    (w.width > 0).then_some(w)
                })
                .collect();
            if let Some(e) = existing {
                if p.port(e).is_none() || p.port(e).is_some_and(|q| !q.output) {
                    p.review.hidden_signals.retain(|x| x.port != e.port);
                    p.review.colors.retain(|(x, _)| x.port != e.port);
                }
            }
        }
        Object::Driver(b, n) => {
            if c.rtl.is_none() {
                if let Ok(to) = pin(p, b, n) {
                    p.connections.retain(|w| w.to != to);
                }
                return Ok(());
            }
            let to = pin(p, b, n)?;
            if let Some(Value::Driver(a, m, width, lsb)) = &c.rtl {
                let from = pin(p, a, m)?;
                let group = p
                    .connections
                    .iter()
                    .find(|w| w.to == to && w.from.instance == from.instance)
                    .and_then(|w| w.group);
                p.connections.retain(|w| w.to != to);
                let mut wire = p.connection_candidate(from, to)?;
                wire.source_lsb = *lsb;
                if *width == 0
                    || *width
                        > wire
                            .available_width(p.port(from).unwrap().width, p.port(to).unwrap().width)
                {
                    return Err("Apply the required port widths first".into());
                }
                wire.width = *width;
                wire.group = group;
                p.connections.push(wire);
            }
        }
        Object::Module => unreachable!(),
    }
    Ok(())
}
pub struct Plan {
    pub subject: String,
    pub project: Project,
    pub impacts: Vec<String>,
    pub notes: Vec<String>,
}
pub fn prepare(
    original: &Project,
    rtl: &Project,
    source: &str,
    selected: &[&Change],
    keep: bool,
) -> Result<Plan, String> {
    let before = facts(original);
    let incoming = facts(rtl);
    let mut next = original.clone();
    for c in selected {
        if c.ambiguous {
            return Err("Ambiguous names require manual matching".into());
        }
        if before.get(&c.key).map(|x| &x.0) != c.local.as_ref()
            || incoming.get(&c.key).map(|x| &x.0) != c.rtl.as_ref()
        {
            return Err("Design changed. Reopen the comparison.".into());
        }
    }
    if !keep {
        let mut ordered = selected.to_vec();
        ordered.sort_by_key(|c| match (&c.key.1, c.rtl.is_some()) {
            (Object::Module, true) => 0,
            (Object::Driver(_, _), false) => 1,
            (Object::Block(_), _) => 2,
            (Object::Port(_, _), _) => 3,
            (Object::Driver(_, _), true) => 4,
            (Object::Module, false) => 5,
        });
        for c in ordered {
            apply_one(&mut next, rtl, c)?;
        }
        for c in selected {
            if c.key.1 == Object::Module && c.rtl.is_none() {
                let k = c.key.0.as_ref().unwrap();
                if std::iter::once(&next)
                    .chain(next.modules.values())
                    .any(|p| {
                        p.instances
                            .values()
                            .any(|i| p.definitions[&i.definition].rtl_type.as_ref() == Some(k))
                    })
                {
                    return Err(format!("{k} still has instances. Select the corresponding instance changes as well."));
                }
            }
        }
        // A selected new instance carries its referenced definition library.
        let mut pending = Vec::new();
        for c in selected {
            match &c.rtl {
                Some(Value::Block(_, _, Some(ty), _)) => pending.push(ty.clone()),
                Some(Value::Module) => {
                    if let Some(m) = sheet(rtl, &c.key.0) {
                        pending.extend(m.definitions.values().filter_map(|d| d.rtl_type.clone()));
                    }
                }
                _ => {}
            }
        }
        while let Some(k) = pending.pop() {
            if !next.modules.contains_key(&k) {
                if let Some(m) = rtl.modules.get(&k) {
                    pending.extend(m.definitions.values().filter_map(|d| d.rtl_type.clone()));
                    next.modules.insert(k, m.clone());
                }
            }
        }
    }
    next.validate()?;
    let after = facts(&next);
    let baseline = next.rtl_review.entry(source.to_owned()).or_default();
    for (k, (v, id)) in &after {
        if incoming.get(k).is_some_and(|x| x.0 == *v) && *v != Value::Ambiguous {
            baseline.insert(
                k.encode(),
                Reviewed {
                    rtl: Some(v.clone()),
                    kept: None,
                    object: Some(*id),
                    contents: Default::default(),
                },
            );
        }
    }
    for c in selected {
        if c.ambiguous {
            return Err("Ambiguous names require manual matching".into());
        }
        let actual = after.get(&c.key);
        if !keep && actual.map(|x| &x.0) != c.rtl.as_ref() {
            return Err(format!("Incompatible selection: {}", c.label()));
        }
        baseline.insert(
            c.key.encode(),
            Reviewed {
                rtl: c.rtl.clone(),
                kept: keep.then(|| OptionValue {
                    value: c.local.clone(),
                }),
                object: actual.map(|x| x.1),
                contents: if keep {
                    contents(&c.key, &after, &incoming)
                } else {
                    Default::default()
                },
            },
        );
    }
    let removed_notes = crate::followup::reconcile_owners(original, &mut next)?;
    let notes = crate::followup::mark_changes(original, &mut next);
    let mut impacts: Vec<_> = before
        .keys()
        .chain(after.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(|k| {
            let old = before.get(k).map(|x| &x.0);
            let new = after.get(k).map(|x| &x.0);
            (old != new).then(|| {
                format!(
                    "{}: {} → {}",
                    k.label(),
                    old.map_or_else(|| "absent".into(), Value::text),
                    new.map_or_else(|| "removed".into(), Value::text)
                )
            })
        })
        .collect();
    impacts.extend(removed_notes);
    Ok(Plan {
        subject: format!("{} → {}", rtl.name, original.name),
        project: next,
        impacts,
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::{Part, Target};
    fn design(width: u16) -> (Project, Id, Id) {
        let mut p = Project::empty();
        let id = p.place(Kind::Module, [10., 20.]);
        let port = p.add_port(id, true);
        let q = p
            .definitions
            .get_mut(&p.instances[&id].definition)
            .unwrap()
            .ports
            .last_mut()
            .unwrap();
        q.name = "irq".into();
        q.width = width;
        p.notes.entry(id).or_default().functions.push(
            vec![Part::Reference {
                target: Target::Port(port),
                label: "outputs.irq".into(),
            }]
            .into(),
        );
        (p, id, port)
    }
    fn width(p: &mut Project, id: Id, w: u16) {
        p.definitions
            .get_mut(&p.instances[&id].definition)
            .unwrap()
            .ports[0]
            .width = w;
    }
    #[test]
    fn keep_four_eight_then_sixteen_reopens_and_undo_restores_decision() {
        let (p, id, _) = design(4);
        let mut rtl = p.clone();
        width(&mut rtl, id, 8);
        let changes = compare(&p, &rtl, "rtl/top");
        assert_eq!(changes.len(), 1);
        let kept = prepare(&p, &rtl, "rtl/top", &[&changes[0]], true)
            .unwrap()
            .project;
        assert!(compare(&kept, &rtl, "rtl/top")[0].reviewed);
        assert!(!compare(&kept, &rtl, "external/top")[0].reviewed);
        let tmp = tempfile::tempdir().unwrap();
        kept.save(tmp.path()).unwrap();
        let kept = Project::load(tmp.path()).unwrap();
        let mut local = kept.clone();
        width(&mut local, id, 2);
        assert_eq!(
            compare(&local, &rtl, "rtl/top")[0].status(),
            "Project changed"
        );
        width(&mut rtl, id, 16);
        let c = compare(&kept, &rtl, "rtl/top");
        assert_eq!(c[0].status(), "RTL changed");
        assert_eq!(compare(&local, &rtl, "rtl/top")[0].status(), "Conflict");
        let plan = prepare(&kept, &rtl, "rtl/top", &[&c[0]], false).unwrap();
        assert_eq!(plan.notes.len(), 1);
        assert!(compare(&plan.project, &rtl, "rtl/top").is_empty());
        let common = prepare(&p, &p, "rtl/top", &[], false).unwrap();
        assert!(!common.project.rtl_review["rtl/top"].is_empty());
        assert!(p.rtl_review.is_empty());
    }
    #[test]
    fn batch_add_and_rewire_preserve_layout_and_only_flag_direct_notes() {
        let mut p = Project::example();
        let wire = p.connections[0].clone();
        let layout = p.layout.clone();
        let n = p.notes.entry(wire.to.instance).or_default();
        n.functions.push(
            vec![Part::Reference {
                target: Target::Port(wire.to.port),
                label: "sink".into(),
            }]
            .into(),
        );
        let mut rtl = p.clone();
        let id = rtl.place(Kind::Combi, [230., 19.]);
        let port = rtl.add_port(id, true);
        rtl.connections.remove(0);
        rtl.connect(End { instance: id, port }, wire.to).unwrap();
        let rows = compare(&p, &rtl, "test");
        let driver = rows
            .iter()
            .find(|r| matches!(r.key.1, Object::Driver(..)))
            .unwrap();
        assert!(prepare(&p, &rtl, "test", &[driver], false).is_err());
        assert_eq!(p.connections[0].from, wire.from);
        let plan = prepare(&p, &rtl, "test", &rows.iter().collect::<Vec<_>>(), false).unwrap();
        assert!(compare(&plan.project, &rtl, "test").is_empty());
        assert_eq!(plan.notes.len(), 1);
        for (k, v) in layout {
            assert_eq!(plan.project.layout[&k], v)
        }
    }
    #[test]
    fn recording_equal_items_does_not_import_unselected_module_bodies() {
        let (mut original, id, _) = design(4);
        original
            .definitions
            .get_mut(&original.instances[&id].definition)
            .unwrap()
            .rtl_type = Some("leaf".into());
        let mut rtl = original.clone();
        rtl.modules.insert("leaf".into(), Project::example());
        let mut plan = prepare(&original, &rtl, "rtl/top", &[], false).unwrap();
        assert!(plan.project.modules.is_empty() && plan.impacts.is_empty());
        plan.project.rtl_review.clear();
        assert!(plan.project == original);
    }
}
