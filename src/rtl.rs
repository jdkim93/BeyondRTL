//! Structural import of a single elaborated module in Yosys write_json format.
mod blocks;
pub(crate) mod defines;
mod frontend;
mod grouping;
mod inout;
mod outline;
mod signals;
mod slang;
mod wiring;
mod yosys;
mod memory;
pub use frontend::TopImport;
pub mod progress;
mod projection;
mod retention;
#[cfg(test)]
mod tests;
use crate::model::Project;
use serde::Deserialize;
use std::{collections::BTreeMap, fs::File, io::BufReader, path::Path};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(untagged)]
enum Bit {
    #[serde(skip)]
    Open,
    Signal(u64),
    Literal(String),
}
#[derive(Deserialize)]
struct Interface {
    direction: String,
    bits: Vec<Bit>,
    #[serde(default)]
    offset: i64,
    #[serde(default)]
    upto: u8,
}
#[derive(Default, Deserialize)]
struct CellAttributes {
    #[serde(default)]
    src: Option<String>,
}
#[derive(Deserialize)]
struct Cell {
    #[serde(default)]
    attributes: CellAttributes,
    #[serde(skip)]
    source: Option<String>,
    #[serde(rename = "type")]
    ty: String,
    port_directions: BTreeMap<String, String>,
    connections: BTreeMap<String, Vec<Bit>>,
}
#[derive(Deserialize)]
struct NetName {
    bits: Vec<Bit>,
    #[serde(default)]
    hide_name: u8,
    #[serde(default)]
    offset: i64,
    #[serde(default)]
    upto: u8,
}
#[derive(Deserialize)]
struct Module {
    #[serde(skip)]
    input_slices: wiring::InputSlices,
    #[serde(skip)]
    removed: Vec<retention::Removed>,
    #[serde(skip)]
    pruned_inputs: std::collections::BTreeSet<Bit>,
    #[serde(default)]
    netnames: BTreeMap<String, NetName>,
    ports: BTreeMap<String, Interface>,
    cells: BTreeMap<String, Cell>,
    #[serde(default)]
    attributes: BTreeMap<String, serde_json::Value>,
}
#[derive(Default, Deserialize)]
struct Tags {
    #[serde(default)]
    block_ids: BTreeMap<String, String>,
    #[serde(default)]
    group_ids: BTreeMap<String, String>,
    signals: BTreeMap<String, String>,
    connections: BTreeMap<String, BTreeMap<String, String>>,
}
#[derive(Deserialize, Clone, Copy)]
#[serde(untagged)]
enum RealPort {
    Scalar(crate::model::RealType),
    Array { element: crate::model::RealType },
}

#[derive(Default, Deserialize)]
pub struct Netlist {
    #[serde(skip)]
    stopped: std::collections::BTreeSet<String>,
    #[serde(skip)]
    tags: BTreeMap<String, Tags>,
    #[serde(skip)]
    regions: BTreeMap<String, String>,
    #[serde(skip)]
    real_ports: BTreeMap<String, BTreeMap<String, RealPort>>,
    #[serde(skip)]
    pub warnings: Vec<String>,
    modules: BTreeMap<String, Module>,
}
impl Netlist {
    pub fn read(path: &Path) -> Result<Self, String> {
        serde_json::from_reader(BufReader::new(File::open(path).map_err(|e| e.to_string())?))
            .map_err(|e| format!("Invalid Yosys netlist: {e}"))
    }
    fn title<'a>(&'a self, key: &'a str) -> &'a str {
        self.modules
            .get(key)
            .and_then(|m| m.attributes.get("hdlname"))
            .and_then(|n| n.as_str())
            .unwrap_or(key)
    }
    pub fn choices(&self) -> Vec<(String, String)> {
        let mut choices: Vec<_> = self
            .modules
            .keys()
            .map(|key| (key.clone(), self.title(key).to_owned()))
            .collect();
        choices.sort_by_key(|(k, title)| {
            (
                !self.modules[k].attributes.contains_key("top"),
                title.clone(),
            )
        });
        choices
    }
    pub fn project(&self, key: &str) -> Result<Project, String> {
        let names = self.choices();
        let mut matches = names.iter().filter(|(_, title)| title == key);
        let key = if self.modules.contains_key(key) {
            key
        } else {
            let found = matches
                .next()
                .ok_or_else(|| format!("Unknown module: {key}"))?;
            if matches.next().is_some() {
                return Err("Ambiguous specialization; use the full module name.".into());
            }
            &found.0
        };
        let mut pending = vec![key.to_string()];
        let mut visited = std::collections::BTreeSet::from([key.to_string()]);
        while let Some(module) = pending.pop() {
            for ty in self.modules[&module].cells.values().map(|c| &c.ty) {
                if self
                    .modules
                    .get(ty)
                    .is_some_and(|m| !m.attributes.contains_key("blackbox"))
                    && visited.insert(ty.clone())
                {
                    pending.push(ty.clone())
                }
            }
        }
        let total = visited.len();
        progress::advance(progress::DESIGN, 0.);
        progress::count("Diagrams", 0, total)?;
        let mut project = self.single_project(key)?;
        visited.remove(key);
        for ty in visited {
            progress::advance(progress::DESIGN, (1 + project.modules.len()) as f32 / total as f32);
            progress::count("Diagrams", 1 + project.modules.len(), total)?;
            project
                .modules
                .insert(ty.clone(), self.single_project(&ty)?);
        }
        progress::count("Diagrams", total, total)?;
        Ok(project)
    }
    fn single_project(&self, key: &str) -> Result<Project, String> {
        let m = self
            .modules
            .get(key)
            .ok_or_else(|| format!("Unknown module: {key}"))?;
        let (blocks, shared) = self.blocks(key, m)?;
        let mut project = projection::project(self, key, &blocks, &shared)?;
        for instance in project.instances.values_mut() {
            if let Some(cell) = instance.rtl_cell.as_ref().and_then(|k| m.cells.get(k)) {
                instance.rtl_source.clone_from(&cell.source);
            }
        }
        retention::show(&mut project, &m.removed);
        Ok(project)
    }
}

/// Count each imported sheet once, matching the CLI sheets collection.
/// A shared module definition is not expanded into every hierarchy path.
#[derive(Default, serde::Serialize)]
pub struct ImportSummary {
    pub status: &'static str,
    pub complete_sheets: usize,
    pub partial_sheets: usize,
    pub sheets: usize,
    pub black_boxes: usize,
    pub trace_blocked: usize,
    pub failed: usize,
}
impl ImportSummary {
    pub fn new(project: &Project) -> Self {
        let limits = crate::trace_settings::Limits::load();
        let mut summary = Self::default();
        for sheet in std::iter::once(project).chain(project.modules.values()) {
            summary.sheets += 1;
            let before = summary.black_boxes;
            for instance in sheet.instances.values() {
                let d = &sheet.definitions[&instance.definition];
                if d.trace_blocked && d.rtl_type.is_none() && d.review_boundary.is_none() {
                    // Older review snapshots only retained the failure bit.
                    summary.black_boxes += 1;
                    summary.trace_blocked += 1;
                    summary.failed += 1;
                    continue;
                }
                if let Some(boundary) = d.review_boundary {
                    if !boundary.analog {
                        summary.black_boxes += 1;
                        summary.trace_blocked += usize::from(d.trace_blocked || boundary.limited);
                        summary.failed += usize::from(d.trace_blocked);
                    }
                    continue;
                }
                let Some(ty) = d.rtl_type.as_deref() else {
                    continue;
                };
                if d.kind != crate::model::Kind::Module
                    || ty.starts_with("SIW_analog_")
                    || project.modules.contains_key(ty)
                    || sheet.modules.contains_key(ty)
                {
                    continue;
                }
                summary.black_boxes += 1;
                summary.trace_blocked += usize::from(limits.stop(d));
                summary.failed += usize::from(d.trace_blocked);
            }
            if summary.black_boxes > before {
                summary.partial_sheets += 1;
            } else {
                summary.complete_sheets += 1;
            }
        }
        summary.status = if summary.black_boxes == 0 { "Complete" } else { "Partial" };
        summary
    }
}
impl std::fmt::Display for ImportSummary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} · {} sheets ({} partial) · {} black boxes · {} Trace blocked · {} unresolved",
            self.status, self.sheets, self.partial_sheets, self.black_boxes, self.trace_blocked, self.failed
        )
    }
}
