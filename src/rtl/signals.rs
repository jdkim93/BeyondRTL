//! Resolve signal metadata on the exact source lanes before replacing cells.
use super::{Bit, Module, Netlist, Tags};
use crate::model::{End, Project};
use std::collections::{BTreeMap, BTreeSet};

impl Netlist {
    pub(super) fn signal_tags(
        &self,
        p: &Project,
        m: &Module,
        tags: &Tags,
        warnings: &mut Vec<String>,
    ) -> BTreeMap<End, String> {
        if self.tags.is_empty() {
            return BTreeMap::new();
        }
        let mut nets = BTreeMap::<&Bit, BTreeSet<&str>>::new();
        for (name, group) in &tags.signals {
            if let Some(n) = m.netnames.get(name) {
                for b in &n.bits {
                    if matches!(b, Bit::Signal(_)) {
                        nets.entry(b).or_default().insert(group);
                    }
                }
            }
        }
        let mut result = BTreeMap::new();
        for w in &p.connections {
            let mut exact = BTreeSet::new();
            let mut defaults = BTreeSet::new();
            let mut partial = false;
            for e in [w.from, w.to] {
                let inst = &p.instances[&e.instance];
                let Some((port, lo)) = &p.port(e).unwrap().rtl_span else {
                    continue;
                };
                let bits = if let Some(cell) = &inst.rtl_cell {
                    let Some(c) = m.cells.get(cell) else {
                        continue;
                    };
                    if let Some(g) = tags.connections.get(cell).and_then(|ports| ports.get(port)) {
                        exact.insert(g.as_str());
                    }
                    if let Some(g) = self
                        .tags
                        .get(self.title(&c.ty))
                        .and_then(|tags| tags.signals.get(port))
                    {
                        defaults.insert(g.as_str());
                    }
                    c.connections.get(port)
                } else if p.definitions[&inst.definition].boundary_output.is_some() {
                    if let Some(g) = tags.signals.get(port) {
                        defaults.insert(g.as_str());
                    }
                    m.ports.get(port).map(|v| &v.bits)
                } else {
                    None
                };
                if e == w.from {
                    if let Some(slice) = bits.and_then(|v| v.get(*lo..*lo + usize::from(w.width))) {
                        let mut count = 0;
                        for bit in slice {
                            if let Some(groups) = nets.get(bit) {
                                defaults.extend(groups);
                                count += 1;
                            }
                        }
                        partial = count > 0 && count < slice.len();
                    }
                }
            }
            let candidates = if exact.is_empty() {
                defaults
            } else {
                partial = false;
                exact
            };
            if partial || candidates.len() > 1 {
                warnings.push(format!(
                    "{}: conflicting or partial siw_group at {}.{}",
                    p.name,
                    p.instances[&w.to.instance].name,
                    p.port(w.to).unwrap().name
                ));
            } else if let Some(g) = candidates.first() {
                result.insert(w.to, g.to_string());
            }
        }
        result
    }
}

pub(super) fn assign(p: &mut Project, tags: BTreeMap<End, String>) -> Result<(), String> {
    let mut ids = BTreeMap::new();
    for i in 0..p.connections.len() {
        let w = &p.connections[i];
        let Some(name) = tags.get(&w.to) else {
            continue;
        };
        let mut pair = [w.from.instance, w.to.instance];
        pair.sort();
        let key = (pair, name);
        let id = if let Some(&id) = ids.get(&key) {
            id
        } else {
            let id = p.create_group(pair[0], pair[1])?;
            p.groups.get_mut(&id).unwrap().name = name.clone();
            ids.insert(key, id);
            id
        };
        p.connections[i].group = Some(id);
    }
    Ok(())
}
