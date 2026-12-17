//! Map module boundaries, cells and literals to view blocks.
use super::{Bit, Module, Netlist};
use crate::model::Kind;
use std::collections::BTreeMap;
pub(super) struct Pin {
    pub(super) name: String,
    pub(super) output: bool,
    pub(super) bits: Vec<Bit>,
}
pub(super) struct Block {
    pub(super) original: Option<String>,
    pub(super) name: String,
    pub(super) ty: String,
    pub(super) kind: Kind,
    pub(super) pins: Vec<Pin>,
    pub(super) column: usize,
}

fn direction(s: &str) -> Result<bool, String> {
    match s {
        "input" => Ok(false),
        "output" => Ok(true),
        _ => Err(format!("Unsupported port direction: {s}")),
    }
}
impl Netlist {
    fn classify(&self, ty: &str) -> Result<Kind, String> {
        let hierarchical = self.modules.contains_key(ty);
        let seq = matches!(ty, "$mem_v2" | "$sr")
            || ty.starts_with('$') && (ty.contains("dff") || ty.contains("latch"));
        if ty.starts_with("SIW_analog_state_")
            && self
                .modules
                .get(ty)
                .is_some_and(|m| m.attributes.contains_key("blackbox"))
        {
            return Ok(Kind::Sequential);
        }
        Ok(if hierarchical {
            Kind::Module
        } else if seq {
            Kind::Sequential
        } else if matches!(
            ty,
            "$buf"
                | "$tribuf"
                | "$mux"
                | "$pmux"
                | "$bmux"
                | "$demux"
                | "$bwmux"
                | "$bweqx"
                | "$add"
                | "$sub"
                | "$mul"
                | "$div"
                | "$mod"
                | "$neg"
                | "$pos"
                | "$and"
                | "$or"
                | "$xor"
                | "$xnor"
                | "$not"
                | "$logic_not"
                | "$logic_and"
                | "$logic_or"
                | "$reduce_and"
                | "$reduce_or"
                | "$reduce_xor"
                | "$reduce_xnor"
                | "$reduce_bool"
                | "$eq"
                | "$eqx"
                | "$ne"
                | "$nex"
                | "$lt"
                | "$le"
                | "$gt"
                | "$ge"
                | "$shl"
                | "$shr"
                | "$sshl"
                | "$sshr"
                | "$shift"
                | "$shiftx"
                | "$concat"
                | "$slice"
        ) {
            Kind::Combi
        } else {
            return Err(format!("Unsupported cell or unresolved module {ty}"));
        })
    }
    pub(super) fn blocks(
        &self,
        module_name: &str,
        m: &Module,
    ) -> Result<(Vec<Block>, super::inout::Shared), String> {
        let mut blocks = vec![];
        for (dir, name, column) in [("input", "$inputs", 0), ("output", "$outputs", 3)] {
            let mut pins = vec![];
            for (n, p) in &m.ports {
                if p.direction == "inout" {
                    pins.push(Pin {
                        name: format!("{n} ({dir})"),
                        output: dir == "input",
                        bits: p.bits.clone(),
                    });
                    continue;
                }
                direction(&p.direction)?;
                if p.direction == dir {
                    pins.push(Pin {
                        name: n.clone(),
                        output: dir == "input",
                        bits: p.bits.clone(),
                    });
                }
            }
            if !pins.is_empty() {
                blocks.push(Block {
                    original: None,
                    name: name.into(),
                    ty: format!("{} {dir} ports", self.title(module_name)),
                    kind: Kind::Module,
                    pins,
                    column,
                });
            }
        }
        let mut counts = BTreeMap::new();
        for (name, c) in &m.cells {
            let kind = self.classify(&c.ty)?;
            let mut pins = vec![];
            for (n, bits) in &c.connections {
                if bits.is_empty() && c.ty == "$mem_v2" {
                    continue;
                }
                if bits.is_empty() {
                    if self
                        .modules
                        .get(&c.ty)
                        .and_then(|m| m.ports.get(n))
                        .is_none()
                    {
                        return Err(format!("Unknown open port {name}.{n}"));
                    }
                    continue;
                }
                let dir = c
                    .port_directions
                    .get(n)
                    .ok_or_else(|| format!("Missing direction: {name}.{n}"))?;
                cell_pin(&mut pins, n, dir, bits)?;
            }
            if let Some(child) = self.modules.get(&c.ty) {
                for (n, decl) in &child.ports {
                    if c.connections.get(n).is_none_or(Vec::is_empty) {
                        cell_pin(
                            &mut pins,
                            n,
                            &decl.direction,
                            &vec![Bit::Open; decl.bits.len()],
                        )?;
                    }
                }
            }
            let sequence = counts.entry(&c.ty).or_insert(0);
            *sequence += 1;
            let label = if name.starts_with('$') {
                format!("{}_{sequence}", c.ty.trim_start_matches('$'))
            } else {
                name.clone()
            };
            blocks.push(Block {
                original: Some(name.clone()),
                name: label,
                ty: c.ty.clone(),
                kind,
                pins,
                column: if kind == Kind::Sequential { 2 } else { 1 },
            });
        }
        let mut literals = BTreeMap::new();
        for b in &blocks {
            for p in &b.pins {
                for bit in &p.bits {
                    if let Bit::Literal(v) = bit {
                        if !matches!(v.as_str(), "0" | "1" | "x" | "z") {
                            return Err("Unknown logic literal".into());
                        }
                        literals.insert(v.clone(), bit.clone());
                    }
                }
            }
        }
        if !literals.is_empty() {
            blocks.push(Block {
                original: None,
                name: "$constants".into(),
                ty: "Logic literals".into(),
                kind: Kind::Combi,
                column: 0,
                pins: literals
                    .into_iter()
                    .map(|(s, b)| Pin {
                        name: format!("1'b{s}"),
                        output: true,
                        bits: vec![b],
                    })
                    .collect(),
            });
        }
        let shared = super::inout::resolve(&mut blocks)?;
        Ok((blocks, shared))
    }
}

fn cell_pin(pins: &mut Vec<Pin>, name: &str, dir: &str, bits: &[Bit]) -> Result<(), String> {
    if dir == "inout" {
        for side in ["input", "output"] {
            pins.push(Pin {
                name: format!("{name} ({side})"),
                output: side == "output",
                bits: bits.to_vec(),
            });
        }
    } else {
        pins.push(Pin {
            name: name.into(),
            output: direction(dir)?,
            bits: bits.to_vec(),
        });
    }
    Ok(())
}
