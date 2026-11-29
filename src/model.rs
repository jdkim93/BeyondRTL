use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{BufReader, Write},
    path::Path,
};

pub type Id = u64;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Module,
    Combi,
    Sequential,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Port {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rtl_span: Option<(String, usize)>,
    pub id: Id,
    pub name: String,
    pub output: bool,
    pub width: u16,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Definition {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boundary_output: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rtl_type: Option<String>,
    pub name: String,
    pub kind: Kind,
    pub note: String,
    pub ports: Vec<Port>,
}
impl Definition {
    pub fn boundary_label(&self) -> Option<&'static str> {
        self.boundary_output.map(|output| {
            if output {
                "Output ports"
            } else {
                "Input ports"
            }
        })
    }

    pub fn diagram_width(&self) -> f32 {
        let outputs = self.ports.iter().filter(|p| p.output).count();
        let counts = [self.ports.len() - outputs, outputs];
        let mut rows = [0, 0];
        let mut width = 234.0_f32;
        for port in &self.ports {
            let side = usize::from(port.output);
            let suffix = if port.width > 1 && !port.name.ends_with(']') {
                (port.width - 1).ilog10() as usize + 6
            } else {
                0
            };
            let label = 14. + 7.5 * (port.name.chars().count() + suffix) as f32;
            let shared_row = rows[side] < counts[1 - side];
            width = width.max(if shared_row { label * 2. } else { label + 14. });
            rows[side] += 1;
        }
        width
    }
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Instance {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rtl_cell: Option<String>,
    pub name: String,
    pub definition: Id,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct End {
    pub instance: Id,
    pub port: Id,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Wire {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<Id>,
    pub from: End,
    pub to: End,
    pub width: u16,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct SignalGroup {
    pub name: String,
    pub blocks: [Id; 2],
    pub collapsed: bool,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    #[serde(default, skip_serializing_if = "crate::rdl::Catalog::empty")]
    pub rdl: crate::rdl::Catalog,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub notes: crate::notes::NoteTree,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub note_drafts: crate::notes::NoteTree,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub modules: BTreeMap<String, Project>,
    #[serde(default, skip_serializing_if = "crate::review::Review::empty")]
    pub review: crate::review::Review,
    pub version: u32,
    pub name: String,
    next_id: Id,
    pub definitions: BTreeMap<Id, Definition>,
    pub instances: BTreeMap<Id, Instance>,
    pub connections: Vec<Wire>,
    #[serde(default)]
    pub groups: BTreeMap<Id, SignalGroup>,
    pub layout: BTreeMap<Id, [f32; 2]>,
}
impl Project {
    pub fn empty() -> Self {
        Self {
            version: 1,
            rdl: Default::default(),
            notes: Default::default(),
            note_drafts: Default::default(),
            modules: Default::default(),
            review: Default::default(),
            name: "Untitled design".into(),
            next_id: 1,
            definitions: Default::default(),
            instances: Default::default(),
            connections: vec![],
            groups: Default::default(),
            layout: Default::default(),
        }
    }
    fn id(&mut self) -> Id {
        let id = self.next_id;
        self.next_id += 1;
        id
    }
    pub fn place(&mut self, kind: Kind, at: [f32; 2]) -> Id {
        let id = self.id();
        let name = format!(
            "{}_{id}",
            match kind {
                Kind::Module => "module",
                Kind::Combi => "combi",
                Kind::Sequential => "seq",
            }
        );
        self.definitions.insert(
            id,
            Definition {
                boundary_output: None,
                rtl_type: None,
                name,
                kind,
                ports: vec![],
                note: String::new(),
            },
        );
        self.instantiate(id, at)
    }
    pub fn instantiate(&mut self, definition: Id, at: [f32; 2]) -> Id {
        let id = self.id();
        self.instances.insert(
            id,
            Instance {
                rtl_cell: None,
                name: format!("u_{id}"),
                definition,
            },
        );
        if let Some(module) = self.definitions[&definition]
            .rtl_type
            .as_ref()
            .and_then(|key| self.modules.get(key))
        {
            if !module.notes.is_empty() {
                self.notes.entry(id).or_default().children = module.notes.clone();
            }
        }
        if let Some(draft) = self.note_drafts.get(&definition) {
            crate::notes::put(&mut self.notes, id, draft.clone());
        }
        self.layout.insert(id, at);
        id
    }
    pub fn reuse_instance(&mut self, source: Id, at: [f32; 2]) -> Id {
        let def = self.instances[&source].definition;
        if !self.note_drafts.contains_key(&def) {
            let draft = if self
                .instances
                .values()
                .filter(|i| i.definition == def)
                .count()
                == 1
            {
                self.notes.get(&source).cloned().unwrap_or_default()
            } else {
                let mut draft = crate::notes::Notes::default();
                if let Some(child) = self.definitions[&def]
                    .rtl_type
                    .as_ref()
                    .and_then(|key| self.modules.get(key))
                {
                    draft.children = child.notes.clone();
                }
                draft
            };
            self.note_drafts.insert(def, draft);
        }
        self.instantiate(def, at)
    }
    pub fn add_port(&mut self, instance: Id, output: bool) -> Id {
        let def = self.instances[&instance].definition;
        let id = self.id();
        self.definitions.get_mut(&def).unwrap().ports.push(Port {
            rtl_span: None,
            id,
            name: format!("{}_{id}", if output { "out" } else { "in" }),
            output,
            width: 1,
        });
        id
    }
    pub fn port(&self, end: End) -> Option<&Port> {
        self.definitions
            .get(&self.instances.get(&end.instance)?.definition)?
            .ports
            .iter()
            .find(|p| p.id == end.port)
    }
    pub fn connection_candidate(&self, a: End, b: End) -> Result<Wire, String> {
        let (pa, pb) = (
            self.port(a).ok_or("Unknown port")?,
            self.port(b).ok_or("Unknown port")?,
        );
        if pa.output == pb.output {
            return Err("Select an output and an input.".into());
        }
        let (from, to) = if pa.output { (a, b) } else { (b, a) };
        if self.connections.iter().any(|w| w.to == to) {
            return Err("Input already has a driver.".into());
        }
        Ok(Wire {
            group: None,
            from,
            to,
            width: pa.width.min(pb.width),
        })
    }
    pub fn connect(&mut self, a: End, b: End) -> Result<(), String> {
        let wire = self.connection_candidate(a, b)?;
        self.connections.push(wire);
        Ok(())
    }
    pub fn trim_connections(&mut self) {
        let mut wires = std::mem::take(&mut self.connections);
        for wire in &mut wires {
            wire.width = wire
                .width
                .min(self.port(wire.from).unwrap().width)
                .min(self.port(wire.to).unwrap().width);
        }
        self.connections = wires;
    }
    pub fn create_group(&mut self, a: Id, b: Id) -> Result<Id, String> {
        if a == b || ![a, b].iter().all(|id| self.instances.contains_key(id)) {
            return Err("Choose two distinct instances.".into());
        }
        let id = self.id();
        self.groups.insert(
            id,
            SignalGroup {
                name: format!("group_{id}"),
                blocks: [a, b],
                collapsed: true,
            },
        );
        Ok(id)
    }
    pub fn new_member(
        &mut self,
        group: Id,
        reverse: bool,
        name: &str,
        width: u16,
    ) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() || width == 0 {
            return Err("Enter a signal name and positive width.".into());
        }
        let mut ends = self.groups.get(&group).ok_or("Unknown group")?.blocks;
        if reverse {
            ends.swap(0, 1);
        }
        let mut pins = Vec::new();
        for (index, &instance) in ends.iter().enumerate() {
            let output = index == 0;
            let def = self.instances[&instance].definition;
            let suffix = if output { "o" } else { "i" };
            let label = format!("{name}_{suffix}");
            let existing = self.definitions[&def]
                .ports
                .iter()
                .find(|p| p.name == label);
            if let Some(p) = existing {
                if p.output != output || p.width != width {
                    return Err(format!("Port {label} has incompatible direction or width."));
                }
                let end = End {
                    instance,
                    port: p.id,
                };
                if !output && self.connections.iter().any(|w| w.to == end) {
                    return Err(format!("Port {label} already has a driver."));
                }
            }
            pins.push((instance, output, label, existing.map(|p| p.id)));
        }
        let mut endpoints = Vec::new();
        for (instance, output, label, existing) in pins {
            let port = existing.unwrap_or_else(|| {
                let id = self.add_port(instance, output);
                let def = self.instances[&instance].definition;
                let p = self
                    .definitions
                    .get_mut(&def)
                    .unwrap()
                    .ports
                    .last_mut()
                    .unwrap();
                p.name = label;
                p.width = width;
                id
            });
            endpoints.push(End { instance, port });
        }
        self.connections.push(Wire {
            group: Some(group),
            from: endpoints[0],
            to: endpoints[1],
            width,
        });
        Ok(())
    }
    pub fn remove(&mut self, id: Id) {
        self.review.hidden_blocks.remove(&id);
        self.review.hidden_signals.retain(|e| e.instance != id);
        self.review.colors.retain(|(e, _)| e.instance != id);
        self.groups.retain(|_, g| !g.blocks.contains(&id));
        self.notes.remove(&id);
        self.instances.remove(&id);
        self.layout.remove(&id);
        self.connections
            .retain(|w| w.from.instance != id && w.to.instance != id);
    }
    pub fn example() -> Self {
        let mut p = Self::empty();
        p.name = "Request controller".into();
        let a = p.place(Kind::Combi, [44., 100.]);
        let b = p.place(Kind::Sequential, [310., 200.]);
        for (id, name, def, note) in [
            (a, "u_arb", "arbiter", "Select the next pending request."),
            (
                b,
                "u_hold",
                "grant_reg",
                "Hold the selected grant until accepted.",
            ),
        ] {
            let i = p.instances.get_mut(&id).unwrap();
            i.name = name.into();
            let d = p.definitions.get_mut(&i.definition).unwrap();
            d.name = def.into();
            p.notes.entry(id).or_default().functions =
                vec![vec![crate::notes::Part::Text(note.into())].into()];
        }
        let start = p.add_port(a, true);
        let end = p.add_port(b, false);
        for (id, name) in [(a, "grant"), (b, "next_grant")] {
            let d = p.instances[&id].definition;
            p.definitions.get_mut(&d).unwrap().ports[0].name = name.into();
        }
        p.connect(
            End {
                instance: a,
                port: start,
            },
            End {
                instance: b,
                port: end,
            },
        )
        .unwrap();
        p
    }
    pub fn starter_design() -> Self {
        let mut p = Self::example();
        let arb = p.connections[0].from.instance;
        let hold = p.connections[0].to.instance;
        p.layout.insert(arb, [326., 148.]);
        p.layout.insert(hold, [626., 148.]);
        let ingress = p.place(Kind::Module, [26., 148.]);
        let i = p.instances.get_mut(&ingress).unwrap();
        i.name = "u_request".into();
        let d = p.definitions.get_mut(&i.definition).unwrap();
        d.name = "request_if".into();
        p.notes.entry(ingress).or_default().functions = vec![vec![crate::notes::Part::Text(
            "Present a pending request and its priority to the arbiter.".into(),
        )]
        .into()];
        for (a, b, label, width) in [
            (ingress, arb, "valid", 1),
            (ingress, arb, "priority", 4),
            (hold, arb, "accepted", 1),
        ] {
            let mut ends = Vec::new();
            for (id, output) in [(a, true), (b, false)] {
                let port = p.add_port(id, output);
                let definition = p.instances[&id].definition;
                let pin = p
                    .definitions
                    .get_mut(&definition)
                    .unwrap()
                    .ports
                    .last_mut()
                    .unwrap();
                pin.name = format!("{}_{}", label, if output { "o" } else { "i" });
                pin.width = width;
                ends.push(End { instance: id, port });
            }
            p.connect(ends[0], ends[1]).unwrap();
        }
        let def = p.instances[&arb].definition;
        p.definitions.get_mut(&def).unwrap().ports.rotate_left(1);
        p
    }
    pub fn validate(&self) -> Result<(), String> {
        self.rdl.validate()?;
        if self.version != 1 {
            return Err("Unsupported project version.".into());
        }
        let mut ids = BTreeSet::new();
        for id in self
            .groups
            .keys()
            .chain(self.definitions.keys())
            .chain(self.instances.keys())
            .chain(
                self.definitions
                    .values()
                    .flat_map(|d| d.ports.iter().map(|p| &p.id)),
            )
        {
            if *id == 0 || *id >= self.next_id || !ids.insert(*id) {
                return Err("Invalid object ID.".into());
            }
        }
        if self.next_id == Id::MAX
            || self
                .definitions
                .values()
                .flat_map(|d| &d.ports)
                .any(|p| p.width == 0)
        {
            return Err("Invalid port width or ID range.".into());
        }
        if self.instances.keys().ne(self.layout.keys())
            || self
                .instances
                .values()
                .any(|i| !self.definitions.contains_key(&i.definition))
        {
            return Err("Invalid instance definition or layout.".into());
        }
        for g in self.groups.values() {
            if g.blocks[0] == g.blocks[1]
                || !g.blocks.iter().all(|i| self.instances.contains_key(i))
            {
                return Err("Invalid signal group endpoints.".into());
            }
        }
        for child in self.modules.values() {
            child.validate()?;
        }
        let mut sinks = BTreeSet::new();
        for w in &self.connections {
            if let Some(id) = w.group {
                let g = self.groups.get(&id).ok_or("Unknown signal group")?;
                if w.from.instance == w.to.instance
                    || !g.blocks.contains(&w.from.instance)
                    || !g.blocks.contains(&w.to.instance)
                {
                    return Err("Group membership does not match endpoints.".into());
                }
            }
            let a = self.port(w.from).ok_or("Unknown source")?;
            let b = self.port(w.to).ok_or("Unknown sink")?;
            if !a.output
                || b.output
                || w.width == 0
                || w.width > a.width.min(b.width)
                || !sinks.insert((w.to.instance, w.to.port))
            {
                return Err("Invalid connection.".into());
            }
        }
        Ok(())
    }
    pub fn save(&self, dir: &Path) -> Result<(), String> {
        self.write_json(dir, false)
    }
    pub(crate) fn write_json(&self, dir: &Path, create: bool) -> Result<(), String> {
        self.validate()?;
        let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        serde_json::to_writer_pretty(&mut temp, self).map_err(|e| e.to_string())?;
        temp.flush()
            .and_then(|_| temp.as_file().sync_all())
            .map_err(|e| e.to_string())?;
        let path = dir.join("project.json");
        if create {
            temp.persist_noclobber(path)
        } else {
            temp.persist(path)
        }
        .map_err(|e| e.to_string())?;
        Ok(())
    }
    pub fn load(dir: &Path) -> Result<Self, String> {
        let file = File::open(dir.join("project.json")).map_err(|e| e.to_string())?;
        let mut p: Self =
            serde_json::from_reader(BufReader::new(file)).map_err(|e| e.to_string())?;
        p.validate()?;
        crate::notes::migrate(&mut p);
        Ok(p)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn draft_and_bidirectional_group_roundtrip() {
        let mut p = Project::empty();
        let a = p.place(Kind::Module, [0., 0.]);
        let b = p.place(Kind::Module, [300., 0.]);
        let id = p.create_group(a, b).unwrap();
        let dir = tempfile::tempdir().unwrap();
        p.save(dir.path()).unwrap();
        let mut p = Project::load(dir.path()).unwrap();
        assert!(p.connections.is_empty());
        p.new_member(id, false, "start", 1).unwrap();
        p.new_member(id, true, "done", 8).unwrap();
        assert_eq!(p.connections[0].from.instance, a);
        assert_eq!(p.connections[1].from.instance, b);
        let before = p.clone();
        assert!(p.new_member(id, true, "done", 8).is_err());
        assert!(p == before);
        p.groups.get_mut(&id).unwrap().collapsed = false;
        p.save(dir.path()).unwrap();
        assert!(Project::load(dir.path()).unwrap() == p);
        p.remove(b);
        assert!(p.groups.is_empty());
        assert!(p.validate().is_ok());
    }
    #[test]
    fn shared_definition_edits_and_roundtrip() {
        let mut p = Project::example();
        let w = p.connections[0].clone();
        let copy = p.instantiate(p.instances[&w.to.instance].definition, [20., 30.]);
        let second = End {
            instance: copy,
            port: w.to.port,
        };
        p.connect(w.from, second).unwrap();
        assert!(p.connect(w.from, second).is_err());
        for d in p.definitions.values_mut() {
            for port in &mut d.ports {
                port.width = 16
            }
        }
        for wire in &mut p.connections {
            wire.width = 16
        }
        let d = p.instances[&copy].definition;
        p.definitions.get_mut(&d).unwrap().ports[0].width = 8;
        p.trim_connections();
        assert!(p.connections.iter().all(|w| w.width == 8));
        let dir = tempfile::tempdir().unwrap();
        p.save(dir.path()).unwrap();
        p.remove(copy);
        p.save(dir.path()).unwrap();
        let reopened = Project::load(dir.path()).unwrap();
        assert_eq!(reopened.connections.len(), 1);
        assert_eq!(reopened.connections[0].to, w.to);
    }
}
