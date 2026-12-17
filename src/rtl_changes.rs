//! Compare normalized structural facts, never IDs from independently imported
//! netlists. A decision keeps both observations when the user accepts a divergence.
#[path = "rtl_identity.rs"]
mod identity;
use crate::model::{Definition, End, Id, Instance, Kind, Project};
use identity::{token, Identities};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Value {
    Module,
    Block(Kind, String, Option<String>, Option<bool>, #[serde(default)] bool),
    Port(
        bool,
        u16,
        Option<(String, usize)>,
        #[serde(default)] Option<crate::model::RealType>,
        #[serde(default)] Option<[i64; 2]>,
        #[serde(default)] Option<String>,
        #[serde(default)] bool,
    ),
    Driver(String, String, u16, #[serde(default)] u16),
    Logic(Vec<String>, Vec<crate::logic_block::LogicPath>),
    Bundle(String, String),
    GroupName(String),
    Ambiguous,
}
impl Value {
    fn text(&self) -> String {
        match self {
            Self::Module => "module definition".into(),
            Self::Block(k, n, _, _, stop) => format!("{k:?} {n}{}",if *stop{" (Trace disabled)"}else{""}),
            Self::Port(o, _, _, Some(t), _, _, _) => {
                format!("{} {}", if *o { "OUT" } else { "IN" }, t.label())
            }
            Self::Port(o, w, _, None, Some([l, r]), gap, _) => format!(
                "{} {w} bit [{l}:{r}] {}",
                if *o { "OUT" } else { "IN" },
                gap.as_deref().unwrap_or("")
            ),
            Self::Port(_, _, _, None, None, Some(s), _) => format!("{s} · disconnected"),
            Self::Port(o, w, span, None, _, _, _) => format!(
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
            Self::Logic(_, paths) => format!("{} input mappings", paths.len()),
            Self::Bundle(_, name) => format!("Signal group {name}"),
            Self::GroupName(name) => format!("Signal group {name}"),
            Self::Ambiguous => "ambiguous name".into(),
        }
        .replace('\0', "ID ")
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
    Logic(String),
    Bundle(String, String),
    GroupName(String),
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
            Object::GroupName(_) => format!("{scope} · signal group name"),
            Object::Module => format!("{scope} · module"),
            Object::Block(b) => format!("{scope} / {b}"),
            Object::Port(b, p) => format!("{scope} / {b}.{p}"),
            Object::Logic(b) => format!("{scope} / {b} · logic paths"),
            Object::Bundle(b, n) => format!("{scope} / {b}.{n} · signal group"),
            Object::Driver(b, p) => format!("{scope} / {b}.{p} · driver"),
        }
        .replace('\0', "ID ")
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
// Compare local port names, never allocation order across two imports.
fn logic_fact(d: &Definition, paths: &[crate::logic_block::LogicPath]) -> Value {
    let mut ports: Vec<_> = d.ports.iter().map(|q| (q.name.clone(), q.id)).collect();
    ports.sort();
    if ports.windows(2).any(|w| w[0].0 == w[1].0) {
        return Value::Ambiguous;
    }
    let index: BTreeMap<_, _> = ports
        .iter()
        .enumerate()
        .map(|(i, q)| (q.1, i as Id))
        .collect();
    let mut normalized = paths.to_vec();
    for link in &mut normalized {
        link.from = index[&link.from];
        for to in &mut link.to {
            *to = index[to];
        }
        link.to.sort();
    }
    normalized.sort();
    Value::Logic(ports.into_iter().map(|q| q.0).collect(), normalized)
}
type Facts = BTreeMap<Key, (Value, [Id; 2])>;
// Compare only identities supplied by the incoming RTL. Legacy, name-only
// sources must continue to match manually created objects that have IDs.
fn facts(root: &Project, rtl: &Project) -> Facts {
    let mut out = Facts::new();
    for (scope, p) in
        std::iter::once((None, root)).chain(root.modules.iter().map(|(k, v)| (Some(k.clone()), v)))
    {
        let ids = sheet(rtl, &scope)
            .map(|src| Identities::for_sheet(p, src))
            .unwrap_or_default();
        let name = |id: Id| {
            ids.blocks
                .get(&id)
                .map(String::as_str)
                .unwrap_or_else(|| block_name(&p.instances[&id]))
        };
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
            let b = name(id);
            add(
                Object::Block(b.into()),
                Value::Block(
                    d.kind,
                    if p.logic_blocks.contains_key(&id) {
                        i.name.clone()
                    } else {
                        d.name.clone()
                    },
                    d.rtl_type.clone(),
                    d.boundary_output,
                    d.trace_blocked,
                ),
                [id, 0],
            );
            if let Some(paths) = p.logic_blocks.get(&id).and_then(|g| g.paths.as_ref()) {
                add(Object::Logic(b.into()), logic_fact(d, paths), [id, 0]);
            }
            for q in &d.ports {
                add(
                    Object::Port(b.into(), q.name.clone()),
                    Value::Port(
                        q.output,
                        q.width,
                        q.rtl_span.clone(),
                        q.real_type,
                        q.rtl_range,
                        q.rtl_gap.clone(),
                        q.rtl_pruned,
                    ),
                    [id, q.id],
                );
            }
        }
        for (&id, g) in &p.groups {
            if let Some(key) = ids.groups.get(&id) {
                add(
                    Object::GroupName(key.clone()),
                    Value::GroupName(g.name.clone()),
                    [id, 0],
                );
            }
        }
        for w in &p.connections {
            let a = name(w.from.instance);
            let b = name(w.to.instance);
            if let Some(group) = w.group.and_then(|k| p.groups.get(&k)) {
                add(
                    Object::Bundle(b.into(), p.port(w.to).unwrap().name.clone()),
                    Value::Bundle(
                        a.into(),
                        w.group
                            .and_then(|id| ids.groups.get(&id))
                            .unwrap_or(&group.name)
                            .clone(),
                    ),
                    [w.to.instance, w.to.port],
                );
            }
            add(
                Object::Driver(b.into(), p.port(w.to).unwrap().name.clone()),
                Value::Driver(
                    a.into(),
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
            (Object::Block(b), Object::Port(n, _) | Object::Logic(n)) => b == n,
            _ => false,
        };
        if child {
            out.insert(k.encode(), v.clone());
        }
    }
    out
}
fn block(p: &Project, name: &str) -> Result<Id, String> {
    if let Some(token) = token(name) {
        return p
            .logic_blocks
            .iter()
            .find(|(_, b)| b.siw_id.as_deref() == Some(token))
            .map(|(&id, _)| id)
            .ok_or_else(|| format!("Missing logic block ID {token}"));
    }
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
    pub(crate) locations: [Option<[Id; 2]>; 2],
    key: Key,
    local: Option<Value>,
    rtl: Option<Value>,
    previous: Option<Reviewed>,
    pub reviewed: bool,
    pub selected: bool,
    pub ambiguous: bool,
}
impl Change {
    pub(crate) fn scope(&self) -> Option<&str> {
        self.key.0.as_deref()
    }
    pub(crate) fn category(&self) -> &'static str {
        match self.key.1 {
            Object::Module => "module",
            Object::Block(_) => "block",
            Object::Port(..) => "port",
            Object::Driver(..) => "driver",
            Object::Logic(_) => "logic_paths",
            Object::Bundle(..) => "group_member",
            Object::GroupName(_) => "group_name",
        }
    }
    pub(crate) fn renamed(&self) -> bool {
        match (&self.key.1, &self.local, &self.rtl) {
            (Object::Block(k), Some(Value::Block(_, a, ..)), Some(Value::Block(_, b, ..))) => {
                token(k).is_some() && a != b
            }
            (Object::GroupName(_), Some(Value::GroupName(a)), Some(Value::GroupName(b))) => a != b,
            _ => false,
        }
    }
    pub(crate) fn detail(&self, project: &Project, incoming: &Project) -> serde_json::Value {
        let prefix = self
            .scope()
            .map(|s| format!("/modules/{}", s.replace('~', "~0").replace('/', "~1")))
            .unwrap_or_default();
        let pointer = self.locations[0].and_then(|[id, port]| {
            let p = sheet(project, &self.key.0)?;
            Some(match self.key.1 {
                Object::Module => prefix.clone(),
                Object::GroupName(_) => format!("{prefix}/groups/{id}"),
                Object::Logic(_) => format!("{prefix}/logic_blocks/{id}"),
                Object::Port(..) => {
                    let def = p.instances.get(&id)?.definition;
                    let index = p
                        .definitions
                        .get(&def)?
                        .ports
                        .iter()
                        .position(|q| q.id == port)?;
                    format!("{prefix}/definitions/{def}/ports/{index}")
                }
                Object::Driver(..) | Object::Bundle(..) => {
                    let index = p
                        .connections
                        .iter()
                        .position(|w| w.to == End { instance: id, port })?;
                    format!("{prefix}/connections/{index}")
                }
                _ => format!("{prefix}/instances/{id}"),
            })
        });
        let identity = match &self.key.1 {
            Object::Block(k)
            | Object::Logic(k)
            | Object::GroupName(k)
            | Object::Port(k, _)
            | Object::Driver(k, _)
            | Object::Bundle(k, _) => token(k),
            _ => None,
        };
        let source = self.locations[1].and_then(|[id, _]| {
            sheet(incoming, &self.key.0)?
                .instances
                .get(&id)?
                .rtl_source
                .as_ref()
        });
        serde_json::json!({"scope":self.scope(),"kind":self.category(),"label":self.label().replace('\0',"ID "),"siw_id":identity,"status":self.status(),"renamed":self.renamed(),
          "project_pointer":pointer,"project_object":self.locations[0],"rtl_source":source,
          "project":self.local,"rtl":self.rtl,"previous_rtl":self.previous.as_ref().map(|v|&v.rtl),"description":self.values()})
    }
    pub fn label(&self) -> String {
        let scope = self.key.0.as_deref().unwrap_or("Top");
        match (&self.key.1, &self.local, &self.rtl) {
            (Object::Block(key), Some(Value::Block(_, a, ..)), Some(Value::Block(_, b, ..)))
                if token(key).is_some() && a != b =>
            {
                format!("{scope} · Logic Block {a} → {b}")
            }
            (Object::GroupName(_), Some(Value::GroupName(a)), Some(Value::GroupName(b))) => {
                format!("{scope} · Signal Group {a} → {b}")
            }
            _ => self.key.label(),
        }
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
    pub(crate) fn sides(&self)->[Option<String>;2]{
        let mut sides=[self.local.as_ref().map(Value::text),self.rtl.as_ref().map(Value::text)];
        // Show the underlying mapping when a count or short label hides a change.
        if sides[0]==sides[1] && self.local!=self.rtl{
            sides=[&self.local,&self.rtl].map(|v|v.as_ref().and_then(|x|serde_json::to_string_pretty(x).ok()));
        }
        sides
    }
    pub(crate) fn prior(&self)->Option<String>{
        self.previous.as_ref().map(|b|b.rtl.as_ref().map_or_else(||"Absent".into(),Value::text))
    }
    pub(crate) fn action(&self)->&'static str{
        if self.ambiguous{"Manual"}else if self.renamed(){"Rename"}else if self.local.is_none(){"Add"}else if self.rtl.is_none(){"Remove"}else{"Modify"}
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
    let old = facts(a, b);
    let new = facts(b, b);
    let baseline = a.rtl_review.get(source);
    let mut out = vec![];
    for key in old.keys().chain(new.keys()).collect::<BTreeSet<_>>() {
        let local = old.get(key);
        let rtl = new.get(key);
        let v = local.map(|x| &x.0);
        let r = rtl.map(|x| &x.0);
        // Groups are created by attaching wires. Only a matched group has
        // a separate rename decision, even when there are many members.
        if matches!(key.1, Object::GroupName(_)) && (v.is_none() || r.is_none()) {
            continue;
        }
        let parent = key.0.as_ref();
        if key.1 != Object::Module
            && parent.is_some_and(|k| !a.modules.contains_key(k) || !b.modules.contains_key(k))
        {
            continue;
        }
        let mut ambiguous = v == Some(&Value::Ambiguous) || r == Some(&Value::Ambiguous);
        if let Object::Port(block, _)
        | Object::Driver(block, _)
        | Object::Logic(block)
        | Object::Bundle(block, _) = &key.1
        {
            let owner = Key(key.0.clone(), Object::Block(block.clone()));
            ambiguous |= [old.get(&owner), new.get(&owner)]
                .into_iter()
                .flatten()
                .any(|x| x.0 == Value::Ambiguous);
            if matches!(key.1, Object::Port(..) | Object::Logic(..))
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
            locations: [local.map(|x| x.1), rtl.map(|x| x.1)],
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
            let source_id = block(s, name)?;
            let si = &s.instances[&source_id];
            let def = &s.definitions[&si.definition];
            if c.local.is_none() {
                let reuse = p
                    .definitions
                    .iter()
                    .find(|(_, d)| {
                        d.name == def.name
                            && d.rtl_type == def.rtl_type
                            && d.kind == def.kind
                            && d.boundary_output == def.boundary_output && d.trace_blocked == def.trace_blocked
                            && d.ports
                                .iter()
                                .map(|q| {
                                    (
                                        &q.name,
                                        q.output,
                                        q.width,
                                        &q.rtl_span,
                                        q.real_type,
                                        q.rtl_range,
                                        &q.rtl_gap,
                                        q.rtl_pruned,
                                    )
                                })
                                .eq(def.ports.iter().map(|q| {
                                    (
                                        &q.name,
                                        q.output,
                                        q.width,
                                        &q.rtl_span,
                                        q.real_type,
                                        q.rtl_range,
                                        &q.rtl_gap,
                                        q.rtl_pruned,
                                    )
                                }))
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
                // A new block is one comparison item, including its interface and
                // paths. Never leave it temporarily behaving like a primitive.
                if let Some(paths) = s
                    .logic_blocks
                    .get(&source_id)
                    .and_then(|g| g.paths.as_ref())
                {
                    let mut paths = paths.clone();
                    let ports: BTreeMap<_, _> = def
                        .ports
                        .iter()
                        .zip(&p.definitions[&dst.definition].ports)
                        .map(|(a, b)| (a.id, b.id))
                        .collect();
                    for path in &mut paths {
                        path.from = ports[&path.from];
                        for to in &mut path.to {
                            *to = ports[to];
                        }
                    }
                    let block = p.logic_blocks.entry(id).or_default();
                    block.paths = Some(paths);
                    block.siw_id.clone_from(&s.logic_blocks[&source_id].siw_id);
                }
            } else {
                let id = block(p, name)?;
                p.instances
                    .get_mut(&id)
                    .unwrap()
                    .rtl_source
                    .clone_from(&si.rtl_source);
                if s.logic_blocks.contains_key(&source_id) {
                    p.instances.get_mut(&id).unwrap().name.clone_from(&si.name);
                }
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
                dst.trace_blocked = def.trace_blocked;
            }
        }
        Object::Port(b, n) => {
            let owner = block(p, b)?;
            let did = p.instances[&owner].definition;
            let existing = pin(p, b, n).ok();
            if let Some(Value::Port(output, width, span, real_type, range, gap, pruned)) = &c.rtl {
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
                q.real_type = *real_type;
                q.rtl_span = span.clone();
                q.rtl_range = *range;
                q.rtl_gap.clone_from(gap);
                q.rtl_pruned = *pruned;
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
        Object::Logic(b) => {
            if let Some(Value::Logic(names, paths)) = &c.rtl {
                let id = block(p, b)?;
                let mut mapped = paths.clone();
                let keys = names
                    .iter()
                    .map(|name| pin(p, b, name).map(|end| end.port))
                    .collect::<Result<Vec<_>, _>>()?;
                for link in &mut mapped {
                    link.from = keys[link.from as usize];
                    for q in &mut link.to {
                        *q = keys[*q as usize];
                    }
                }
                let group = p.logic_blocks.entry(id).or_default();
                if !group.members.is_empty() || !group.bindings.is_empty() {
                    return Err(format!(
                        "{b} has manually bound members. Resolve them before replacing its logic."
                    ));
                }
                group.expanded = false;
                group.paths = Some(mapped);
            } else if let Ok(id) = block(p, b) {
                if p.definitions[&p.instances[&id].definition].kind != Kind::Module {
                    return Err(format!("Select the corresponding block change for {b}."));
                }
                p.logic_blocks.remove(&id);
            }
        }
        Object::GroupName(key) => {
            let token = token(key).ok_or("Missing group identity")?;
            let group = p
                .groups
                .values_mut()
                .find(|g| g.siw_id.as_deref() == Some(token))
                .ok_or("Missing signal group")?;
            if let Some(Value::GroupName(name)) = &c.rtl {
                group.name.clone_from(name);
            }
        }
        Object::Bundle(b, n) => {
            if let Some(Value::Bundle(a, name)) = &c.rtl {
                let from = block(p, a)?;
                let to = pin(p, b, n)?;
                let token = token(name);
                let mut found = p
                    .groups
                    .iter()
                    .filter(|(_, g)| {
                        token.map_or_else(|| g.name == *name, |t| g.siw_id.as_deref() == Some(t))
                            && g.blocks.contains(&from)
                            && g.blocks.contains(&to.instance)
                    })
                    .map(|(&id, _)| id);
                let first = found.next();
                if found.next().is_some() {
                    return Err(format!("Ambiguous signal group {name}"));
                }
                let group = if let Some(id) = first {
                    id
                } else {
                    let label = if let Some(t) = token {
                        &s.groups
                            .values()
                            .find(|g| g.siw_id.as_deref() == Some(t))
                            .ok_or("Missing RTL group")?
                            .name
                    } else {
                        name
                    };
                    if p.groups.values().any(|g| {
                        g.name == *label
                            && g.blocks.contains(&from)
                            && g.blocks.contains(&to.instance)
                    }) {
                        return Err(format!(
                            "Signal group {label} already has a different identity"
                        ));
                    }
                    let id = p.create_group(from, to.instance)?;
                    let group = p.groups.get_mut(&id).unwrap();
                    group.name.clone_from(label);
                    group.siw_id = token.map(str::to_owned);
                    id
                };
                let w = p
                    .connections
                    .iter_mut()
                    .find(|w| w.to == to && w.from.instance == from)
                    .ok_or("Select the corresponding wire change first")?;
                w.group = Some(group);
            } else if let Ok(to) = pin(p, b, n) {
                if let Some(w) = p.connections.iter_mut().find(|w| w.to == to) {
                    w.group = None;
                }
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
    let before = facts(original, rtl);
    let incoming = facts(rtl, rtl);
    let mut next = original.clone();
    if !keep {
        next.import_diagnostics = rtl.import_diagnostics.clone();
        Identities::for_sheet(original, rtl).adopt(&mut next);
        for (key, p) in &mut next.modules {
            if let Some(s) = rtl.modules.get(key) {
                Identities::for_sheet(p, s).adopt(p);
            }
        }
    }
    for c in selected {
        if c.ambiguous {
            return Err("Ambiguous names require manual matching".into());
        }
        if !keep {
            if let Some(sheet) = sheet(original, &c.key.0) {
                match (&c.key.1, &c.rtl) {
                    (Object::Block(key), Some(Value::Block(_, name, ..)))
                        if token(key).is_some() && c.local.is_none() =>
                    {
                        if sheet.instances.values().any(|i| i.name == *name) {
                            return Err(format!(
                                "Logic Block {name} already has a different identity"
                            ));
                        }
                    }
                    _ => {}
                }
            }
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
            (Object::Logic(_), _) => 5,
            (Object::Bundle(..) | Object::GroupName(_), _) => 6,
            (Object::Module, false) => 7,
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
                Some(Value::Block(_, _, Some(ty), ..)) => pending.push(ty.clone()),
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
    if !keep {
        next.trim_logic_paths();
        for sheet in next.modules.values_mut() {
            sheet.trim_logic_paths();
        }
    }
    next.validate()?;
    let after = facts(&next, rtl);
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
