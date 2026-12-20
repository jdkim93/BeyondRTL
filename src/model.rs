use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io::Write, path::Path};

pub type Id = u64;

// Local numeric keys are allocated independently on each import. Only a
// Logic Block or Signal Group needs an identity shared with source RTL.
pub(crate) fn new_design_id() -> String {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("OS random generator unavailable");
    format!("{:032x}", u128::from_le_bytes(bytes))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Module,
    Combi,
    Sequential,
}

/// Occurrence role shared by the design sheet and its trace snapshot.
#[derive(Clone, Copy, Debug)]
pub enum BlockRole {
    Design(Kind),
    Auxiliary(Kind),
    Boundary,
    Constants,
    LogicGroup,
}

impl Project {
    pub fn block_role(&self, id: Id) -> BlockRole {
        let inst = &self.instances[&id];
        let def = &self.definitions[&inst.definition];
        if self.logic_blocks.contains_key(&id) {
            BlockRole::LogicGroup
        } else if def.boundary_output.is_some() {
            BlockRole::Boundary
        } else if inst.name == "$constants" {
            BlockRole::Constants
        } else if inst.name.starts_with('$') {
            BlockRole::Auxiliary(def.kind)
        } else {
            BlockRole::Design(def.kind)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RealType {
    Real,
    ShortReal,
    RealTime,
}
impl RealType {
    pub fn label(self) -> &'static str {
        match self {
            Self::Real => "real",
            Self::ShortReal => "shortreal",
            Self::RealTime => "realtime",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Port {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_io: Option<ReviewIo>,
    /// One indivisible dependency lane. No digital bit selection is valid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub real_type: Option<RealType>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rtl_gap: Option<String>,
    /// Occurrence-specific upstream uncertainty retained in a review copy.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub review_incomplete: bool,
    /// All lanes in this input fragment fed only proven removed logic.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rtl_pruned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rtl_range: Option<[i64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rtl_span: Option<(String, usize)>,
    pub id: Id,
    pub name: String,
    pub output: bool,
    pub width: u16,
}
/// Only the shared role or a remapped public peer, never the original RTL span.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum ReviewIo {
    Shared,
    Peer(Id),
}
impl Port {
    pub(crate) fn diagram_label_width(&self) -> f32 {
        let suffix = if let Some(t) = self.real_type {
            t.label().len() + 3
        } else if self.width > 1 && !self.name.ends_with(']') {
            (self.width - 1).ilog10() as usize + 6
        } else {
            0
        };
        14. + 7.5 * (self.name.chars().count() + suffix) as f32
    }
    pub fn shared_io(&self) -> bool {
        self.review_io == Some(ReviewIo::Shared) || self.rtl_span
            .as_ref()
            .is_some_and(|(name, _)| name.ends_with(" (inout)"))
    }
    pub fn bounds(&self) -> [i64; 2] {
        self.rtl_range
            .filter(|[l, r]| l.abs_diff(*r) == u64::from(self.width.saturating_sub(1)))
            .unwrap_or_else(|| {
                // Legacy fragments already store a zero-based right-hand offset.
                let right = self
                    .rtl_span
                    .as_ref()
                    .and_then(|(_, low)| u32::try_from(*low).ok())
                    .unwrap_or(0);
                [
                    i64::from(right) + i64::from(self.width) - 1,
                    i64::from(right),
                ]
            })
    }
    pub fn slice(&self, offset: u16, width: u16) -> String {
        let [l, r] = self.bounds();
        let step = if l < r { -1 } else { 1 };
        let low = r + step * i64::from(offset);
        format!("[{}:{low}]", low + step * (i64::from(width) - 1))
    }

    pub fn type_label(&self) -> String {
        self.real_type
            .map_or_else(|| format!("{} bit", self.width), |t| t.label().into())
    }
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Definition {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_boundary: Option<ReviewBoundary>,
    #[serde(default,skip_serializing_if="std::ops::Not::not")]
    pub trace_blocked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boundary_output: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rtl_type: Option<String>,
    pub name: String,
    pub kind: Kind,
    pub note: String,
    pub ports: Vec<Port>,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReviewBoundary {
    pub limited: bool,
    pub inferred: bool,
    pub analog: bool,
}
impl Definition {
    // Existing hierarchical inouts retain two directional trace endpoints.
    // Pair only exact spans so mismatched partial slices stay addressable.
    pub fn io_peer(&self, p: &Port) -> Option<&Port> {
        if self.boundary_output.is_some() {
            return None;
        }
        if let Some(ReviewIo::Peer(id)) = p.review_io {
            return self.ports.iter().find(|q| q.id == id && q.output != p.output
                && q.width == p.width && q.review_io == Some(ReviewIo::Peer(p.id)));
        }
        let (name, offset) = p.rtl_span.as_ref()?;
        let base = name.strip_suffix(if p.output { " (output)" } else { " (input)" })?;
        self.ports.iter().find(|q| {
            q.output != p.output
                && p.width == q.width
                && q.rtl_span.as_ref().is_some_and(|(n, i)| {
                    i == offset
                        && n.strip_suffix(if q.output { " (output)" } else { " (input)" })
                            == Some(base)
                })
        })
    }
    pub fn removed(&self) -> bool {
        self.rtl_type.as_deref() == Some("$siw_removed") && self.ports.is_empty()
    }
    pub const MIN_WIDTH: f32 = 234.;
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
        let mut width = Self::MIN_WIDTH;
        for port in &self.ports {
            let side = usize::from(port.output);
            let label = port.diagram_label_width();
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rtl_source: Option<String>,
    pub name: String,
    pub definition: Id,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct End {
    pub instance: Id,
    pub port: Id,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Wire {
    /// Offset within the source port. The receiver always starts at bit zero.
    #[serde(default, skip_serializing_if = "zero_offset")]
    pub source_lsb: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<Id>,
    pub from: End,
    pub to: End,
    pub width: u16,
}
fn zero_offset(bit: &u16) -> bool {
    *bit == 0
}
impl Wire {
    pub fn available_width(&self, source_width: u16, sink_width: u16) -> u16 {
        source_width.saturating_sub(self.source_lsb).min(sink_width)
    }
    #[cfg(test)]
    pub fn range_label(&self) -> String {
        format!(
            "[{}:{}]",
            u32::from(self.source_lsb) + u32::from(self.width) - 1,
            self.source_lsb
        )
    }
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct SignalGroup {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub siw_id: Option<String>,
    pub name: String,
    pub blocks: [Id; 2],
    pub collapsed: bool,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub import_diagnostics: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audit: Option<Vec<crate::audit::Influence>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub hsr: crate::hsr::Blocks,
    #[serde(
        default,
        rename = "rtlReview",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub rtl_review: crate::rtl_changes::Baselines,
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
    pub(crate) next_id: Id,
    pub definitions: BTreeMap<Id, Definition>,
    pub instances: BTreeMap<Id, Instance>,
    pub connections: Vec<Wire>,
    #[serde(default)]
    pub groups: BTreeMap<Id, SignalGroup>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub logic_blocks: BTreeMap<Id, crate::logic_block::LogicBlock>,
    pub layout: BTreeMap<Id, [f32; 2]>,
}
impl Project {
    pub fn empty() -> Self {
        Self {
            import_diagnostics: vec![],
            audit: None,
            hsr: Default::default(),
            rtl_review: Default::default(),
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
            logic_blocks: Default::default(),
            layout: Default::default(),
        }
    }
    pub(crate) fn id(&mut self) -> Id {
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
                review_boundary: None,
                trace_blocked:false,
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
                rtl_source: None,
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
            real_type: None,
            rtl_gap: None,
            review_io: None,
            review_incomplete: false,
            rtl_pruned: false,
            rtl_range: None,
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
        if pa.real_type.is_some() != pb.real_type.is_some() {
            return Err("Connect a real signal to a real port or use a converter.".into());
        }
        let (from, to) = if pa.output { (a, b) } else { (b, a) };
        let occupied = self.connections.iter().any(|w| w.to == to)
            || (!self.logic_blocks.is_empty() && {
                let sinks = self.bound_sinks(to);
                self.connections
                    .iter()
                    .any(|w| self.bound_sinks(w.to).iter().any(|e| sinks.contains(e)))
            });
        if occupied {
            return Err("Input already has a driver.".into());
        }
        Ok(Wire {
            source_lsb: 0,
            group: None,
            from,
            to,
            width: pa.width.min(pb.width),
        })
    }
    pub fn connect(&mut self, a: End, b: End) -> Result<(), String> {
        let wire = self.connection_candidate(a, b)?;
        self.connections.push(wire);
        self.expose_crossings();
        Ok(())
    }
    pub fn set_source_range(&mut self, to: End, msb: u16, lsb: u16) -> Result<(), String> {
        let i = self
            .connections
            .iter()
            .position(|w| w.to == to)
            .ok_or("Connection no longer exists")?;
        let w = &self.connections[i];
        let source = self.port(w.from).ok_or("Missing source port")?;
        let sink = self.port(to).ok_or("Missing input port")?;
        if source.real_type.is_some() || sink.real_type.is_some() {
            return Err("Real signals cannot be sliced.".into());
        }
        if msb < lsb || msb >= source.width {
            return Err(format!(
                "Select bits within [{}:0], MSB first.",
                source.width - 1
            ));
        }
        let width = msb - lsb + 1;
        if width > sink.width {
            return Err(format!("The input accepts at most {} bits.", sink.width));
        }
        self.connections[i].source_lsb = lsb;
        self.connections[i].width = width;
        Ok(())
    }
    pub fn trim_connections(&mut self) {
        self.trim_logic_paths();
        let mut wires = std::mem::take(&mut self.connections);
        for wire in &mut wires {
            wire.width = wire.width.min(wire.available_width(
                self.port(wire.from).unwrap().width,
                self.port(wire.to).unwrap().width,
            ));
        }
        wires.retain(|w| w.width > 0);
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
                siw_id: Some(new_design_id()),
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
                if p.output != output || p.width != width || p.real_type.is_some() {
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
            source_lsb: 0,
            group: Some(group),
            from: endpoints[0],
            to: endpoints[1],
            width,
        });
        Ok(())
    }
    pub fn remove(&mut self, id: Id) {
        self.logic_blocks.remove(&id);
        for g in self.logic_blocks.values_mut() {
            g.members.remove(&id);
            for v in g.bindings.values_mut() {
                v.retain(|e| e.instance != id);
            }
        }
        self.review.hidden_blocks.remove(&id);
        self.review.borders.remove(&id);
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
        crate::diagnostics::errors(self)
            .into_iter()
            .next()
            .map_or(Ok(()), |e| Err(format!("{}: {}", e.field, e.message)))
    }
    pub fn save(&self, dir: &Path) -> Result<(), String> {
        self.write_json(dir, false)
    }
    pub(crate) fn write_json(&self, dir: &Path, create: bool) -> Result<(), String> {
        self.validate()?;
        let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        // Standalone exports have no watcher that needs an in-memory copy.
        let mut writer = std::io::BufWriter::with_capacity(128 * 1024, &mut temp);
        serde_json::to_writer_pretty(&mut writer, self).map_err(|e| e.to_string())?;
        writer.flush().map_err(|e| e.to_string())?;
        drop(writer);
        Self::persist_json(temp, dir, create)
    }
    #[cfg(test)]
    pub(crate) fn snapshot_bytes(&self) -> Result<std::sync::Arc<[u8]>, String> {
        self.validate()?;
        serde_json::to_vec_pretty(self)
            .map(Into::into)
            .map_err(|e| e.to_string())
    }
    pub(crate) fn persist_json(
        temp: tempfile::NamedTempFile,
        dir: &Path,
        create: bool,
    ) -> Result<(), String> {
        temp.as_file().sync_all().map_err(|e| e.to_string())?;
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
        let bytes = std::fs::read(dir.join("project.json")).map_err(|e| e.to_string())?;
        Self::decode(&bytes)
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        let mut p: Self =
            serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes))
                .map_err(|e| e.to_string())?;
        p.validate()?;
        crate::notes::migrate(&mut p);
        Ok(p)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn manual_bus_fanout_preserves_independent_slices() {
        let mut p = Project::empty();
        let mut pin = |output, width| {
            let instance = p.place(Kind::Module, [0., 0.]);
            let port = p.add_port(instance, output);
            let def = p.instances[&instance].definition;
            p.definitions.get_mut(&def).unwrap().ports[0].width = width;
            End { instance, port }
        };
        let source = pin(true, 8);
        let whole = pin(false, 8);
        let upper = pin(false, 4);
        let middle = pin(false, 4);
        for sink in [whole, upper, middle] {
            p.connect(source, sink).unwrap();
        }
        p.set_source_range(upper, 7, 4).unwrap();
        p.set_source_range(middle, 5, 2).unwrap();
        for (msb, lsb) in [(8, 5), (1, 2), (7, 0)] {
            assert!(p.set_source_range(upper, msb, lsb).is_err());
        }
        let dir = tempfile::tempdir().unwrap();
        p.save(dir.path()).unwrap();
        let mut p = Project::load(dir.path()).unwrap();
        let g = crate::trace::Graph::build(&p);
        let spans: Vec<_> = g.edges.iter().filter_map(|e| e.span()).collect();
        for (w, expected) in p.connections.iter().zip([[0, 0, 8], [4, 0, 4], [2, 0, 4]]) {
            assert_eq!([w.source_lsb, 0, w.width], expected);
            assert!(spans.contains(&expected));
        }
        let def = p.instances[&source.instance].definition;
        p.definitions.get_mut(&def).unwrap().ports[0].width = 4;
        p.trim_connections();
        assert_eq!(p.connections.len(), 2);
        assert_eq!(p.connections[1].range_label(), "[3:2]");
        assert!(p.validate().is_ok());
    }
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
