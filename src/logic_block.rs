use crate::model::{End, Id, Kind, Project, Wire};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// A design-time container. Members retain their original IDs, notes and wires.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LogicBlock {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub siw_id: Option<String>,
    /// Present (even when empty) for imported, contracted RTL only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paths: Option<Vec<LogicPath>>,
    pub members: BTreeSet<Id>,
    #[serde(default)]
    pub bindings: BTreeMap<Id, Vec<End>>,
    #[serde(default)]
    pub expanded: bool,
    #[serde(default)]
    pub member_offset: [f32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Combi,
    Data,
    Clock,
    Reset,
    Set,
    Enable,
    Unknown,
}
impl Stage {
    pub fn label(self) -> &'static str {
        match self {
            Self::Combi => "combi",
            Self::Data => "FF data",
            Self::Clock => "FF clock",
            Self::Reset => "FF reset",
            Self::Set => "FF set",
            Self::Enable => "FF enable",
            Self::Unknown => "sequential",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct LogicPath {
    pub from: Id,
    pub to: Vec<Id>,
    pub transfer: crate::audit::Transfer,
    pub stage: Stage,
    pub uncertain: bool,
}
impl LogicPath {
    pub fn valid(&self, ports: &BTreeMap<Id, (bool, u16)>) -> bool {
        let Some(&(false, input)) = ports.get(&self.from) else {
            return false;
        };
        !self.to.is_empty()
            && self.to.iter().all(
                |id| matches!(ports.get(id),Some((true,width)) if self.transfer.fits(input,*width)),
            )
    }
}
impl Project {
    // Crop each destination independently. Narrowing one output of a shared
    // mapping must preserve both its surviving lanes and the other outputs.
    pub fn trim_logic_paths(&mut self) {
        for (&id, g) in &mut self.logic_blocks {
            let Some(paths) = &mut g.paths else {
                continue;
            };
            let ports: BTreeMap<_, _> = self.definitions[&self.instances[&id].definition]
                .ports
                .iter()
                .map(|p| (p.id, (p.output, p.width)))
                .collect();
            if paths.iter().all(|path| path.valid(&ports)) {
                continue;
            }
            for path in std::mem::take(paths) {
                let Some(&(false, input)) = ports.get(&path.from) else {
                    continue;
                };
                let mut groups = BTreeMap::<_, Vec<Id>>::new();
                for &to in &path.to {
                    let Some(&(true, output)) = ports.get(&to) else {
                        continue;
                    };
                    let mut t = path.transfer;
                    for (i, w) in [input, output].into_iter().enumerate() {
                        t.width[i] = t.width[i].min(w.saturating_sub(t.start[i]));
                    }
                    if t.parallel {
                        t.width = [t.width[0].min(t.width[1]); 2];
                    }
                    if !t.width.contains(&0) {
                        groups.entry(t).or_default().push(to);
                    }
                }
                paths.extend(groups.into_iter().map(|(transfer, to)| LogicPath {
                    transfer,
                    to,
                    ..path
                }));
            }
        }
    }
    pub fn display_name(&self, id: Id) -> std::borrow::Cow<'_, str> {
        let name = &self.instances[&id].name;
        if self.definitions[&self.instances[&id].definition].removed() {
            return format!("{name} · optimized out").into();
        }
        if self.logic_blocks.contains_key(&id) {
            format!("${}", name.trim_start_matches('$')).into()
        } else {
            name.as_str().into()
        }
    }
    pub fn place_logic_block(&mut self, at: [f32; 2]) -> Id {
        let id = self.place(Kind::Combi, at);
        self.logic_blocks.insert(
            id,
            LogicBlock {
                siw_id: Some(crate::model::new_design_id()),
                ..Default::default()
            },
        );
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
        if self
            .logic_blocks
            .get(&host)
            .is_none_or(|g| g.paths.is_some())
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
            p.real_type = port.real_type;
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
            if let Some(paths) = &g.paths {
                let ports: BTreeMap<_, _> = self
                    .definitions
                    .get(&self.instances[&host].definition)
                    .ok_or("Missing logic definition")?
                    .ports
                    .iter()
                    .map(|p| (p.id, (p.output, p.width)))
                    .collect();
                if !g.members.is_empty()
                    || !g.bindings.is_empty()
                    || g.expanded
                    || paths.iter().any(|path| !path.valid(&ports))
                {
                    return Err(format!("Invalid imported logic paths on block {host}"));
                }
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
        if g.paths.is_some() {
            return Err("Imported logic has no editable members".into());
        }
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

#[test]
fn crop_shared_transfer_per_destination() {
    let mut p = Project::empty();
    let host = p.place_logic_block([0.; 2]);
    let input = p.add_port(host, false);
    let left = p.add_port(host, true);
    let right = p.add_port(host, true);
    let d = p.instances[&host].definition;
    for q in &mut p.definitions.get_mut(&d).unwrap().ports {
        q.width = 8;
    }
    p.logic_blocks.get_mut(&host).unwrap().paths = Some(vec![LogicPath {
        from: input,
        to: vec![left, right],
        transfer: crate::audit::Transfer {
            start: [0; 2],
            width: [8; 2],
            parallel: true,
        },
        stage: Stage::Data,
        uncertain: false,
    }]);
    p.definitions.get_mut(&d).unwrap().ports[1].width = 4;
    p.trim_connections();
    p.validate().unwrap();
    let paths = p.logic_blocks[&host].paths.as_ref().unwrap();
    assert_eq!(paths.len(), 2);
    for link in paths {
        assert_eq!(
            link.transfer.width,
            if link.to == [left] { [4; 2] } else { [8; 2] }
        );
    }
}
