use crate::model::{End, Id, Kind, Project, Wire};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// A design-time container. Members retain their original IDs, notes and wires.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LogicBlock {
    pub members: BTreeSet<Id>,
    #[serde(default)]
    pub bindings: BTreeMap<Id, Vec<End>>,
    #[serde(default)]
    pub expanded: bool,
    #[serde(default)]
    pub member_offset: [f32; 2],
}

impl Project {
    pub fn display_name(&self, id: Id) -> std::borrow::Cow<'_, str> {
        let name = &self.instances[&id].name;
        if self.logic_blocks.contains_key(&id) {
            format!("${}", name.trim_start_matches('$')).into()
        } else {
            name.as_str().into()
        }
    }
    pub fn place_logic_block(&mut self, at: [f32; 2]) -> Id {
        let id = self.place(Kind::Combi, at);
        self.logic_blocks.insert(id, Default::default());
        self.instances.get_mut(&id).unwrap().name = format!("logic_{id}");
        id
    }

    /// A public input and its bound internal sinks share a driver.
    pub fn bound_sinks(&self, end: End) -> Vec<End> {
        self.logic_blocks
            .get(&end.instance)
            .and_then(|g| g.bindings.get(&end.port))
            .filter(|v| !v.is_empty())
            .cloned()
            .unwrap_or_else(|| vec![end])
    }
    pub fn logic_owner(&self, id: Id) -> Option<Id> {
        self.logic_blocks
            .iter()
            .find(|(_, g)| g.members.contains(&id))
            .map(|(&k, _)| k)
    }

    pub fn configure_logic(&mut self, host: Id, members: BTreeSet<Id>) -> Result<(), String> {
        if !self.logic_blocks.contains_key(&host)
            || members.iter().any(|id| {
                self.logic_blocks.contains_key(id)
                    || self.logic_owner(*id).is_some_and(|g| g != host)
                    || !self.instances.get(id).is_some_and(|i| {
                        let d = &self.definitions[&i.definition];
                        d.kind != Kind::Module && d.boundary_output.is_none()
                    })
            })
        {
            return Err("Select logic from this sheet only.".into());
        }
        let g = self.logic_blocks.get_mut(&host).unwrap();
        g.members = members;
        for ends in g.bindings.values_mut() {
            ends.retain(|e| g.members.contains(&e.instance));
        }
        self.expose_crossings();
        Ok(())
    }

    pub fn expose_crossings(&mut self) {
        if self.logic_blocks.is_empty() {
            return;
        }
        let mut crossings = BTreeSet::new();
        for w in &self.connections {
            let a = self.logic_owner(w.from.instance);
            let b = self.logic_owner(w.to.instance);
            if a != b {
                if let Some(id) = a {
                    crossings.insert((id, w.from));
                }
                if let Some(id) = b {
                    crossings.insert((id, w.to));
                }
            }
        }
        for (id, end) in crossings {
            if self.logic_blocks[&id]
                .bindings
                .values()
                .any(|v| v.contains(&end))
            {
                continue;
            }
            let Some(port) = self.port(end).cloned() else {
                continue;
            };
            let name = format!("{}.{}", self.instances[&end.instance].name, port.name);
            let pin = self.add_port(id, port.output);
            let def = self.instances[&id].definition;
            let p = self
                .definitions
                .get_mut(&def)
                .unwrap()
                .ports
                .last_mut()
                .unwrap();
            p.name = name;
            p.width = port.width;
            self.logic_blocks
                .get_mut(&id)
                .unwrap()
                .bindings
                .insert(pin, vec![end]);
        }
    }

    pub fn boundary_end(&self, end: End, other: Id) -> End {
        if let Some(host) = self.logic_owner(end.instance) {
            let g = &self.logic_blocks[&host];
            if !g.members.contains(&other) {
                if let Some((&port, _)) = g.bindings.iter().find(|(_, v)| v.contains(&end)) {
                    return End {
                        instance: host,
                        port,
                    };
                }
            }
        }
        end
    }
    pub fn folded_member(&self, id: Id) -> bool {
        self.logic_owner(id)
            .is_some_and(|g| !self.logic_blocks[&g].expanded)
    }
    pub fn display_wire(&self, w: &Wire) -> Option<(End, End)> {
        if self.folded_member(w.from.instance)
            && self.logic_owner(w.from.instance) == self.logic_owner(w.to.instance)
        {
            return None;
        }
        Some((
            self.boundary_end(w.from, w.to.instance),
            self.boundary_end(w.to, w.from.instance),
        ))
    }
    pub fn check_logic(&self) -> Result<(), String> {
        let mut owned = BTreeSet::new();
        for (&host, g) in &self.logic_blocks {
            if !self.instances.contains_key(&host) {
                return Err("Missing logic block".into());
            }
            for id in &g.members {
                if !self.instances.contains_key(id)
                    || self.logic_blocks.contains_key(id)
                    || !owned.insert(*id)
                {
                    return Err("Invalid logic member".into());
                }
            }
            let mut unique = BTreeSet::new();
            for (&port, ends) in &g.bindings {
                let Some(p) = self.port(End {
                    instance: host,
                    port,
                }) else {
                    return Err("Missing logic interface port".into());
                };
                if (p.output && ends.len() > 1)
                    || ends.iter().any(|e| {
                        !unique.insert(*e)
                            || !g.members.contains(&e.instance)
                            || !self.port(*e).is_some_and(|q| q.output == p.output)
                    })
                {
                    return Err("Invalid logic port binding".into());
                }
            }
        }
        Ok(())
    }
}
impl Project {
    pub fn dissolve_logic(&mut self, host: Id) -> Result<(), String> {
        let g = self.logic_blocks.get(&host).ok_or("Unknown logic block")?;
        if self.groups.values().any(|v| v.blocks.contains(&host)) {
            return Err("Remove the interface signal group before ungrouping.".into());
        }
        let mut wires = vec![];
        for w in &self.connections {
            let resolve = |e: End| -> Result<Vec<End>, String> {
                if e.instance != host {
                    return Ok(vec![e]);
                }
                g.bindings
                    .get(&e.port)
                    .filter(|v| !v.is_empty())
                    .cloned()
                    .ok_or_else(|| "Bind connected interface ports before ungrouping.".into())
            };
            for from in resolve(w.from)? {
                for to in resolve(w.to)? {
                    let mut wire = w.clone();
                    wire.from = from;
                    wire.to = to;
                    wire.width = wire.width.min(wire.available_width(
                        self.port(from).unwrap().width,
                        self.port(to).unwrap().width,
                    ));
                    if wire.width > 0 {
                        wires.push(wire);
                    }
                }
            }
        }
        let mut sinks = BTreeSet::new();
        if wires.iter().any(|w| !sinks.insert(w.to)) {
            return Err("Ungrouping would create two drivers on an input.".into());
        }
        self.connections = wires;
        self.remove(host);
        Ok(())
    }
}
