//! Read-only projection of engine boundary connectors onto occurrence ports.
use crate::trace::{Graph, Pin, Relation, ResultSet};
use std::collections::BTreeSet;

#[derive(Clone, Copy)]
struct Binding {
    pin: Pin,
    inner: u32,
    outer: u32,
    width: u32,
    bridge: Option<usize>,
}
pub(super) struct Link {
    pub pins: [Pin; 2],
    pub inside: [bool; 2],
    pub kind: Relation,
    pub stage: Option<crate::logic_block::Stage>,
    pub ranges: Option<[[u32; 2]; 2]>,
    bridges: [Option<usize>; 2],
    raw_pins: [Pin; 2],
}
pub(super) struct DisplayMap {
    bindings: Vec<Vec<Binding>>,
    pub links: Vec<Link>,
    raw_links: Vec<Vec<usize>>,
    pub neighbors: Vec<[Vec<usize>; 2]>,
    pub labels: Vec<String>,
}
pub(super) fn owner(g: &Graph, n: Pin) -> &[crate::model::Id] {
    let path = &g.pins[n].block;
    if g.interface_pins.contains(&n) {
        &path[..path.len() - 1]
    } else {
        path
    }
}
pub(super) fn output(g: &Graph, n: Pin) -> bool {
    g.pins[n].output ^ g.interface_pins.contains(&n)
}

impl DisplayMap {
    pub fn new(g: &Graph) -> Self {
        let mut map = Self {
            bindings: vec![vec![]; g.pins.len()],
            raw_links: vec![vec![]; g.edges.len()],
            neighbors: vec![Default::default(); g.pins.len()],
            links: vec![],
            labels: g.labels.clone(),
        };
        let mut folded = BTreeSet::new();
        for &n in &g.interface_pins {
            map.labels[n] = format!("{}.{}", g.path_name(&owner(g, n).to_vec()), g.pins[n].name);
            for &i in g.up[n].iter().chain(&g.down[n]) {
                let e = &g.edges[i];
                let (peer, rev) = if e.a == n { (e.b, 0) } else { (e.a, 1) };
                if e.kind != Relation::Boundary || g.pins[peer].block != owner(g, n) {
                    continue;
                }
                let s = e.span().unwrap();
                map.bindings[n].push(Binding {
                    pin: peer,
                    inner: s[rev] as u32,
                    outer: s[1 - rev] as u32,
                    width: s[2] as u32,
                    bridge: Some(i),
                });
                folded.insert(i);
            }
        }
        for (n, b) in map.bindings.iter_mut().enumerate() {
            if b.is_empty() {
                b.push(Binding {
                    pin: n,
                    inner: 0,
                    outer: 0,
                    width: g.pins[n].width as u32,
                    bridge: None,
                });
            }
        }
        for (i, e) in g.edges.iter().enumerate() {
            if folded.contains(&i) {
                continue;
            }
            for a in &map.bindings[e.a] {
                for b in &map.bindings[e.b] {
                    let ranges = if let Some([x, y, w]) = e.span() {
                        let (x, y) = (x as u32, y as u32);
                        let first = a.inner.saturating_sub(x).max(b.inner.saturating_sub(y));
                        let end = (w as u32)
                            .min((a.inner + a.width).saturating_sub(x))
                            .min((b.inner + b.width).saturating_sub(y));
                        if first >= end {
                            continue;
                        }
                        Some([
                            [a.outer + x + first - a.inner, end - first],
                            [b.outer + y + first - b.inner, end - first],
                        ])
                    } else if g.audit || g.stages.contains_key(&i) {
                        let overlap = |side: usize, binding: &Binding| {
                            let start = u32::from(e.transfer.start[side]);
                            let lo = start.max(binding.inner);
                            let hi = (start + u32::from(e.transfer.width[side]))
                                .min(binding.inner + binding.width);
                            (lo < hi).then(|| [binding.outer + lo - binding.inner, hi - lo])
                        };
                        let (Some(left), Some(right)) = (overlap(0, a), overlap(1, b)) else {
                            continue;
                        };
                        Some([left, right])
                    } else {
                        None
                    };
                    let inside = [
                        g.interface_pins.contains(&e.a) || g.inside_at(e, e.a),
                        g.interface_pins.contains(&e.b) || g.inside_at(e, e.b),
                    ];
                    let id = map.links.len();
                    map.raw_links[i].push(id);
                    if matches!(
                        e.kind,
                        Relation::Boundary
                            | Relation::Wire
                            | Relation::Influence
                            | Relation::PossibleInfluence
                    ) {
                        map.neighbors[a.pin][usize::from(inside[0])].push(id);
                        map.neighbors[b.pin][usize::from(inside[1])].push(id);
                    }
                    map.links.push(Link {
                        pins: [a.pin, b.pin],
                        inside,
                        kind: e.kind,
                        stage: g.stages.get(&i).copied(),
                        ranges,
                        raw_pins: [e.a, e.b],
                        bridges: [a.bridge, b.bridge],
                    });
                }
            }
        }
        map
    }
    pub fn pins(&self, n: Pin) -> impl Iterator<Item = Pin> + '_ {
        self.bindings[n].iter().map(|b| b.pin)
    }
    // Port direction alone cannot distinguish the two faces of a boundary
    // or the endpoints of a contracted review link. Follow the directed link.
    pub fn adjacent(&self, n: Pin, driver: bool) -> impl Iterator<Item = usize> + '_ {
        self.neighbors[n]
            .iter()
            .flatten()
            .copied()
            .filter(move |&i| self.links[i].pins[usize::from(driver)] == n)
    }
    pub fn selectable(&self, n: Pin) -> bool {
        self.bindings[n][0].pin == n
    }
    pub fn result(&self, raw: &ResultSet, endpoints: &BTreeSet<Pin>) -> ResultSet {
        let mut result = ResultSet::default();
        for &n in &raw.pins {
            if self.selectable(n) {
                result.pins.insert(n);
            }
        }
        for &i in &raw.edges {
            for &id in &self.raw_links[i] {
                let link = &self.links[id];
                if link.bridges.iter().enumerate().all(|(side, bridge)| {
                    bridge.is_none_or(|b| {
                        raw.edges.contains(&b) || endpoints.contains(&link.raw_pins[side])
                    })
                }) {
                    result.edges.insert(id);
                    result.pins.extend(link.pins);
                }
            }
        }
        result
    }
    pub fn range(&self, g: &Graph, n: Pin, lsb: u32, width: u32) -> String {
        let name = &g.pins[n].name;
        if let Some([l, r]) = g.pins[n].rtl_range {
            let base = name.rsplit_once('[').map_or(name.as_str(), |x| x.0);
            let step = if l < r { -1 } else { 1 };
            let low = r + step * i64::from(lsb);
            return if width == 1 {
                format!("{base}[{low}]")
            } else {
                format!("{base}[{}:{low}]", low + step * (i64::from(width) - 1))
            };
        }
        if width == u32::from(g.pins[n].width) && lsb == 0 {
            return name.clone();
        }
        let (base, offset) = name
            .strip_suffix(']')
            .and_then(|v| v.rsplit_once('['))
            .and_then(|(base, bits)| {
                let low = bits.rsplit(':').next()?.parse::<u32>().ok()?;
                Some((base, low))
            })
            .unwrap_or((name, 0));
        let low = offset + lsb;
        if width == 1 {
            format!("{base}[{low}]")
        } else {
            format!("{base}[{}:{low}]", low + width - 1)
        }
    }
    pub fn endpoint(&self, g: &Graph, n: Pin) -> String {
        self.bindings[n]
            .iter()
            .map(|b| {
                format!(
                    "{}.{}",
                    g.path_name(&owner(g, b.pin).to_vec()),
                    self.range(g, b.pin, b.outer, b.width)
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    }
    pub fn link_label(&self, g: &Graph, link: &Link, side: usize) -> String {
        let n = link.pins[side];
        if let Some(ranges) = link.ranges {
            format!(
                "{}.{}",
                g.path_name(&owner(g, n).to_vec()),
                self.range(g, n, ranges[side][0], ranges[side][1])
            )
        } else {
            self.labels[n].clone()
        }
    }
}
