//! Instance-qualified port connectivity, independent of diagram visibility.
mod lanes;
use crate::{
    audit::Transfer,
    model::{End, Id, Project},
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};

pub type Path = Vec<Id>;
pub type Pin = usize;
#[derive(Default)]
pub struct Graph {
    pub audit: bool,
    pub interface_pins: BTreeSet<Pin>,
    pub labels: Vec<String>,
    pub virtual_groups: BTreeSet<Path>,
    summaries: BTreeMap<Pin, Vec<Pin>>,
    pub roles: BTreeMap<Path, crate::model::BlockRole>,
    pub names: BTreeMap<Path, String>,
    pub pins: Vec<Port>,
    pub ports: BTreeMap<Path, Vec<Pin>>,
    pub ids: BTreeMap<(Path, Id), Pin>,
    pub edges: Vec<Edge>,
    pub down: Vec<Vec<usize>>,
    pub up: Vec<Vec<usize>>,
}
pub struct Port {
    pub block: Path,
    pub id: Id,
    pub name: String,
    pub output: bool,
    pub width: u16,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Relation {
    Wire,
    Boundary,
    Logic,
    Incomplete,
    Influence,
    PossibleInfluence,
}
pub struct Edge {
    pub a: Pin,
    pub b: Pin,
    pub kind: Relation,
    pub transfer: Transfer,
}
impl Edge {
    pub fn span(&self) -> Option<[u16; 3]> {
        self.transfer.parallel.then_some([
            self.transfer.start[0],
            self.transfer.start[1],
            self.transfer.width[0],
        ])
    }
}
#[derive(Default)]
pub struct ResultSet {
    pub pins: BTreeSet<Pin>,
    pub edges: BTreeSet<usize>,
}
fn append(p: &[Id], id: Id) -> Path {
    let mut v = p.to_vec();
    v.push(id);
    v
}
impl Graph {
    pub fn build(root: &Project) -> Self {
        let mut g = Self::default();
        g.audit = root.audit.is_some();
        g.roles.insert(
            vec![],
            crate::model::BlockRole::Design(crate::model::Kind::Module),
        );
        g.names.insert(vec![], root.name.clone());
        g.sheet(root, root, &[], &mut BTreeSet::new());
        if let Some(links) = &root.audit {
            for link in links {
                if let (Some(&a), Some(&b)) = (g.ids.get(&link.from), g.ids.get(&link.to)) {
                    if link.transfer.fits(g.pins[a].width, g.pins[b].width) {
                        let kind = if link.boundary && link.transfer.parallel {
                            Relation::Boundary
                        } else if link.incomplete {
                            Relation::PossibleInfluence
                        } else {
                            Relation::Influence
                        };
                        g.push_edge(a, b, kind, link.transfer);
                    }
                }
            }
        }
        g.labels = (0..g.pins.len()).map(|i| g.label(i)).collect();
        g
    }
    pub fn path_name(&self, path: &[Id]) -> String {
        (0..=path.len())
            .filter(|&n| n == path.len() || !self.virtual_groups.contains(&path[..n]))
            .filter_map(|n| self.names.get(&path[..n]).map(String::as_str))
            .collect::<Vec<_>>()
            .join("/")
    }
    pub fn label(&self, n: Pin) -> String {
        let p = &self.pins[n];
        format!("{}.{}", self.path_name(&p.block), p.name)
    }
    fn edge(&mut self, a: Pin, b: Pin, kind: Relation, offset: [u16; 2], width: u16) {
        if width == 0 {
            return;
        }
        let transfer = if matches!(kind, Relation::Logic | Relation::Incomplete) {
            Transfer {
                start: [0, 0],
                width: [self.pins[a].width, self.pins[b].width],
                parallel: false,
            }
        } else {
            Transfer {
                start: offset,
                width: [width; 2],
                parallel: true,
            }
        };
        self.push_edge(a, b, kind, transfer);
    }
    fn push_edge(&mut self, a: Pin, b: Pin, kind: Relation, transfer: Transfer) {
        let id = self.edges.len();
        self.edges.push(Edge {
            a,
            b,
            kind,
            transfer,
        });
        self.down[a].push(id);
        self.up[b].push(id);
    }
    fn sheet(&mut self, p: &Project, root: &Project, path: &[Id], stack: &mut BTreeSet<String>) {
        let mut lookup = BTreeMap::new();
        for (&id, inst) in &p.instances {
            let owner = p
                .logic_owner(id)
                .map(|o| append(path, o))
                .unwrap_or_else(|| path.to_vec());
            let block = append(&owner, id);
            self.roles.insert(block.clone(), p.block_role(id));
            self.names
                .insert(block.clone(), p.display_name(id).into_owned());
            for port in &p.definitions[&inst.definition].ports {
                let n = self.pins.len();
                if p.definitions[&inst.definition].boundary_output.is_some() {
                    self.interface_pins.insert(n);
                }
                lookup.insert(
                    End {
                        instance: id,
                        port: port.id,
                    },
                    n,
                );
                self.ports.entry(block.clone()).or_default().push(n);
                self.ids.insert((block.clone(), port.id), n);
                self.pins.push(Port {
                    block: block.clone(),
                    id: port.id,
                    name: port.name.clone(),
                    output: port.output,
                    width: port.width,
                });
                self.down.push(vec![]);
                self.up.push(vec![]);
            }
        }
        // An audit stores the complete influence relation explicitly. Inferring
        // edges from its deliberately opaque blocks would introduce false paths.
        if root.audit.is_some() {
            for (&id, inst) in &p.instances {
                if let Some(key) = &p.definitions[&inst.definition].rtl_type {
                    if let Some(child) = p.modules.get(key).or_else(|| root.modules.get(key)) {
                        if stack.insert(key.clone()) {
                            self.sheet(child, root, &append(path, id), stack);
                            stack.remove(key);
                        }
                    }
                }
            }
            return;
        }
        for w in &p.connections {
            let a = p.boundary_end(w.from, w.to.instance);
            let b = p.boundary_end(w.to, w.from.instance);
            if let (Some(&a), Some(&b)) = (lookup.get(&a), lookup.get(&b)) {
                self.edge(
                    a,
                    b,
                    Relation::Wire,
                    [w.source_lsb, 0],
                    w.width
                        .min(w.available_width(self.pins[a].width, self.pins[b].width)),
                );
            }
        }
        for (&id, inst) in &p.instances {
            let d = &p.definitions[&inst.definition];
            if d.boundary_output.is_some() || p.logic_blocks.contains_key(&id) {
                continue;
            }
            let block = append(path, id);
            if let Some((key, child)) = d.rtl_type.as_ref().and_then(|k| {
                p.modules
                    .get(k)
                    .or_else(|| root.modules.get(k))
                    .map(|c| (k, c))
            }) {
                if !stack.insert(key.clone()) {
                    continue;
                }
                self.sheet(child, root, &block, stack);
                stack.remove(key);
                for pp in &d.ports {
                    let end = End {
                        instance: id,
                        port: pp.id,
                    };
                    let outer = lookup[&end];
                    for e in crate::review::boundary(p, end, child) {
                        let inner = self.ids[&(append(&block, e.instance), e.port)];
                        let cp = child.port(e).unwrap();
                        let lo = pp.rtl_span.as_ref().unwrap().1;
                        let ci = cp.rtl_span.as_ref().unwrap().1;
                        let start = lo.max(ci);
                        let len =
                            (lo + usize::from(pp.width)).min(ci + usize::from(cp.width)) - start;
                        let offsets = [(start - lo) as u16, (start - ci) as u16];
                        if pp.output {
                            self.edge(
                                inner,
                                outer,
                                Relation::Boundary,
                                [offsets[1], offsets[0]],
                                len as u16,
                            )
                        } else {
                            self.edge(outer, inner, Relation::Boundary, offsets, len as u16)
                        }
                    }
                }
                self.complete_boundary(&block);
            } else {
                let lanes = lanes::Lanes::new(d);
                let relation = if d.kind == crate::model::Kind::Module {
                    Relation::Incomplete
                } else {
                    Relation::Logic
                };
                let pin = |port| lookup[&End { instance: id, port }];
                for a in d.ports.iter().filter(|p| !p.output) {
                    for b in d.ports.iter().filter(|p| p.output) {
                        match lanes.as_ref().map(|l| l.mapping(a, b)) {
                            Some(lanes::Mapping::Disjoint) => (),
                            Some(lanes::Mapping::Parallel(t)) => {
                                self.push_edge(pin(a.id), pin(b.id), relation, t)
                            }
                            Some(lanes::Mapping::Ranges(ranges)) => {
                                for t in ranges {
                                    self.push_edge(pin(a.id), pin(b.id), relation, t);
                                }
                            }
                            _ => self.edge(pin(a.id), pin(b.id), relation, [0, 0], 1),
                        }
                    }
                }
            }
        }
        for (&host, g) in &p.logic_blocks {
            self.virtual_groups.insert(append(path, host));
            for (&id, ends) in &g.bindings {
                let Some(&outer) = lookup.get(&End {
                    instance: host,
                    port: id,
                }) else {
                    continue;
                };
                for e in ends {
                    if let Some(&inner) = lookup.get(e) {
                        let (a, b) = if self.pins[outer].output {
                            (inner, outer)
                        } else {
                            (outer, inner)
                        };
                        self.edge(
                            a,
                            b,
                            Relation::Boundary,
                            [0, 0],
                            self.pins[a].width.min(self.pins[b].width),
                        );
                    }
                }
            }
            self.complete_boundary(&append(path, host));
        }
    }
    // Only a branch that actually reaches a dead end justifies widening its input.
    fn complete_boundary(&mut self, block: &Path) {
        let local = self.ports.get(block).cloned().unwrap_or_default();
        for input in local
            .iter()
            .copied()
            .filter(|&p| !self.pins[p].output)
            .collect::<Vec<_>>()
        {
            let mut todo = vec![input];
            let mut seen = BTreeSet::new();
            let mut dead = false;
            let mut reached = BTreeSet::new();
            while let Some(n) = todo.pop() {
                if !seen.insert(n) {
                    continue;
                }
                if n != input && self.pins[n].block == *block {
                    reached.insert(n);
                    continue;
                }
                if let Some(outputs) = self.summaries.get(&n) {
                    if outputs.is_empty() {
                        dead = true;
                        break;
                    }
                    todo.extend(outputs);
                    continue;
                }
                let mut any = false;
                for &e in &self.down[n] {
                    let edge = &self.edges[e];
                    if self.pins[edge.b].block.starts_with(block) {
                        any = true;
                        todo.push(edge.b);
                    }
                }
                if !any {
                    dead = true;
                    break;
                }
            }
            if dead {
                for &out in &local {
                    if self.pins[out].output {
                        reached.insert(out);
                        self.edge(input, out, Relation::Incomplete, [0, 0], 1);
                    }
                }
            }
            self.summaries.insert(input, reached.into_iter().collect());
        }
    }

    fn walk(
        &self,
        start: Pin,
        reverse: bool,
        stop: Option<Pin>,
        allow: Option<&BTreeSet<(Pin, u16)>>,
        cancel: &AtomicBool,
    ) -> (BTreeSet<(Pin, u16)>, ResultSet) {
        let mut todo = VecDeque::new();
        let mut seen = BTreeSet::new();
        let mut result = ResultSet::default();
        let mut expanded = BTreeSet::new();
        for bit in 0..self.pins[start].width {
            if allow.is_none_or(|s| s.contains(&(start, bit))) {
                todo.push_back((start, bit));
            }
        }
        while let Some((n, bit)) = todo.pop_front() {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            if !seen.insert((n, bit)) {
                continue;
            }
            result.pins.insert(n);
            if Some(n) == stop {
                continue;
            }
            for &i in if reverse { &self.up[n] } else { &self.down[n] } {
                let e = &self.edges[i];
                let next = if reverse { e.a } else { e.b };
                if stop.is_some() && next == start {
                    continue;
                }
                let Some(bits) = e.transfer.destinations(bit, reverse) else {
                    continue;
                };
                if !e.transfer.parallel && !expanded.insert(i) {
                    continue;
                }
                for b in bits {
                    if allow.is_none_or(|s| s.contains(&(next, b))) {
                        result.edges.insert(i);
                        if !seen.contains(&(next, b)) {
                            todo.push_back((next, b));
                        }
                    }
                }
            }
        }
        (seen, result)
    }
    #[cfg(test)]
    pub fn query(&self, from: Pin, to: Option<Pin>) -> ResultSet {
        self.query_task(from, to, &AtomicBool::new(false))
    }
    pub fn query_task(&self, from: Pin, to: Option<Pin>, cancel: &AtomicBool) -> ResultSet {
        let allow = to.map(|t| self.walk(t, true, Some(from), None, cancel).0);
        self.walk(from, false, to, allow.as_ref(), cancel).1
    }
    pub fn inside_at(&self, e: &Edge, pin: Pin) -> bool {
        if matches!(e.kind, Relation::Logic | Relation::Incomplete) {
            return true;
        }
        let other = if e.a == pin { e.b } else { e.a };
        let block = &self.pins[pin].block;
        let peer = &self.pins[other].block;
        peer.len() > block.len() && peer.starts_with(block)
    }
    pub fn neighbors(&self, n: Pin, inside: bool) -> impl Iterator<Item = usize> + '_ {
        self.down[n]
            .iter()
            .chain(&self.up[n])
            .copied()
            .filter(move |&i| {
                let e = &self.edges[i];
                matches!(e.kind, Relation::Wire | Relation::Boundary)
                    && self.inside_at(e, n) == inside
            })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Kind;
    fn pin(p: &mut Project, i: Id, out: bool) -> End {
        End {
            instance: i,
            port: p.add_port(i, out),
        }
    }
    #[test]
    fn a_dead_branch_widens_only_its_own_input_and_query_prunes_other_routes() {
        let mut p = Project::empty();
        let host = p.place(Kind::Combi, [0., 0.]);
        p.logic_blocks.insert(host, Default::default());
        let a = pin(&mut p, host, false);
        let b = pin(&mut p, host, false);
        let x = pin(&mut p, host, true);
        let y = pin(&mut p, host, true);
        let gate = p.place(Kind::Combi, [0., 0.]);
        let ai = pin(&mut p, gate, false);
        let xo = pin(&mut p, gate, true);
        let seq = p.place(Kind::Sequential, [0., 0.]);
        let bi = pin(&mut p, seq, false);
        let yo = pin(&mut p, seq, true);
        let dead = p.place(Kind::Combi, [0., 0.]);
        let di = pin(&mut p, dead, false);
        p.configure_logic(host, BTreeSet::from([gate, seq, dead]))
            .unwrap();
        p.logic_blocks.get_mut(&host).unwrap().bindings = BTreeMap::from([
            (a.port, vec![ai, di]),
            (b.port, vec![bi]),
            (x.port, vec![xo]),
            (y.port, vec![yo]),
        ]);
        let g = Graph::build(&p);
        let idx = |e: End| g.ids[&(vec![host], e.port)];
        let r = g.query(idx(a), None);
        assert!(r.pins.contains(&idx(x)) && r.pins.contains(&idx(y)));
        let path = g.query(idx(a), Some(idx(y)));
        assert!(!path.pins.contains(&idx(x)));
        assert!(path
            .edges
            .iter()
            .any(|&i| g.edges[i].kind == Relation::Incomplete));
        assert!(g.query(idx(b), Some(idx(x))).pins.is_empty());
        assert_eq!(g.neighbors(idx(a), true).count(), 2);
        assert_eq!(g.neighbors(idx(a), false).count(), 0);
    }
    #[test]
    fn manual_group_keeps_wires_and_member_ids_and_neighbor_sides() {
        let mut p = Project::example();
        let w = p.connections[0].clone();
        let host = p.place(Kind::Combi, [0., 0.]);
        p.logic_blocks.insert(host, Default::default());
        p.configure_logic(host, BTreeSet::from([w.to.instance]))
            .unwrap();
        let (_, outer) = p.display_wire(&w).unwrap();
        assert_eq!(outer.instance, host);
        let round: Project = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        round.validate().unwrap();
        let g = Graph::build(&round);
        let id = g.ids[&(vec![host], outer.port)];
        assert!(g
            .neighbors(id, false)
            .any(|e| g.edges[e].kind == Relation::Wire));
        assert!(g
            .neighbors(id, true)
            .any(|e| g.edges[e].kind == Relation::Boundary));
        p.dissolve_logic(host).unwrap();
        assert!(p.connections.contains(&w));
        assert!(p.instances.contains_key(&w.to.instance));
    }
    #[test]
    fn disconnected_port_and_disjoint_bus_slices_do_not_match() {
        let mut g = Graph::default();
        for (i, width) in [1, 2, 1].into_iter().enumerate() {
            g.pins.push(Port {
                block: vec![i as Id],
                id: i as Id,
                name: String::new(),
                output: false,
                width,
            });
            g.up.push(vec![]);
            g.down.push(vec![]);
        }
        g.edge(0, 1, Relation::Boundary, [0, 0], 1);
        g.edge(1, 2, Relation::Boundary, [1, 0], 1);
        assert!(g.query(0, Some(2)).pins.is_empty());
    }
}
