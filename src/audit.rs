//! Portable audit projects contain public endpoints and their influence, never
//! the hidden intermediate vertices used to compute that influence.
use crate::{
    hsr::{Blocks, Related},
    model::{End, Id, Kind, Project, ReviewBoundary, ReviewIo},
    notes::{NoteTree, Notes, Part, Target},
    trace::{Graph, Path, Pin, Relation},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

type Address = (Path, Id);

/// Parallel ranges map bit-for-bit. Otherwise each source bit influences
/// every destination bit, as at an opaque logic primitive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Transfer {
    pub start: [u16; 2],
    pub width: [u16; 2],
    pub parallel: bool,
}
impl Transfer {
    pub fn fits(self, a: u16, b: u16) -> bool {
        (!self.parallel || self.width[0] == self.width[1])
            && [a, b].into_iter().enumerate().all(|(i, limit)| {
                self.width[i] > 0
                    && self.start[i]
                        .checked_add(self.width[i])
                        .is_some_and(|end| end <= limit)
            })
    }
    pub fn destinations(self, bit: u16, reverse: bool) -> Option<std::ops::Range<u16>> {
        let i = usize::from(reverse);
        let j = 1 - i;
        let delta = bit.checked_sub(self.start[i])?;
        if delta >= self.width[i] {
            return None;
        }
        Some(if self.parallel {
            let at = self.start[j] + delta;
            at..at + 1
        } else {
            self.start[j]..self.start[j] + self.width[j]
        })
    }
    pub(crate) fn then(self, next: Self) -> Option<Self> {
        let lo = self.start[1].max(next.start[0]);
        let hi = (self.start[1] + self.width[1]).min(next.start[0] + next.width[0]);
        if hi <= lo {
            return None;
        }
        let mut start = [self.start[0], next.start[1]];
        let mut width = [self.width[0], next.width[1]];
        if self.parallel {
            start[0] += lo - self.start[1];
            width[0] = hi - lo;
        }
        if next.parallel {
            start[1] += lo - next.start[0];
            width[1] = hi - lo;
        }
        Some(Self {
            start,
            width,
            parallel: self.parallel && next.parallel,
        })
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Influence {
    pub from: Address,
    pub to: Address,
    pub transfer: Transfer,
    pub incomplete: bool,
    // A module's outside port and its inside connector are the same signal.
    // Keep this mapping so the Trace viewer can display them as one endpoint.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub boundary: bool,
}
fn sheet_at<'a>(root: &'a Project, path: &[Id]) -> Option<&'a Project> {
    let mut sheet = root;
    for id in path {
        let def = sheet
            .definitions
            .get(&sheet.instances.get(id)?.definition)?;
        let key = def.rtl_type.as_ref()?;
        sheet = sheet.modules.get(key).or_else(|| root.modules.get(key))?;
    }
    Some(sheet)
}
impl Influence {
    pub fn valid(&self, root: &Project) -> bool {
        let width = |(path, port): &Address| {
            let (&instance, sheet) = path.split_last()?;
            Some(
                sheet_at(root, sheet)?
                    .port(End {
                        instance,
                        port: *port,
                    })?
                    .width,
            )
        };
        width(&self.from)
            .zip(width(&self.to))
            .is_some_and(|(a, b)| {
                self.transfer.fits(a, b) && (!self.boundary || self.transfer.parallel)
            })
    }
}

fn influences(g: &Graph, public: &BTreeMap<Pin, Address>) -> Vec<Influence> {
    let mut result = Vec::new();
    for (&source, from) in public {
        let identity = Transfer {
            start: [0; 2],
            width: [g.pins[source].width; 2],
            parallel: true,
        };
        let mut queue = VecDeque::from([(source, identity, false)]);
        let mut visited = BTreeSet::new();
        let mut reached = BTreeSet::new();
        while let Some((pin, span, incomplete)) = queue.pop_front() {
            if !visited.insert((pin, span, incomplete)) {
                continue;
            }
            for &id in &g.down[pin] {
                let edge = &g.edges[id];
                let Some(next) = span.then(edge.transfer) else {
                    continue;
                };
                let uncertain = incomplete || edge.kind.uncertain();
                if public.contains_key(&edge.b) {
                    // Further paths are composed by Trace at this public pin.
                    let boundary = pin == source
                        && span == identity
                        && !uncertain
                        && edge.kind == Relation::Boundary
                        && (g.interface_pins.contains(&source)
                            || g.interface_pins.contains(&edge.b));
                    reached.insert((edge.b, next, uncertain, boundary));
                } else {
                    queue.push_back((edge.b, next, uncertain));
                }
            }
        }
        for (pin, transfer, incomplete, boundary) in reached {
            result.push(Influence {
                from: from.clone(),
                to: public[&pin].clone(),
                transfer,
                incomplete,
                boundary,
            });
        }
    }
    result
}

fn child(path: &[Id], id: Id) -> Path {
    let mut path = path.to_vec();
    path.push(id);
    path
}

#[derive(Default)]
struct Selection {
    // An entry with no ports still retains a referenced block or note owner.
    anchors: BTreeMap<Path, BTreeSet<Id>>,
    registers: BTreeSet<Id>,
}
impl Selection {
    fn related(&mut self, sheet: &[Id], blocks: &Blocks) {
        for target in blocks.values().flat_map(|b| &b.related) {
            let ports = self
                .anchors
                .entry(child(sheet, target.owner()))
                .or_default();
            if let Related::Port(e) = target {
                ports.insert(e.port);
            }
        }
    }
    fn notes(&mut self, sheet: &[Id], notes: &NoteTree) {
        for (&id, n) in notes {
            let owner = child(sheet, id);
            if !n.checks.is_empty() || !n.hsr.is_empty() {
                self.anchors.entry(owner.clone()).or_default();
            }
            self.related(&owner, &n.hsr);
            for part in n.checks.iter().flat_map(|e| &e.body) {
                let Part::Reference { target, .. } = part else {
                    continue;
                };
                match *target {
                    Target::Rdl(id) => {
                        self.registers.insert(id);
                    }
                    Target::Port(id) => {
                        self.anchors.entry(owner.clone()).or_default().insert(id);
                    }
                    Target::LocalInstance(id) => {
                        self.anchors.entry(child(sheet, id)).or_default();
                    }
                    Target::Child(id) => {
                        self.anchors.entry(child(&owner, id)).or_default();
                    }
                    Target::LocalPin(e) => {
                        self.anchors
                            .entry(child(sheet, e.instance))
                            .or_default()
                            .insert(e.port);
                    }
                    Target::ChildPin(e) => {
                        self.anchors
                            .entry(child(&owner, e.instance))
                            .or_default()
                            .insert(e.port);
                    }
                }
            }
            self.notes(&owner, &n.children);
        }
    }
}

struct Projection<'a> {
    root: &'a Project,
    graph: &'a Graph,
    selection: Selection,
    inferred: BTreeSet<&'a str>,
    // The editable format requires unique port IDs on each sheet. Split shared
    // definitions so a reference in one occurrence cannot expose another.
    ports: BTreeMap<Address, Id>,
    public: BTreeMap<Pin, Address>,
    modules: BTreeMap<String, Project>,
}
// Yosys sometimes falls back to a specialized module key as its display name.
// Such keys embed parameter values even after the source key has been removed.
fn public_name(name: &str) -> String {
    if !name.starts_with("$paramod") {
        return name.to_owned();
    }
    name.split('\\')
        .nth(1)
        .and_then(|module| module.split_whitespace().next())
        .filter(|module| {
            !module.is_empty() && module.chars().all(|c| c.is_alphanumeric() || c == '_')
        })
        .unwrap_or("Module")
        .to_owned()
}
impl Projection<'_> {
    fn sheet(
        &mut self,
        src: &Project,
        path: &[Id],
        stack: &mut BTreeSet<String>,
    ) -> Result<Project, String> {
        let mut out = Project::empty();
        out.name = public_name(&src.name);
        out.next_id = src.next_id;
        for (&id, inst) in &src.instances {
            let def = &src.definitions[&inst.definition];
            let occurrence = child(path, id);
            let anchor = self.selection.anchors.get(&occurrence);
            let interface = def.kind == Kind::Module || def.boundary_output.is_some();
            if !interface && anchor.is_none() {
                continue;
            }
            let mut public_def = def.clone();
            public_def.name = public_name(&def.name);
            public_def.note.clear();
            public_def.rtl_type = None;
            public_def
                .ports
                .retain(|p| interface || anchor.is_some_and(|a| a.contains(&p.id)));
            let mut original = path.to_vec();
            if let Some(host) = src.logic_owner(id) {
                original.push(host);
            }
            original.push(id);
            // Snapshot policy at export time. A reviewer may have different
            // local limits and never receives the original RTL type or log.
            let mut instance_name = public_name(&inst.name);
            if let Some(ty) = def.rtl_type.as_deref() {
                let leaf = !src.modules.contains_key(ty) && !self.root.modules.contains_key(ty);
                if leaf && def.kind == Kind::Module {
                    let analog = ty.starts_with("SIW_analog_");
                    public_def.review_boundary = Some(ReviewBoundary {
                        limited: !def.trace_blocked && self.graph.stopped.contains(&original),
                        inferred: self.inferred.contains(ty) || self.inferred.contains(def.name.as_str()),
                        analog,
                    });
                    if ty.starts_with("SIW_failed_") || analog {
                        let role = if analog { "Analog" } else { "Unresolved" };
                        public_def.name = format!("{role} Logic {id}");
                        instance_name = format!("{role}_{id}");
                    }
                }
            }
            for port in &mut public_def.ports {
                let pin = self
                    .graph
                    .ids
                    .get(&(original.clone(), port.id))
                    .ok_or("Missing source trace port")?;
                let new_id = allocate(&mut out)?;
                self.ports.insert((occurrence.clone(), port.id), new_id);
                self.public.insert(*pin, (occurrence.clone(), new_id));
                port.id = new_id;
                port.review_io = if port.shared_io() { Some(ReviewIo::Shared) } else { None };
                port.rtl_span = None;
                port.rtl_gap = None;
                port.rtl_pruned = false;
                port.review_incomplete = self.graph.uncertain_fanin.contains(pin);
            }
            for source in &def.ports {
                if let Some(peer) = def.io_peer(source) {
                    if let (Some(&pin), Some(&other)) = (
                        self.ports.get(&(occurrence.clone(), source.id)),
                        self.ports.get(&(occurrence.clone(), peer.id)),
                    ) {
                        if let Some(port) = public_def.ports.iter_mut().find(|p| p.id == pin) {
                            port.review_io = Some(ReviewIo::Peer(other));
                        }
                    }
                }
            }
            if let Some(key) = &def.rtl_type {
                if let Some(body) = src.modules.get(key).or_else(|| self.root.modules.get(key)) {
                    if !stack.insert(key.clone()) {
                        return Err("Recursive module hierarchy in audit export".into());
                    }
                    let mut projected = self.sheet(body, &occurrence, stack)?;
                    stack.remove(key);
                    let public_key = format!("module_{}", self.modules.len() + 1);
                    projected.name = public_def.name.clone();
                    self.modules.insert(public_key.clone(), projected);
                    public_def.rtl_type = Some(public_key);
                }
            }
            let definition = allocate(&mut out)?;
            out.definitions.insert(definition, public_def);
            out.instances.insert(
                id,
                crate::model::Instance {
                    name: instance_name,
                    definition,
                    rtl_cell: None,
                    rtl_source: None,
                },
            );
            out.layout.insert(id, src.layout[&id]);
        }
        Ok(out)
    }
}
fn allocate(sheet: &mut Project) -> Result<Id, String> {
    let id = sheet.next_id;
    sheet.next_id = id.checked_add(1).ok_or("Audit project IDs exhausted")?;
    Ok(id)
}

fn registers(
    src: &crate::rdl::Catalog,
    keep: &BTreeSet<Id>,
) -> Result<crate::rdl::Catalog, String> {
    use crate::rdl::Kind;
    let mut out = src.clone();
    for id in keep {
        if src.lookup(*id).is_none() {
            return Err(format!("Missing register reference {id}"));
        }
    }
    for (i, source) in out.sources.iter_mut().enumerate() {
        let parents: BTreeSet<String> = source
            .items
            .iter()
            .filter(|(id, item)| keep.contains(id) && item.kind == Kind::Field)
            .filter_map(|(_, item)| {
                item.path
                    .rsplit_once('.')
                    .map(|(parent, _)| parent.to_owned())
            })
            .collect();
        source.items.retain(|id, item| {
            keep.contains(id) || (item.kind == Kind::Register && parents.contains(&item.path))
        });
        source.file = format!("Register map {}", i + 1).into();
        for item in source.items.values_mut() {
            item.description = None;
            item.doc_remark = None;
            item.doc_desc_title = None;
            item.doc_internal_only = None;
            item.name = None;
            // A symbolic reset may name an unexported signal.
            item.reset = item.reset.take().filter(|s| {
                s.strip_prefix("0x")
                    .is_some_and(|v| v.bytes().all(|b| b.is_ascii_hexdigit()))
            });
        }
    }
    out.sources.retain(|s| !s.items.is_empty());
    Ok(out)
}

struct References<'a> {
    public: &'a Project,
    original_notes: &'a NoteTree,
    ports: &'a BTreeMap<Address, Id>,
}
impl References<'_> {
    fn port(&self, path: &[Id], id: Id) -> Result<Id, String> {
        self.ports
            .get(&(path.to_vec(), id))
            .copied()
            .ok_or_else(|| format!("Missing referenced port {path:?}#{id}"))
    }
    fn blocks(&self, path: &[Id], blocks: &Blocks) -> Result<Blocks, String> {
        let mut out = blocks.clone();
        for b in out.values_mut() {
            for item in &mut b.related {
                let instance = item.owner();
                let sheet = sheet_at(self.public, path).ok_or("Missing HSR sheet")?;
                if !sheet.instances.contains_key(&instance) {
                    return Err(format!("Missing HSR design item {instance}"));
                }
                if let Related::Port(e) = item {
                    e.port = self.port(&child(path, instance), e.port)?;
                }
            }
            for a in b.criteria.iter_mut().flat_map(|c| &mut c.notes) {
                let mut tree = self.original_notes;
                let mut path = Vec::new();
                let mut label = self.public.name.clone();
                for &id in a.module.iter().chain([&a.owner]) {
                    let sheet =
                        sheet_at(self.public, &path).ok_or("Missing HSR attachment sheet")?;
                    let inst = sheet
                        .instances
                        .get(&id)
                        .ok_or("Missing HSR attachment owner")?;
                    label.push_str(" / ");
                    label.push_str(&inst.name);
                    path.push(id);
                }
                for id in &a.module {
                    tree = &tree.get(id).ok_or("Missing HSR note path")?.children;
                }
                let (index, note) = tree
                    .get(&a.owner)
                    .and_then(|n| {
                        n.checks
                            .iter()
                            .enumerate()
                            .find(|(_, c)| c.note_id.as_ref() == Some(&a.note_id))
                    })
                    .ok_or_else(|| format!("Missing verification note for HSR '{}'", b.title))?;
                let title = if note.title.is_empty() {
                    format!("Verification {}", index + 1)
                } else {
                    note.title.clone()
                };
                a.label = format!("{label} / {title}");
            }
        }
        Ok(out)
    }
    fn notes(&self, path: &[Id], tree: &NoteTree) -> Result<NoteTree, String> {
        let mut out = NoteTree::new();
        for (&id, n) in tree {
            let owner = child(path, id);
            let mut note = Notes {
                checks: n.checks.clone(),
                hsr: self.blocks(&owner, &n.hsr)?,
                children: self.notes(&owner, &n.children)?,
                ..Default::default()
            };
            if note == Notes::default() {
                continue;
            }
            let sheet = sheet_at(self.public, path).ok_or("Missing verification sheet")?;
            if !sheet.instances.contains_key(&id) {
                return Err(format!("Missing verification note owner {owner:?}"));
            }
            for check in &mut note.checks {
                check.followups.clear();
                for part in &mut check.body {
                    if let Part::Reference { target, label } = part {
                        match target {
                            Target::Port(port) => *port = self.port(&owner, *port)?,
                            Target::LocalPin(e) => {
                                e.port = self.port(&child(path, e.instance), e.port)?
                            }
                            Target::ChildPin(e) => {
                                e.port = self.port(&child(&owner, e.instance), e.port)?
                            }
                            _ => {}
                        }
                        *label = crate::notes::resolve_in(self.public, sheet, id, *target)
                            .ok_or_else(|| {
                                format!(
                                    "Unresolved reference in verification note '{}'",
                                    check.title
                                )
                            })?
                            .label;
                    }
                }
            }
            out.insert(id, note);
        }
        Ok(out)
    }
}

pub fn project(source: &Project) -> Result<Project, String> {
    project_with_limits(source, crate::trace_settings::Limits::load())
}

pub(crate) fn project_with_limits(
    source: &Project,
    limits: crate::trace_settings::Limits,
) -> Result<Project, String> {
    source.validate()?;
    let g = Graph::with_limits(source, limits);
    let mut selection = Selection::default();
    selection.related(&[], &source.hsr);
    selection.notes(&[], &source.notes);
    let mut projection = Projection {
        root: source,
        graph: &g,
        selection,
        inferred: source.import_diagnostics.iter()
            .filter_map(|s| s.strip_prefix("Missing definition: ")?.split_whitespace().next())
            .collect(),
        ports: BTreeMap::new(),
        public: BTreeMap::new(),
        modules: BTreeMap::new(),
    };
    let mut out = projection.sheet(source, &[], &mut BTreeSet::new())?;
    out.version = 2;
    out.modules = projection.modules;
    out.rdl = registers(&source.rdl, &projection.selection.registers)?;
    let refs = References {
        public: &out,
        original_notes: &source.notes,
        ports: &projection.ports,
    };
    let notes = refs.notes(&[], &source.notes)?;
    out.hsr = refs.blocks(&[], &source.hsr)?;
    out.notes = notes;
    out.audit = Some(influences(&g, &projection.public));
    out.validate()?;
    Ok(out)
}

pub fn save(source: &Project, dir: &std::path::Path) -> Result<(), String> {
    if crate::project_files::data_dir(dir)
        .join("project.json")
        .exists()
    {
        return Err("This folder already contains a project. Choose another folder.".into());
    }
    project(source)?.write_json(dir, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{notes::NoteEntry, project_files};

    fn example(name: &str) -> Project {
        project_files::load(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("examples")
                .join(name),
        )
        .unwrap()
    }

    #[test]
    fn audit_round_trip_retains_evidence_and_only_referenced_internal_ports() {
        let mut p = example("request-controller");
        let target = p.hsr.values().next().unwrap().related[0];
        let Related::Port(e) = target else {
            panic!("expected HSR port")
        };
        let body = &mut p.notes.get_mut(&7).unwrap().checks[0].body;
        body.push(Part::Reference {
            target: Target::LocalPin(e),
            label: "private-old-label".into(),
        });
        let baseline = p.clone();
        let folder = tempfile::tempdir().unwrap();
        save(&p, folder.path()).unwrap();
        let data = std::fs::read_to_string(folder.path().join("project.json")).unwrap();
        for private in [
            "Hold grant",
            "private-old-label",
            "note_drafts",
            "logic_blocks",
            "rtl_cell",
        ] {
            assert!(!data.contains(private), "{private}");
        }
        assert!(save(&p, folder.path()).is_err());
        assert!(p == baseline);
        let public = project_files::load(folder.path()).unwrap();
        assert!(public.connections.is_empty() && public.audit.is_some());
        let check = &public.notes[&7].checks[0];
        let criterion = &public.hsr[&21].criteria[0];
        assert_eq!(criterion.notes[0].note_id, *check.note_id.as_ref().unwrap());
        let Related::Port(public_end) = public.hsr[&21].related[0] else {
            panic!()
        };
        assert_eq!(
            public.port(public_end).unwrap().name,
            p.port(e).unwrap().name
        );
        assert_eq!(
            public.definitions[&public.instances[&e.instance].definition]
                .ports
                .len(),
            1
        );
        let Part::Reference { target, .. } = check.body.last().unwrap() else {
            panic!()
        };
        assert_eq!(*target, Target::LocalPin(public_end));
        assert!(crate::notes::resolve(&public, 7, *target).is_some());
    }

    #[test]
    fn public_port_reachability_agrees_after_contracting_hidden_logic_and_slices() {
        let mut p = Project::empty();
        let mut pin = |i: Kind, out, width| {
            let instance = p.place(i, [0., 0.]);
            let port = p.add_port(instance, out);
            let def = p.instances[&instance].definition;
            p.definitions.get_mut(&def).unwrap().ports[0].width = width;
            End { instance, port }
        };
        let source = pin(Kind::Module, true, 8);
        let hidden = pin(Kind::Combi, false, 4);
        let out = pin(Kind::Module, false, 1);
        let isolated = pin(Kind::Module, false, 1);
        let driver = End {
            instance: hidden.instance,
            port: p.add_port(hidden.instance, true),
        };
        p.connect(source, hidden).unwrap();
        p.set_source_range(hidden, 7, 4).unwrap();
        p.connect(driver, out).unwrap();
        let exported = project(&p).unwrap();
        assert!(!exported.instances.contains_key(&hidden.instance));
        let g = Graph::build(&exported);
        let start = g.ports[&vec![source.instance]][0];
        let end = g.ports[&vec![out.instance]][0];
        let other = g.ports[&vec![isolated.instance]][0];
        assert!(g.query(start, Some(end)).pins.contains(&end));
        assert!(g.query(start, Some(other)).pins.is_empty());
        let edge = &g.edges[g.down[start][0]];
        assert_eq!(edge.kind, Relation::PossibleInfluence);
        assert_eq!(edge.transfer.start, [4, 0]);
        assert_eq!(edge.transfer.width, [4, 1]);
        assert!(!edge.transfer.parallel);
    }

    #[test]
    fn reused_module_exports_internal_anchor_in_just_the_referenced_occurrence() {
        let mut p = Project::empty();
        let a = p.place(Kind::Module, [0., 0.]);
        let def = p.instances[&a].definition;
        let b = p.instantiate(def, [1., 0.]);
        p.definitions.get_mut(&def).unwrap().rtl_type = Some("private-specialization".into());
        let mut module = Project::empty();
        let mux = module.place(Kind::Combi, [0., 0.]);
        let port = module.add_port(mux, false);
        module.add_port(mux, true);
        p.modules.insert("private-specialization".into(), module);
        p.notes.entry(a).or_default().checks.push(NoteEntry {
            body: vec![Part::Reference {
                target: Target::ChildPin(End {
                    instance: mux,
                    port,
                }),
                label: "before".into(),
            }],
            ..Default::default()
        });
        let out = project(&p).unwrap();
        let first = sheet_at(&out, &[a]).unwrap();
        let second = sheet_at(&out, &[b]).unwrap();
        assert_eq!(first.instances.len(), 1);
        assert_eq!(first.definitions.values().next().unwrap().ports.len(), 1);
        assert!(second.instances.is_empty());
        assert!(!serde_json::to_string(&out)
            .unwrap()
            .contains("private-specialization"));
    }
    #[test]
    fn uart_audit_loads_and_keeps_reference_paths_without_internal_cells() {
        let src = example("uart16550");
        let out = project(&src).unwrap();
        let bytes = serde_json::to_vec(&out).unwrap();
        let loaded = Project::decode(&bytes).unwrap();
        let text = std::str::from_utf8(&bytes).unwrap();
        for private in [
            "rtl_cell",
            "rtl_span",
            "uart_transmitter.v:",
            "$paramod",
            "rdl/uart16550.rdl",
        ] {
            assert!(!text.contains(private), "{private}");
        }
        assert!(!loaded.modules.is_empty());
        let original = Graph::build(&src);
        let audit = Graph::build(&loaded);
        let labels: BTreeSet<_> = audit.labels.iter().collect();
        for n in audit
            .down
            .iter()
            .enumerate()
            .filter(|(_, edges)| !edges.is_empty())
            .map(|(n, _)| n)
            .step_by(79)
        {
            let i = original
                .labels
                .iter()
                .position(|s| s == &audit.labels[n])
                .unwrap();
            let expected: BTreeSet<_> = original
                .query(i, None)
                .pins
                .iter()
                .map(|p| &original.labels[*p])
                .filter(|s| labels.contains(s))
                .collect();
            let actual: BTreeSet<_> = audit
                .query(n, None)
                .pins
                .iter()
                .map(|p| &audit.labels[*p])
                .collect();
            assert_eq!(actual, expected, "{}", audit.labels[n]);
        }
    }
}
