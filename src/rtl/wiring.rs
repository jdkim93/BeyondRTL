//! Bind Slang's occurrence-qualified physical wires to the corresponding Yosys
//! lane IDs. Never use the source location of a surviving operator as a driver.
use super::{Bit, Module, Netlist};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

// Instance -> analysis port -> (bus name, original right index, index step).
pub(super) type InputSlices = BTreeMap<String, BTreeMap<String, (String, i64, i64)>>;

#[derive(Deserialize)]
pub(super) struct Sheet {
    slices: InputSlices,
    ports: BTreeMap<String, (bool, usize)>,
    children: BTreeMap<String, String>,
    links: Vec<(Endpoint, Endpoint, usize)>,
}

// Empty instance denotes the containing module's own connector.
#[derive(Deserialize, Debug)]
struct Endpoint(String, String, usize);
impl Endpoint {
    fn bits<'a>(&self, m: &'a mut Module, width: usize) -> Option<&'a mut [Bit]> {
        let bits = if self.0.is_empty() {
            &mut m.ports.get_mut(&self.1)?.bits
        } else {
            m.cells.get_mut(&self.0)?.connections.get_mut(&self.1)?
        };
        bits.get_mut(self.2..self.2.checked_add(width)?)
    }
}

pub(super) fn bind(
    net: &mut Netlist,
    top: &str,
    mut structure: BTreeMap<String, Sheet>,
) -> Result<(), String> {
    let mut todo = vec![(top.to_owned(), top.to_owned())];
    let mut seen = BTreeSet::new();
    while let Some((path, key)) = todo.pop() {
        let Some(sheet) = structure.remove(&path) else {
            continue;
        };
        if !seen.insert(key.clone()) {
            continue;
        }
        let Some(m) = net.modules.get_mut(&key) else {
            continue;
        };
        if m.attributes.contains_key("blackbox") {
            continue;
        }
        m.input_slices = sheet.slices;
        for (name, (output, width)) in sheet.ports {
            if let Some(port) = m.ports.get_mut(&name) {
                if port.bits.len() != width || (port.direction == "output") != output {
                    return Err(format!("Slang port mismatch at {path}.{name}"));
                }
                port.direction = if output { "output" } else { "input" }.into();
            }
        }
        for (name, ty) in &sheet.children {
            let Some(cell) = m.cells.get(name) else {
                if net.regions.contains_key(ty) {
                    return Err(format!("Missing analysis region {path}.{name}"));
                }
                continue;
            };
            if !net.regions.contains_key(ty) {
                todo.push((format!("{path}.{name}"), cell.ty.clone()));
            }
        }
        for (source, sink, width) in sheet.links {
            let critical = [&source, &sink].iter().any(|e| {
                sheet
                    .children
                    .get(&e.0)
                    .is_some_and(|ty| net.regions.contains_key(ty))
            });
            let wired = source.bits(m, width).map(|b| b.to_vec()).and_then(|bits| {
                sink.bits(m, width)?.clone_from_slice(&bits);
                Some(())
            });
            if wired.is_none() && critical {
                return Err(format!(
                    "Missing Slang boundary at {path}: {source:?} -> {sink:?}"
                ));
            }
        }
    }
    Ok(())
}
