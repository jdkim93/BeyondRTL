//! Structural import of a single elaborated module in Yosys write_json format.
mod blocks;
mod frontend;
pub use frontend::TopImport;
mod projection;
#[cfg(test)]
mod tests;
use crate::model::Project;
use serde::Deserialize;
use std::{collections::BTreeMap, fs::File, io::BufReader, path::Path};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(untagged)]
enum Bit {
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
#[derive(Deserialize)]
struct Cell {
    #[serde(rename = "type")]
    ty: String,
    port_directions: BTreeMap<String, String>,
    connections: BTreeMap<String, Vec<Bit>>,
}
#[derive(Deserialize)]
struct Module {
    ports: BTreeMap<String, Interface>,
    cells: BTreeMap<String, Cell>,
    #[serde(default)]
    attributes: BTreeMap<String, serde_json::Value>,
}
#[derive(Deserialize)]
pub struct Netlist {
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
        let mut project = self.single_project(key)?;
        let mut pending = vec![key.to_string()];
        let mut visited = std::collections::BTreeSet::from([key.to_string()]);
        while let Some(module) = pending.pop() {
            for ty in self.modules[&module].cells.values().map(|c| &c.ty) {
                if self.modules.contains_key(ty) && visited.insert(ty.clone()) {
                    project.modules.insert(ty.clone(), self.single_project(ty)?);
                    pending.push(ty.clone());
                }
            }
        }
        Ok(project)
    }
    fn single_project(&self, key: &str) -> Result<Project, String> {
        let m = self
            .modules
            .get(key)
            .ok_or_else(|| format!("Unknown module: {key}"))?;
        let blocks = self.blocks(key, m)?;
        projection::project(self, self.title(key), &blocks)
    }
}
