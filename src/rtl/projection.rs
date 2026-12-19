//! Derive drawable port spans from exact bit connectivity and pack the view.
use super::{blocks::Block, Bit, Netlist};
use crate::model::{End, Id, Project};
use std::collections::BTreeMap;
type Terminal = (usize, usize, usize);
pub(super) fn project(
    netlist: &Netlist,
    module_key: &str,
    blocks: &[Block],
    shared: &super::inout::Shared,
) -> Result<Project, String> {
    let module_title = netlist.title(module_key);
    // Group adjacent bits only when every endpoint advances in lockstep.
    // Slices, concatenations, and replicated constants therefore keep their exact wiring.
    let mut endpoints: BTreeMap<&Bit, Vec<Terminal>> = BTreeMap::new();
    let mut split_before = std::collections::BTreeSet::new();
    let is_array = |owner: &str, name: &str| {
        matches!(
            netlist
                .real_ports
                .get(netlist.title(owner))
                .and_then(|ports| ports.get(name)),
            Some(super::RealPort::Array { .. })
        )
    };
    for (bi, b) in blocks.iter().enumerate() {
        for (pi, p) in b.pins.iter().enumerate() {
            if is_array(
                if b.original.is_some() {
                    &b.ty
                } else {
                    module_key
                },
                &p.name,
            ) {
                split_before.extend(p.bits.iter().skip(1));
            }
            // Keep removed-only lanes separate from genuinely unused neighbors
            // on both sides of a hierarchical connection.
            if let Some(child) = netlist
                .modules
                .get(&b.ty)
                .filter(|m| !p.output && !m.pruned_inputs.is_empty())
            {
                if let Some(port) = child.ports.get(&p.name) {
                    for (j, pair) in port.bits.windows(2).enumerate() {
                        if child.pruned_inputs.contains(&pair[0])
                            != child.pruned_inputs.contains(&pair[1])
                        {
                            if let Some(bit) = p.bits.get(j + 1) {
                                split_before.insert(bit);
                            }
                        }
                    }
                }
            }
            for (offset, bit) in p.bits.iter().enumerate() {
                if shared.omit.contains(&(bi, pi, offset)) || *bit == Bit::Open {
                    continue;
                }
                endpoints.entry(bit).or_default().push((bi, pi, offset));
            }
        }
    }
    let pruned = &netlist.modules[module_key].pruned_inputs;
    let consecutive = |a: &Bit, b: &Bit| {
        if *a == Bit::Open {
            return *b == Bit::Open;
        }
        if split_before.contains(b) || pruned.contains(a) != pruned.contains(b) {
            return false;
        }
        let x = &endpoints[a];
        let y = &endpoints[b];
        x.len() == y.len()
            && x.iter()
                .zip(y)
                .all(|(&(i, j, k), &next)| next == (i, j, k + 1))
    };
    let mut missing = BTreeMap::new();
    for (bit, ends) in &endpoints {
        if !ends.iter().any(|&(i, j, _)| blocks[i].pins[j].output) {
            missing.insert(*bit, format!("{bit:?}"));
        }
    }
    if !missing.is_empty() {
        for (name, n) in &netlist.modules[module_key].netnames {
            if n.hide_name != 0 {
                continue;
            }
            for (i, bit) in n.bits.iter().enumerate() {
                if let Some(s) = missing.get_mut(bit) {
                    let lane = if n.upto == 0 { i } else { n.bits.len() - 1 - i };
                    *s = if n.bits.len() == 1 {
                        name.clone()
                    } else {
                        format!("{name}[{}]", n.offset.saturating_add(lane as i64))
                    };
                }
            }
        }
    }
    let mut project = Project::empty();
    project.name = module_title.to_owned();
    let mut sources = BTreeMap::new();
    let mut loads = vec![];
    let mut columns = [0usize; 4];
    let mut y = [0.0_f32; 4];
    let mut definitions = BTreeMap::<_, Id>::new();
    for (bi, b) in blocks.iter().enumerate() {
        let mut spans = vec![];
        let mut schema = vec![];
        let mut gaps = vec![];
        let mut ranges = vec![];
        let mut origins = vec![];
        for (pi, p) in b.pins.iter().enumerate() {
            let owner = if b.original.is_some() {
                b.ty.as_str()
            } else {
                module_key
            };
            let real_array = is_array(owner, &p.name);
            let decl = netlist
                .modules
                .get(owner)
                .and_then(|m| m.ports.get(super::inout::base(&p.name).unwrap_or(&p.name)))
                .filter(|d| d.offset != 0 || d.upto != 0);
            let index = |i: usize| -> Result<i64, String> {
                let Some(d) = decl else { return Ok(i as i64) };
                let j = if d.upto != 0 { p.bits.len() - 1 - i } else { i };
                d.offset
                    .checked_add(j as i64)
                    .ok_or("Invalid port offset".into())
            };
            let mut lo = 0;
            while lo < p.bits.len() {
                if shared.omit.contains(&(bi, pi, lo)) {
                    lo += 1;
                    continue;
                }
                let common = shared.nets.contains(&p.bits[lo]);
                let io = super::inout::base(&p.name).filter(|_| common && b.original.is_some());
                let mut hi = lo + 1;
                while hi < p.bits.len()
                    && !real_array
                    && !shared.omit.contains(&(bi, pi, hi))
                    && common == shared.nets.contains(&p.bits[hi])
                    && !missing.contains_key(&p.bits[lo])
                    && consecutive(&p.bits[hi - 1], &p.bits[hi])
                {
                    hi += 1;
                }
                let (left, right) = (index(hi - 1)?, index(lo)?);
                ranges.push((real_array || decl.is_some()).then_some([left, right]));
                let name = io.unwrap_or(&p.name);
                let label = if !real_array && hi - lo == p.bits.len() {
                    name.to_owned()
                } else if hi == lo + 1 {
                    format!("{}[{right}]", name)
                } else {
                    format!("{}[{left}:{right}]", name)
                };
                let width =
                    u16::try_from(hi - lo).map_err(|_| "Port exceeds project width limit")?;
                origins.push((
                    io.map_or_else(|| p.name.clone(), |n| format!("{n} (inout)")),
                    lo,
                ));
                schema.push((label, p.output, width));
                let bit = &p.bits[lo];
                gaps.push(if *bit == Bit::Open {
                    Some("Open".into())
                } else {
                    missing.get(bit).cloned()
                });
                spans.push(bit);
                lo = hi;
            }
        }
        let key = (
            b.ty.clone(),
            schema.clone(),
            origins.clone(),
            gaps.clone(),
            ranges.clone(),
        );
        let outputs = schema.iter().filter(|(_, o, _)| *o).count();
        let height = 142. + 24. * outputs.max(schema.len() - outputs) as f32;
        if y[b.column] > 0. && y[b.column] + height > 2400. {
            columns[b.column] += 1;
            y[b.column] = 0.;
        }
        let position = [columns[b.column] as f32, y[b.column] + 30.];
        let id = if let Some(&definition) = definitions.get(&key) {
            project.instantiate(definition, position)
        } else {
            let id = project.place(b.kind, position);
            let def = project.instances[&id].definition;
            for (_, output, _) in &schema {
                project.add_port(id, *output);
            }
            let d = project.definitions.get_mut(&def).unwrap();
            if b.original.is_none() {
                d.boundary_output = match b.name.as_str() {
                    "$inputs" => Some(false),
                    "$outputs" => Some(true),
                    _ => None,
                };
            }
            d.rtl_type = b.original.as_ref().map(|_| b.ty.clone());
            d.trace_blocked =
                netlist.stopped.contains(netlist.title(&b.ty)) || netlist.stopped.contains(&b.ty);
            d.name = netlist.title(&b.ty).to_string();
            let types = netlist.real_ports.get(if d.boundary_output.is_some() {
                module_title
            } else {
                d.name.as_str()
            });
            for ((((p, (label, _, width)), origin), range), gap) in d
                .ports
                .iter_mut()
                .zip(&schema)
                .zip(origins)
                .zip(ranges)
                .zip(gaps)
            {
                p.rtl_gap = gap;
                p.rtl_range = range;
                p.real_type = types
                    .and_then(|ports| ports.get(&origin.0))
                    .map(|ty| match *ty {
                        super::RealPort::Scalar(t) | super::RealPort::Array { element: t } => t,
                    });
                p.rtl_span = Some(origin);
                p.name = label.clone();
                p.width = *width;
            }
            if d.boundary_output == Some(false) {
                for (port, bit) in d.ports.iter_mut().zip(&spans) {
                    port.rtl_pruned = pruned.contains(*bit);
                }
            }
            definitions.insert(key, def);
            id
        };
        let inst = project.instances.get_mut(&id).unwrap();
        inst.name = b.name.clone();
        inst.rtl_cell = b.original.clone();
        let ports = &project.definitions[&inst.definition].ports;
        y[b.column] += height;
        for (bit, port) in spans.into_iter().zip(ports) {
            let end = End {
                instance: id,
                port: port.id,
            };
            if port.rtl_gap.is_some() {
                continue;
            }
            if port.output {
                if sources.insert(bit, end).is_some() {
                    return Err(format!("Multiple drivers at {bit:?}"));
                }
            } else {
                loads.push((bit, end));
            }
        }
    }
    // Pack dense logic into columns while retaining distinct I/O and FF regions.
    let mut widths = BTreeMap::<usize, f32>::new();
    for (b, (id, xy)) in blocks.iter().zip(project.layout.iter_mut()) {
        let preceding: usize = (0..b.column)
            .filter(|c| y[*c] > 0.)
            .map(|c| columns[c] + 1)
            .sum();
        let column = preceding + xy[0] as usize;
        xy[0] = column as f32;
        let width = project.definitions[&project.instances[id].definition].diagram_width();
        let entry = widths.entry(column).or_default();
        *entry = entry.max(width);
    }
    let mut x = 30.;
    for width in widths.values_mut() {
        let next = x + *width + 126.;
        *width = x;
        x = next;
    }
    for xy in project.layout.values_mut() {
        xy[0] = widths[&(xy[0] as usize)];
    }
    for (bit, to) in loads {
        let from = *sources
            .get(bit)
            .ok_or_else(|| format!("Undriven bit {bit:?}"))?;
        if project.port(from).unwrap().width != project.port(to).unwrap().width {
            return Err("Mismatched span widths".into());
        }
        // Each projected input span is emitted once. Avoid rescanning all
        // earlier wires for every load; validate the complete sheet below.
        project.connections.push(crate::model::Wire {
            from,
            to,
            source_lsb: 0,
            width: project.port(to).unwrap().width,
            group: None,
        });
    }
    project.validate()?;
    Ok(project)
}
