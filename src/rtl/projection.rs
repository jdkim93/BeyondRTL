//! Derive drawable port spans from exact bit connectivity and pack the view.
use super::{blocks::Block, Bit, Netlist};
use crate::model::{End, Id, Project};
use std::collections::BTreeMap;
type Terminal = (usize, usize, usize);
pub(super) fn project(
    netlist: &Netlist,
    module_title: &str,
    blocks: &[Block],
) -> Result<Project, String> {
    // Group adjacent bits only when every endpoint advances in lockstep.
    // Slices, concatenations, and replicated constants therefore keep their exact wiring.
    let mut endpoints: BTreeMap<&Bit, Vec<Terminal>> = BTreeMap::new();
    for (bi, b) in blocks.iter().enumerate() {
        for (pi, p) in b.pins.iter().enumerate() {
            for (offset, bit) in p.bits.iter().enumerate() {
                endpoints.entry(bit).or_default().push((bi, pi, offset));
            }
        }
    }
    let consecutive = |a: &Bit, b: &Bit| {
        let x = &endpoints[a];
        let y = &endpoints[b];
        x.len() == y.len()
            && x.iter()
                .zip(y)
                .all(|(&(i, j, k), &next)| next == (i, j, k + 1))
    };
    let mut project = Project::empty();
    project.name = module_title.to_owned();
    let mut sources = BTreeMap::new();
    let mut loads = vec![];
    let mut columns = [0usize; 4];
    let mut y = [0.0_f32; 4];
    let mut definitions = BTreeMap::<(String, Vec<(String, bool, u16)>), Id>::new();
    for b in blocks {
        let mut spans = vec![];
        let mut schema = vec![];
        let mut origins = vec![];
        for p in &b.pins {
            let mut lo = 0;
            while lo < p.bits.len() {
                let mut hi = lo + 1;
                while hi < p.bits.len() && consecutive(&p.bits[hi - 1], &p.bits[hi]) {
                    hi += 1;
                }
                let label = if hi - lo == p.bits.len() {
                    p.name.clone()
                } else if hi == lo + 1 {
                    format!("{}[{lo}]", p.name)
                } else {
                    format!("{}[{}:{lo}]", p.name, hi - 1)
                };
                let width =
                    u16::try_from(hi - lo).map_err(|_| "Port exceeds project width limit")?;
                origins.push((p.name.clone(), lo));
                schema.push((label, p.output, width));
                spans.push(&p.bits[lo]);
                lo = hi;
            }
        }
        let key = (b.ty.clone(), schema.clone());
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
            d.name = netlist.title(&b.ty).to_string();
            for ((p, (label, _, width)), origin) in d.ports.iter_mut().zip(&schema).zip(origins) {
                p.rtl_span = Some(origin);
                p.name = label.clone();
                p.width = *width;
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
