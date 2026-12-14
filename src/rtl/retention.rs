//! Keep source-level review markers apart from the optimized connectivity.
//! Yosys bit IDs are local to each export. Only compare names within a module.
use super::{Bit, Module, Netlist};
use crate::model::{Kind, Project};
use std::collections::BTreeSet;

pub(super) struct Removed {
    name: String,
    width: usize,
    ff: bool,
}
fn registers(m: &Module) -> BTreeSet<&Bit> {
    m.cells
        .values()
        .filter(|c| c.ty.starts_with('$') && c.ty.contains("dff"))
        .filter_map(|c| c.connections.get("Q"))
        .flatten()
        .filter(|b| matches!(b, Bit::Signal(_)))
        .collect()
}
// Work backwards only from named, eliminated FF outputs with no live load.
// Require every user of a signal to belong to that cone. A never-used input,
// a port driving a module output, or an opaque/remaining consumer is not proof.
fn removed_inputs(before: &Module, after: &Module, removed_q: &BTreeSet<Bit>) -> BTreeSet<Bit> {
    use std::collections::BTreeMap;
    if removed_q.is_empty() {
        return BTreeSet::new();
    }
    let mut loads = BTreeMap::<&Bit, usize>::new();
    let mut candidates = vec![];
    for port in before.ports.values().filter(|p| p.direction == "output") {
        for bit in &port.bits {
            *loads.entry(bit).or_default() += 1;
        }
    }
    for c in before.cells.values() {
        let mut outputs = vec![];
        let mut inputs = vec![];
        for (name, bits) in &c.connections {
            if c.port_directions.get(name).is_some_and(|d| d == "output") {
                outputs.extend(bits);
            } else {
                for bit in bits.iter().filter(|b| matches!(b, Bit::Signal(_))) {
                    *loads.entry(bit).or_default() += 1;
                    inputs.push(bit);
                }
            }
        }
        if !outputs.is_empty() && c.ty.starts_with('$') && !c.ty.starts_with("$mem") {
            candidates.push((outputs, inputs, c.ty.contains("dff")));
        }
    }
    let mut proven = BTreeSet::new();
    loop {
        let old = candidates.len();
        candidates.retain(|(outputs, inputs, ff)| {
            if !outputs.iter().all(|b| {
                proven.contains(b) || (*ff && removed_q.contains(*b) && !loads.contains_key(*b))
            }) {
                return true;
            }
            for bit in inputs {
                let users = loads.get_mut(bit).unwrap();
                *users -= 1;
                if *users == 0 {
                    proven.insert(*bit);
                }
            }
            false
        });
        if old == candidates.len() {
            break;
        }
    }
    let mut result = BTreeSet::new();
    for (name, p) in &before.ports {
        let Some(q) = after.ports.get(name) else {
            continue;
        };
        if p.direction != "input"
            || q.direction != "input"
            || (p.offset, p.upto, p.bits.len()) != (q.offset, q.upto, q.bits.len())
        {
            continue;
        }
        for (old, new) in p.bits.iter().zip(&q.bits) {
            if proven.contains(old) {
                result.insert(new.clone());
            }
        }
    }
    result
}
pub(super) fn compare(net: &mut Netlist, before: Netlist) {
    for (key, m) in before.modules {
        let Some(after) = net.modules.get_mut(&key) else {
            continue;
        };
        let ff = registers(&m);
        let kept = registers(after);
        let mut removed = vec![];
        let mut removed_q = BTreeSet::new();
        for (name, n) in &m.netnames {
            if n.hide_name != 0
                || name.starts_with('$')
                || m.ports.contains_key(name)
                || n.bits.is_empty()
            {
                continue;
            }
            let dst = after.netnames.get(name);
            if dst.is_some_and(|d| {
                d.bits.len() != n.bits.len() || d.offset != n.offset || d.upto != n.upto
            }) {
                net.warnings
                    .push(format!("{key}.{name} · cannot align optimized range"));
                continue;
            }
            let state = |i: usize| {
                let reg = ff.contains(&n.bits[i]);
                if dst.is_some_and(|d| !reg || kept.contains(&d.bits[i])) {
                    None
                } else {
                    Some(reg)
                }
            };
            let index = |i: usize| {
                n.offset
                    .saturating_add(if n.upto == 0 { i } else { n.bits.len() - 1 - i } as i64)
            };
            let mut i = 0;
            while i < n.bits.len() {
                let start = i;
                let category = state(i);
                i += 1;
                while i < n.bits.len() && state(i) == category {
                    i += 1;
                }
                if let Some(reg) = category {
                    if reg {
                        removed_q.extend(n.bits[start..i].iter().cloned());
                    }
                    let label = if i - start == n.bits.len() {
                        name.clone()
                    } else {
                        format!("{name}[{}:{}]", index(i - 1), index(start))
                    };
                    removed.push(Removed {
                        name: label,
                        width: i - start,
                        ff: reg,
                    });
                }
            }
        }
        after.pruned_inputs = removed_inputs(&m, after, &removed_q);
        after.removed = removed;
    }
}
pub(super) fn show(p: &mut Project, removed: &[Removed]) {
    if removed.is_empty() {
        return;
    }
    let x = p.layout.values().map(|xy| xy[0]).fold(0f32, f32::max) + 440.;
    for (i, r) in removed.iter().enumerate() {
        let kind = if r.ff { Kind::Sequential } else { Kind::Combi };
        let id = p.place(
            kind,
            [x + (i / 14) as f32 * 390., 30. + (i % 14) as f32 * 170.],
        );
        let inst = p.instances.get_mut(&id).unwrap();
        inst.name = r.name.clone();
        inst.rtl_cell = Some(format!("$siw_removed:{}", r.name));
        let d = p.definitions.get_mut(&inst.definition).unwrap();
        d.rtl_type = Some("$siw_removed".into());
        d.name = format!("{} · {} bit", if r.ff { "FF" } else { "Signal" }, r.width);
    }
}
