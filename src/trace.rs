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
    local_only: bool,
    limits: crate::trace_settings::Limits,
    pub shared_io: BTreeSet<Pin>,
    pub stopped: BTreeSet<Path>,
    pub failed: BTreeSet<Path>,
    pub stages: BTreeMap<usize, crate::logic_block::Stage>,
    pub input_roles: BTreeMap<Pin, &'static str>,
    pub uncertain_fanin: BTreeSet<Pin>,
    pub interface_pins: BTreeSet<Pin>,
    pub labels: Vec<String>,
    pub virtual_groups: BTreeSet<Path>,
    pub roles: BTreeMap<Path, crate::model::BlockRole>,
    pub borders: BTreeMap<Path,[u8;3]>,
    pub names: BTreeMap<Path, String>,
    pub pins: Vec<Port>,
    pub ports: BTreeMap<Path, Vec<Pin>>,
    pub ids: BTreeMap<(Path, Id), Pin>,
    pub edges: Vec<Edge>,
    pub down: Vec<Vec<usize>>,
    pub up: Vec<Vec<usize>>,
}
pub struct Port {
    pub rtl_range: Option<[i64; 2]>,
    pub real_type: Option<crate::model::RealType>,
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
    Influence,
    PossibleInfluence,
    Conservative,
    BlackBox,
}
impl Relation {
    pub fn uncertain(self) -> bool {
        matches!(
            self,
            Self::PossibleInfluence | Self::Conservative | Self::BlackBox
        )
    }
    pub fn evidence(self) -> &'static str {
        match self {
            Self::BlackBox => "black_box",
            Self::PossibleInfluence | Self::Conservative => "conservative",
            _ => "confirmed",
        }
    }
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
    pub blocked: BTreeSet<Path>,
    // UI-only known wires ending at a gap. They cannot prove reachability.
    pub prefix: Option<Box<ResultSet>>,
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
        Self::with_limits(root, crate::trace_settings::Limits::load())
    }
    pub(crate) fn with_limits(root: &Project, limits: crate::trace_settings::Limits) -> Self {
        Self::build_mode(root, root, false, limits)
    }
    #[cfg(test)]
    pub(crate) fn local(p: &Project) -> Self {
        Self::import_sheet(p, &Project::empty())
    }
    /// Traverse only analysis regions. Real child modules remain external endpoints.
    pub(crate) fn import_sheet(sheet: &Project, regions: &Project) -> Self {
        Self::build_mode(sheet, regions, true, Default::default())
    }
    fn build_mode(
        root: &Project,
        library: &Project,
        local_only: bool,
        limits: crate::trace_settings::Limits,
    ) -> Self {
        let mut g = Self {
            local_only,
            limits,
            ..Self::default()
        };
        g.audit = root.audit.is_some();
        g.roles.insert(
            vec![],
            crate::model::BlockRole::Design(crate::model::Kind::Module),
        );
        g.names.insert(vec![], root.name.clone());
        g.sheet(root, library, &[], &mut BTreeSet::new());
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
        // Completeness is separate from evidence for each individual arc.
        let mut queue: VecDeque<_> = g
            .edges
            .iter()
            .filter(|e| e.kind.uncertain())
            .map(|e| e.b)
            .collect();
        for path in &g.stopped {
            for &n in g.ports.get(path).into_iter().flatten() {
                if g.pins[n].output {
                    queue.extend(g.down[n].iter().map(|&i| g.edges[i].b));
                }
            }
        }
        if !g.audit {
            queue.extend((0..g.pins.len()).filter(|&n| {
                if g.pins[n].output {
                    return false;
                }
                let edges = &g.up[n];
                edges.is_empty()
                    || (edges.len() == 1 && g.edges[edges[0]].transfer.width[1] < g.pins[n].width)
            }));
        }
        while let Some(n) = queue.pop_front() {
            if g.uncertain_fanin.insert(n) {
                queue.extend(g.down[n].iter().map(|&i| g.edges[i].b));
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
        let transfer = if matches!(
            kind,
            Relation::Logic | Relation::Conservative | Relation::BlackBox
        ) {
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
            if p.definitions[&inst.definition].removed() {
                continue;
            }
            let owner = p
                .logic_owner(id)
                .map(|o| append(path, o))
                .unwrap_or_else(|| path.to_vec());
            let block = append(&owner, id);
            self.roles.insert(block.clone(), p.block_role(id));
            if self.audit {
                let d = &p.definitions[&inst.definition];
                if d.trace_blocked || d.review_boundary.is_some_and(|b| b.limited) {
                    self.stopped.insert(block.clone());
                    if d.trace_blocked {
                        self.failed.insert(block.clone());
                    }
                }
            }
            if let Some(&color) = p.review.borders.get(&id) {
                self.borders.insert(block.clone(), color);
            }
            self.names
                .insert(block.clone(), p.display_name(id).into_owned());
            for port in &p.definitions[&inst.definition].ports {
                let n = self.pins.len();
                if port.shared_io() {
                    self.shared_io.insert(n);
                }
                if self.audit && port.review_incomplete {
                    self.uncertain_fanin.insert(n);
                }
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
                    rtl_range: port.rtl_range.map(|_| port.bounds()),
                    real_type: port.real_type,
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
        let mut nets = BTreeMap::<Pin, Vec<(Pin, u16, u16)>>::new();
        let shared = p
            .definitions
            .values()
            .any(|d| d.ports.iter().any(|q| q.shared_io()));
        for w in &p.connections {
            let a = p.boundary_end(w.from, w.to.instance);
            let b = p.boundary_end(w.to, w.from.instance);
            if let (Some(&a), Some(&b)) = (lookup.get(&a), lookup.get(&b)) {
                let width = w
                    .width
                    .min(w.available_width(self.pins[a].width, self.pins[b].width));
                // A parent pad is represented by two interface endpoints.
                // It cannot be its own external driver.
                let echo = shared
                    && self.interface_pins.contains(&a)
                    && self.interface_pins.contains(&b)
                    && p.port(w.from)
                        .and_then(|p| p.rtl_span.as_ref())
                        .zip(p.port(w.to).and_then(|p| p.rtl_span.as_ref()))
                        .is_some_and(|((src, _), (dst, _))| {
                            src.strip_suffix(" (input)")
                                .is_some_and(|name| Some(name) == dst.strip_suffix(" (output)"))
                        });
                if !echo {
                    self.edge(a, b, Relation::Wire, [w.source_lsb, 0], width);
                }
                if shared {
                    nets.entry(a).or_default().push((b, w.source_lsb, width));
                }
            }
        }
        // Shared inouts have no internal influence arcs. Project the other
        // physical peers directly, intersecting only matching bus slices.
        for (anchor, loads) in nets {
            for &(pin, start, len) in &loads {
                if !self.shared_io.contains(&pin) {
                    continue;
                }
                if self.shared_io.contains(&anchor) {
                    self.edge(pin, anchor, Relation::Wire, [0, start], len);
                }
                for &(other, offset, width) in &loads {
                    if pin == other {
                        continue;
                    }
                    let lo = start.max(offset);
                    let hi = start.saturating_add(len).min(offset.saturating_add(width));
                    if hi > lo {
                        self.edge(
                            pin,
                            other,
                            Relation::Wire,
                            [lo - start, lo - offset],
                            hi - lo,
                        );
                    }
                }
            }
        }
        for (&id, inst) in &p.instances {
            let d = &p.definitions[&inst.definition];
            if self.local_only
                && d.kind == crate::model::Kind::Module
                && !d
                    .rtl_type
                    .as_ref()
                    .is_some_and(|k| root.modules.contains_key(k))
            {
                continue;
            }
            if d.removed() || d.boundary_output.is_some() || p.logic_blocks.contains_key(&id) {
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
                    if pp.shared_io() {
                        continue;
                    }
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
            } else {
                let lanes = lanes::Lanes::new(d);
                let ty = d.rtl_type.as_deref().unwrap_or_default();
                let relation = if ty.starts_with("SIW_analog_conservative_")
                    || ty.starts_with("SIW_analog_state_")
                {
                    Relation::Conservative
                } else if ty
                    .strip_prefix("SIW_analog_")
                    .is_some_and(|s| s.parse::<usize>().is_ok())
                {
                    Relation::Logic
                } else if d.kind == crate::model::Kind::Module {
                    // A user module with only ports has no internal path.
                    // Imported opaque cells retain their type but have no sheet.
                    if ty.is_empty() {
                        continue;
                    }
                    if self.limits.stop(d) {
                        self.stopped.insert(block.clone());
                        if d.trace_blocked {
                            self.failed.insert(block.clone());
                        }
                        for port in d.ports.iter().filter(|p| p.output) {
                            self.uncertain_fanin.insert(
                                lookup[&End {
                                    instance: id,
                                    port: port.id,
                                }],
                            );
                        }
                        continue;
                    }
                    Relation::BlackBox
                } else {
                    Relation::Conservative
                };
                let pin = |port| lookup[&End { instance: id, port }];
                for a in d.ports.iter().filter(|p| !p.output && !p.shared_io()) {
                    if lanes.is_some() {
                        if let Some((name, _)) = &a.rtl_span {
                            let role = match name.as_str() {
                                "CLK" => "clock",
                                "ARST" | "SRST" | "CLR" => "reset",
                                "SET" => "set",
                                "EN" | "ALOAD" => "enable",
                                "S" => "select",
                                "B" if matches!(ty, "$shl" | "$shr" | "$sshl" | "$sshr") => "shift",
                                "A" | "B" | "D" | "AD" => "data",
                                _ => "unknown",
                            };
                            self.input_roles.insert(pin(a.id), role);
                        }
                    }
                    for b in d.ports.iter().filter(|p| p.output && !p.shared_io()) {
                        match lanes.as_ref().map(|l| l.mapping(a, b)) {
                            Some(lanes::Mapping::Disjoint) => (),
                            Some(lanes::Mapping::Parallel(t)) => {
                                self.push_edge(pin(a.id), pin(b.id), Relation::Logic, t)
                            }
                            Some(lanes::Mapping::Ranges(ranges)) => {
                                for t in ranges {
                                    self.push_edge(pin(a.id), pin(b.id), Relation::Conservative, t);
                                }
                            }
                            _ => {
                                let control = lanes.is_some()
                                    && a.width == 1
                                    && a.rtl_span.as_ref().is_some_and(|(n, _)| {
                                        matches!(
                                            n.as_str(),
                                            "CLK" | "EN" | "ARST" | "SRST" | "ALOAD" | "S"
                                        )
                                    });
                                self.edge(
                                    pin(a.id),
                                    pin(b.id),
                                    if control { Relation::Logic } else { relation },
                                    [0, 0],
                                    1,
                                )
                            }
                        }
                    }
                }
            }
        }
        // Follow only explicit boundary bindings. A dead branch must not
        // introduce dependencies on unrelated outputs of this container.
        for (&host, g) in &p.logic_blocks {
            self.virtual_groups.insert(append(path, host));
            for link in g.paths.iter().flatten() {
                let pin = |port| {
                    lookup
                        .get(&End {
                            instance: host,
                            port,
                        })
                        .copied()
                };
                for &to in &link.to {
                    if let (Some(a), Some(b)) = (pin(link.from), pin(to)) {
                        if link.transfer.fits(self.pins[a].width, self.pins[b].width) {
                            self.stages.insert(self.edges.len(), link.stage);
                            if link.stage != crate::logic_block::Stage::Combi {
                                let label = link.stage.label();
                                self.input_roles
                                    .entry(a)
                                    .and_modify(|v| {
                                        if *v != label {
                                            *v = "multiple FF roles"
                                        }
                                    })
                                    .or_insert(label);
                            }
                            self.push_edge(
                                a,
                                b,
                                if link.uncertain {
                                    Relation::Conservative
                                } else {
                                    Relation::Logic
                                },
                                link.transfer,
                            );
                        }
                    }
                }
            }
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
        }
    }
    fn walk(
        &self,
        start: Pin,
        bits: std::ops::Range<u16>,
        reverse: bool,
        probe: bool,
        stop: Option<Pin>,
        allow: Option<&BTreeSet<(Pin, u16)>>,
        cancel: &AtomicBool,
    ) -> (BTreeSet<(Pin, u16)>, ResultSet) {
        let mut todo = VecDeque::new();
        let mut seen = BTreeSet::new();
        let mut result = ResultSet::default();
        let mut expanded = BTreeSet::new();
        for bit in bits {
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
            if Some(n) == stop || (n != start && self.shared_io.contains(&n)) {
                continue;
            }
            // Probe only for gaps. Never add synthetic edges to the actual route.
            let pin = &self.pins[n];
            if pin.output == reverse
                && self.stopped.contains(&pin.block)
                && result.blocked.insert(pin.block.clone())
                && probe
                && reverse
            {
                for &other in &self.ports[&pin.block] {
                    if !self.pins[other].output {
                        todo.extend((0..self.pins[other].width).map(|b| (other, b)));
                    }
                }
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
        self.query_bits(from, to, None, None, cancel)
    }
    pub fn query_bits(
        &self,
        from: Pin,
        to: Option<Pin>,
        source: Option<std::ops::Range<u16>>,
        sink: Option<std::ops::Range<u16>>,
        cancel: &AtomicBool,
    ) -> ResultSet {
        let start = source.unwrap_or(0..self.pins[from].width);
        let Some(t) = to else {
            return self.walk(from, start, false, false, None, None, cancel).1;
        };
        let end = sink.unwrap_or(0..self.pins[t].width);
        let (allow, reverse) = self.walk(t, end.clone(), true, false, Some(from), None, cancel);
        let mut route = self
            .walk(from, start.clone(), false, false, to, Some(&allow), cancel)
            .1;
        if !reverse.blocked.is_empty() && !cancel.load(Ordering::Relaxed) {
            // A stopped branch elsewhere in the design must not make a negative
            // result inconclusive. Require a bit-compatible path from both ends.
            let possible = self.walk(t, end, true, true, Some(from), None, cancel).0;
            let mut prefix = self
                .walk(from, start, false, false, to, Some(&possible), cancel)
                .1;
            if !prefix.blocked.is_empty() {
                route.blocked = std::mem::take(&mut prefix.blocked);
                route.prefix = Some(Box::new(prefix));
            }
        }
        route
    }
    pub fn outcome(&self, r: &ResultSet) -> &'static str {
        if r.pins.is_empty() {
            if r.blocked.is_empty() {
                "No path found"
            } else {
                "Inconclusive · Trace blocked"
            }
        } else if !r.blocked.is_empty() {
            "Path found · Incomplete analysis"
        } else if r.edges.iter().any(|&i| self.edges[i].kind.uncertain()) {
            "Path found · Conservative"
        } else if r.pins.iter().any(|p| self.uncertain_fanin.contains(p)) {
            "Path found · Incomplete analysis"
        } else {
            "Path found"
        }
    }
    pub fn inside_at(&self, e: &Edge, pin: Pin) -> bool {
        if matches!(
            e.kind,
            Relation::Logic | Relation::Conservative | Relation::BlackBox
        ) {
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
    fn contracted_json_restores_only_declared_paths() {
        let mut p = Project::empty();
        let id = p.place_logic_block([0.; 2]);
        let from = pin(&mut p, id, false).port;
        let to = pin(&mut p, id, true).port;
        let other = pin(&mut p, id, true).port;
        p.logic_blocks.get_mut(&id).unwrap().paths = Some(vec![crate::logic_block::LogicPath {
            from,
            to: vec![to],
            transfer: Transfer {
                start: [0; 2],
                width: [1; 2],
                parallel: true,
            },
            stage: crate::logic_block::Stage::Clock,
            uncertain: false,
        }]);
        let saved = Project::decode(&serde_json::to_vec(&p).unwrap()).unwrap();
        let g = Graph::build(&saved);
        let n = |port| g.ids[&(vec![id], port)];
        assert_eq!(
            g.query(n(from), None).pins,
            BTreeSet::from([n(from), n(to)])
        );
        assert_eq!(g.input_roles[&n(from)], "FF clock");
        assert!(g.up[n(other)].is_empty());
        p.logic_blocks.get_mut(&id).unwrap().paths.as_mut().unwrap()[0]
            .transfer
            .width = [2; 2];
        assert!(p.validate().is_err());
    }
    #[test]
    fn empty_module_and_logic_block_stop_even_with_wires_on_both_sides() {
        for group in [false, true] {
            let mut p = Project::empty();
            let src = p.place(Kind::Module, [0., 0.]);
            let dst = p.place(Kind::Module, [400., 0.]);
            let host = if group {
                p.place_logic_block([200., 0.])
            } else {
                p.place(Kind::Module, [200., 0.])
            };
            let a = pin(&mut p, src, true);
            let b = pin(&mut p, host, false);
            let c = pin(&mut p, host, true);
            let d = pin(&mut p, dst, false);
            p.connect(a, b).unwrap();
            p.connect(c, d).unwrap();
            let saved = Project::decode(&serde_json::to_vec(&p).unwrap()).unwrap();
            let g = Graph::build(&saved);
            let idx = |e: End| g.ids[&(vec![e.instance], e.port)];
            assert_eq!(g.query(idx(a), None).pins, BTreeSet::from([idx(a), idx(b)]));
            assert!(g.query(idx(a), Some(idx(d))).pins.is_empty());
            assert!(g.query(idx(c), Some(idx(d))).pins.contains(&idx(d)));
            assert!(g.up[idx(c)].is_empty());
        }
    }
    #[test]
    fn dead_branch_stops_without_widening_the_remaining_routes() {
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
        assert!(r.pins.contains(&idx(x)));
        assert!(r.pins.contains(&g.ids[&(vec![host, dead], di.port)]));
        assert!(!r.pins.contains(&idx(y)));
        assert!(g.query(idx(a), Some(idx(y))).pins.is_empty());
        assert!(g.query(idx(b), Some(idx(y))).pins.contains(&idx(y)));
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
                rtl_range: None,
                real_type: None,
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
