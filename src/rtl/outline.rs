//! Contract only freshly projected RTL. Manual and legacy projects stay editable.
use super::{grouping, progress, Module, Netlist, Tags};
use crate::{
    audit::Transfer,
    logic_block::{LogicPath, Stage},
    model::{End, Id, Kind, Project},
    trace::{Graph, Pin},
};
use std::collections::{BTreeMap, BTreeSet};

impl Netlist {
    pub fn outline(&self, key: &str, warnings: &mut Vec<String>) -> Result<Project, String> {
        let mut p = self.project(key)?;
        let top = if self.modules.contains_key(key) {
            key
        } else {
            self.modules
                .keys()
                .find(|k| self.title(k) == key)
                .ok_or("Missing module")?
        };
        let mut modules = std::mem::take(&mut p.modules);
        let mut regions = Project::empty();
        let mut owners = BTreeMap::new();
        let keys: Vec<_> = modules
            .keys()
            .filter(|k| self.regions.contains_key(self.title(k)))
            .cloned()
            .collect();
        for key in keys {
            owners.insert(key.clone(), self.regions[self.title(&key)].clone());
            regions
                .modules
                .insert(key.clone(), modules.remove(&key).unwrap());
        }
        for key in self.regions.keys() {
            if !owners.keys().any(|ty| self.title(ty) == key) {
                return Err(format!(
                    "Lost Slang analysis boundary for {}",
                    self.regions[key]
                ));
            }
        }
        let total = 1 + modules.len();
        for (i, (key, sheet)) in std::iter::once((top, &mut p))
            .chain(modules.iter_mut().map(|(k, v)| (k.as_str(), v)))
            .enumerate()
        {
            progress::advance(progress::GROUPING, i as f32 / total as f32);
            progress::count(&format!("Logic blocks · {}", sheet.name), i, total)?;
            let empty = Tags::default();
            let tags = self.tags.get(self.title(key)).unwrap_or(&empty);
            let m = &self.modules[key];
            let names = grouping::partition(sheet, &owners)?;
            let signals = self.signal_tags(sheet, m, tags, warnings);
            let signals = contract(sheet, m, names, signals, &regions)?;
            for (id, block) in &mut sheet.logic_blocks {
                block.siw_id = tags.block_ids.get(&sheet.instances[id].name).cloned();
            }
            super::signals::assign(sheet, signals)?;
            for group in sheet.groups.values_mut() {
                group.siw_id = tags.group_ids.get(&group.name).cloned();
            }
        }
        progress::count("Logic blocks", total, total)?;
        p.modules = modules;
        p.import_diagnostics = warnings.clone();
        progress::advance(progress::VALIDATION, 0.);
        progress::count("Validating design", 0, 1)?;
        p.validate()?;
        progress::count("Validating design", 1, 1)?;
        progress::advance(progress::VALIDATION, 1.);
        Ok(p)
    }
}

// Only the first sequential crossing describes the input role. A downstream
// data FF must not relabel an upstream clock/reset path as data.
fn stage(g: &Graph, n: Pin) -> Stage {
    match g.input_roles.get(&n).copied() {
        Some("clock") => Stage::Clock,
        Some("enable") => Stage::Enable,
        Some("reset") => Stage::Reset,
        Some("data") => Stage::Data,
        Some("set") => Stage::Set,
        _ => Stage::Unknown,
    }
}

fn paths(
    g: &Graph,
    owner: &[Option<Id>],
    inputs: BTreeMap<End, Vec<Pin>>,
    outputs: &BTreeMap<Pin, Id>,
    p: &mut Project,
) -> Result<(), String> {
    let total = inputs.len();
    for (i, (end, seeds)) in inputs.into_iter().enumerate() {
        if total > 128 && i % 128 == 0 {
            progress::count(&format!("{} · inputs", p.name), i, total)?;
        }
        let width = g.pins[seeds[0]].width;
        let identity = Transfer {
            start: [0; 2],
            width: [width; 2],
            parallel: true,
        };
        let mut todo: Vec<_> = seeds
            .into_iter()
            .map(|n| (n, identity, Stage::Combi, false))
            .collect();
        let mut seen = BTreeSet::new();
        let mut reached = BTreeMap::new();
        while let Some((n, t, mut role, uncertain)) = todo.pop() {
            if !seen.insert((n, t, role, uncertain)) {
                continue;
            }
            if let Some(&to) = outputs.get(&n) {
                reached
                    .entry((t, role, uncertain))
                    .or_insert_with(BTreeSet::new)
                    .insert(to);
            }
            if role == Stage::Combi
                && !g.pins[n].output
                && matches!(
                    g.roles[&g.pins[n].block],
                    crate::model::BlockRole::Design(Kind::Sequential)
                        | crate::model::BlockRole::Auxiliary(Kind::Sequential)
                )
            {
                role = stage(g, n);
            }
            for &edge in &g.down[n] {
                let e = &g.edges[edge];
                if owner[e.b] == Some(end.instance) {
                    if let Some(next) = t.then(e.transfer) {
                        todo.push((e.b, next, role, uncertain || e.kind.uncertain()));
                    }
                }
            }
        }
        p.logic_blocks
            .get_mut(&end.instance)
            .unwrap()
            .paths
            .as_mut()
            .unwrap()
            .extend(
                reached
                    .into_iter()
                    .map(|((transfer, stage, uncertain), to)| LogicPath {
                        from: end.port,
                        to: to.into_iter().collect(),
                        transfer,
                        stage,
                        uncertain,
                    }),
            );
    }
    Ok(())
}

fn port(
    p: &mut Project,
    host: Id,
    original: End,
    output: bool,
    label: &str,
    bounds: Option<[i64; 2]>,
    used: &mut BTreeSet<(Id, String)>,
) -> End {
    let mut q = p.port(original).unwrap().clone();
    q.id = p.id();
    q.output = output;
    q.rtl_span = None;
    q.rtl_range = bounds.or(q.rtl_range);
    q.name = label.to_string();
    let mut suffix = 1;
    while !used.insert((host, q.name.clone())) {
        suffix += 1;
        q.name = format!("{label}_{suffix}");
    }
    let end = End {
        instance: host,
        port: q.id,
    };
    p.definitions
        .get_mut(&p.instances[&host].definition)
        .unwrap()
        .ports
        .push(q);
    end
}

fn contract(
    p: &mut Project,
    m: &Module,
    names: BTreeMap<Id, String>,
    signals: BTreeMap<End, String>,
    regions: &Project,
) -> Result<BTreeMap<End, String>, String> {
    if names.is_empty() {
        return Ok(signals);
    }
    let mut mapped = BTreeMap::new();
    let g = Graph::import_sheet(p, regions);
    let mut by_name = BTreeMap::new();
    let mut host = BTreeMap::new();
    for (&id, name) in &names {
        let h = *by_name.entry(name).or_insert_with(|| {
            let h = p.place_logic_block([0.; 2]);
            let i = p.instances.get_mut(&h).unwrap();
            i.name = name.clone();
            p.definitions.get_mut(&i.definition).unwrap().name = name.clone();
            p.logic_blocks.get_mut(&h).unwrap().paths = Some(vec![]);
            h
        });
        host.insert(id, h);
    }
    let owner: Vec<_> = g
        .pins
        .iter()
        .map(|q| host.get(&q.block[0]).copied())
        .collect();
    let pin = |e: End| g.ids[&(vec![e.instance], e.port)];
    let mut outputs = BTreeMap::new();
    let mut inputs = BTreeMap::<End, Vec<Pin>>::new();
    let mut shared = BTreeMap::new();
    let mut used = BTreeSet::new();
    let mut net_names = BTreeMap::new();
    for (name, net) in &m.netnames {
        if net.hide_name != 0 {
            continue;
        }
        for (offset, bit) in net.bits.iter().enumerate() {
            if matches!(bit, super::Bit::Signal(_)) {
                net_names
                    .entry(bit)
                    .or_insert((name, offset, net.bits.len()));
            }
        }
    }
    for mut w in std::mem::take(&mut p.connections) {
        let a = host.get(&w.from.instance).copied();
        let b = host.get(&w.to.instance).copied();
        if a.is_some() && a == b {
            continue;
        }
        let source = w.from;
        let sink = w.to;
        let q = p.port(source).unwrap();
        let (name, offset) = q.rtl_span.as_ref().unwrap();
        let explicit = |id| {
            p.definitions[&p.instances[&id].definition]
                .rtl_type
                .as_ref()
                .is_some_and(|k| regions.modules.contains_key(k))
        };
        let declared_input = explicit(sink.instance);
        let declared_output = explicit(source.instance);
        let label = p.instances[&source.instance]
            .rtl_cell
            .as_ref()
            .and_then(|k| m.cells.get(k))
            .and_then(|c| c.connections.get(name))
            .and_then(|bits| bits.get(*offset))
            .and_then(|bit| net_names.get(bit))
            .map(|(n, i, width)| {
                if *width == usize::from(q.width) {
                    n.to_string()
                } else {
                    format!("{n}[{}:{i}]", i + usize::from(q.width) - 1)
                }
            })
            .unwrap_or_else(|| {
                if a.is_some() {
                    p.port(w.to).unwrap().name.clone()
                } else {
                    q.name.clone()
                }
            });
        if let Some(h) = a {
            let label = if declared_output {
                p.port(source).unwrap().name.clone()
            } else {
                label.clone()
            };
            let id = *outputs
                .entry(pin(source))
                .or_insert_with(|| port(p, h, source, true, &label, None, &mut used).port);
            w.from = End {
                instance: h,
                port: id,
            };
        }
        if let Some(h) = b {
            let slice = p.instances[&sink.instance]
                .rtl_cell
                .as_ref()
                .and_then(|cell| m.input_slices.get(cell))
                .and_then(|ports| {
                    let q = p.port(sink)?;
                    let (name, offset) = q.rtl_span.as_ref()?;
                    let (bus, right, step) = ports.get(name)?;
                    let r = right + step * *offset as i64;
                    let l = r + step * i64::from(q.width - 1);
                    Some((bus, [l, r]))
                });
            let label = if let Some((bus, [l, r])) = slice {
                if l == r {
                    format!("{bus}[{r}]")
                } else {
                    format!("{bus}[{l}:{r}]")
                }
            } else if declared_input {
                p.port(sink).unwrap().name.clone()
            } else {
                label
            };
            // Two named RTL inputs may be aliases of the same physical driver.
            // Deduplicate primitive fanout, but keep distinct declared inputs.
            let input = *shared
                .entry((h, source, declared_input.then(|| label.clone())))
                .or_insert_with(|| {
                    port(
                        p,
                        h,
                        w.to,
                        false,
                        &label,
                        slice.map(|(_, range)| range),
                        &mut used,
                    )
                });
            let sinks = inputs.entry(input).or_default();
            sinks.push(pin(w.to));
            if sinks.len() > 1 {
                continue;
            }
            w.to = input;
        }
        if let Some(group) = signals.get(&sink) {
            mapped.insert(w.to, group.clone());
        }
        p.connections.push(w);
    }
    // Undriven inputs stay visible and can be connected later, with no invented driver.
    for (n, q) in g.pins.iter().enumerate() {
        if let Some(h) = owner[n] {
            if q.block.len() == 1 && !q.output && g.up[n].is_empty() {
                let e = End {
                    instance: q.block[0],
                    port: q.id,
                };
                let label = p
                    .port(e)
                    .unwrap()
                    .rtl_gap
                    .as_deref()
                    .unwrap_or(&q.name)
                    .to_owned();
                let input = port(p, h, e, false, &label, None, &mut used);
                inputs.insert(input, vec![n]);
            }
        }
    }
    paths(&g, &owner, inputs, &outputs, p)?;
    p.instances.retain(|id, _| !host.contains_key(id));
    p.layout.retain(|id, _| !host.contains_key(id));
    let defs: BTreeSet<_> = p.instances.values().map(|i| i.definition).collect();
    p.definitions.retain(|id, _| defs.contains(id));
    pack(p);
    Ok(mapped)
}

fn pack(p: &mut Project) {
    let mut x = 30f32;
    for column in 0..5 {
        let mut width = 0f32;
        let mut y = 30.;
        for (&id, i) in &p.instances {
            let d = &p.definitions[&i.definition];
            let col = match d.boundary_output {
                Some(false) => 0,
                Some(true) => 3,
                None if d.removed() => 4,
                None if p.logic_blocks.contains_key(&id) => 2,
                _ => 1,
            };
            if col != column {
                continue;
            }
            let outs = d.ports.iter().filter(|q| q.output).count();
            let height = 142. + 24. * outs.max(d.ports.len() - outs) as f32;
            if y > 30. && y + height > 2400. {
                x += width + 126.;
                y = 30.;
                width = 0.;
            }
            p.layout.insert(id, [x, y]);
            width = width.max(d.diagram_width());
            y += height;
        }
        if width > 0. {
            x += width + 126.;
        }
    }
}
