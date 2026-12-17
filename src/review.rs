use crate::model::{End, Id, Kind, Project};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, VecDeque};

#[derive(Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Review {
    #[serde(default)]
    pub hidden_blocks: BTreeSet<Id>,
    #[serde(default)]
    pub hidden_signals: BTreeSet<End>,
    #[serde(default)]
    pub colors: Vec<(End, [u8; 3])>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub borders: std::collections::BTreeMap<Id, [u8; 3]>,
}
impl Review {
    pub fn empty(&self) -> bool {
        self.hidden_blocks.is_empty()
            && self.hidden_signals.is_empty()
            && self.colors.is_empty()
            && self.borders.is_empty()
    }
    pub fn color(&self, end: End) -> Option<[u8; 3]> {
        self.colors.iter().find(|(e, _)| *e == end).map(|(_, c)| *c)
    }
    pub fn set_color(&mut self, end: End, color: [u8; 3]) {
        if let Some((_, c)) = self.colors.iter_mut().find(|(e, _)| *e == end) {
            *c = color;
        } else {
            self.colors.push((end, color));
        }
    }
}
/// Overlapping spans across an instance boundary, including split buses.
pub fn boundary(parent: &Project, end: End, child: &Project) -> Vec<End> {
    let Some(port) = parent.port(end) else {
        return vec![];
    };
    let Some((name, lo)) = &port.rtl_span else {
        return vec![];
    };
    let mut pins = vec![];
    for (&id, i) in &child.instances {
        if child.definitions[&i.definition].boundary_output != Some(port.output) {
            continue;
        }
        for p in &child.definitions[&i.definition].ports {
            if let Some((n, l)) = &p.rtl_span {
                if n == name
                    && *l < lo.saturating_add(port.width as usize)
                    && *lo < l.saturating_add(p.width as usize)
                {
                    pins.push(End {
                        instance: id,
                        port: p.id,
                    });
                }
            }
        }
    }
    pins
}
pub fn role(p: &Project, input: End) -> &'static str {
    let d = &p.definitions[&p.instances[&input.instance].definition];
    let pin = p
        .port(input)
        .and_then(|p| p.rtl_span.as_ref())
        .map(|s| s.0.as_str());
    match (d.kind, d.rtl_type.as_deref(), pin) {
        (Kind::Sequential, _, Some("CLK" | "C")) => "Clock",
        (Kind::Sequential, _, Some("EN" | "E")) => "Enable",
        (Kind::Sequential, _, Some("ARST" | "SRST" | "CLR" | "SET")) => "Reset / set",
        (Kind::Sequential, _, Some("D")) => "Register data",
        (Kind::Sequential, ..) => "Sequential boundary",
        (Kind::Combi, Some("$mux" | "$pmux" | "$bmux" | "$demux" | "$bwmux"), Some("S")) => {
            "Select"
        }
        (Kind::Combi, Some("$mux" | "$pmux" | "$bmux" | "$demux" | "$bwmux"), Some("A" | "B")) => {
            "MUX data"
        }
        (Kind::Combi, ..) => "Combinational input",
        _ => "Port",
    }
}
/// Prove whole-span identity through an imported child using explicit boundary wires.
/// General combinational influence and register outputs are never shorted here.
fn passes(p: &Project, input: End) -> Vec<End> {
    let d = &p.definitions[&p.instances[&input.instance].definition];
    let Some(child) = d.rtl_type.as_ref().and_then(|ty| p.modules.get(ty)) else {
        return vec![];
    };
    let entries = boundary(p, input, child);
    let Some(&entry) = entries.first() else {
        return vec![];
    };
    if entries.len() != 1 || child.port(entry).unwrap().width != p.port(input).unwrap().width {
        return vec![];
    }
    d.ports
        .iter()
        .filter(|q| q.output && q.width == p.port(input).unwrap().width)
        .filter_map(|q| {
            let end = End {
                instance: input.instance,
                port: q.id,
            };
            let exits = boundary(p, end, child);
            (exits.len() == 1
                && child.port(exits[0])?.width == q.width
                && child
                    .connections
                    .iter()
                    .any(|w| w.from == entry && w.to == exits[0] && w.width == q.width))
            .then_some(end)
        })
        .collect()
}
pub fn bypasses(p: &Project) -> Vec<(End, End)> {
    let hidden = &p.review.hidden_blocks;
    if hidden.is_empty() {
        return vec![];
    }
    let mut links = BTreeSet::new();
    for w in &p.connections {
        if hidden.contains(&w.from.instance)
            || !hidden.contains(&w.to.instance)
            || p.review.hidden_signals.contains(&w.from)
            || w.width != p.port(w.to).unwrap().width
        {
            continue;
        }
        let mut todo = VecDeque::from([w.to]);
        let mut seen = BTreeSet::new();
        while let Some(input) = todo.pop_front() {
            if !seen.insert(input) {
                continue;
            }
            for src in passes(p, input) {
                if p.review.hidden_signals.contains(&src) {
                    continue;
                }
                for next in p.connections.iter().filter(|n| n.from == src) {
                    if hidden.contains(&next.to.instance) {
                        if next.width == p.port(next.to).unwrap().width {
                            todo.push_back(next.to);
                        }
                    } else {
                        links.insert((w.from, next.to));
                    }
                }
            }
        }
    }
    links.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_verified_passthrough_survives_hiding() {
        let n:crate::rtl::Netlist=serde_json::from_str(r#"{"modules":{
          "top":{"ports":{"a":{"direction":"input","bits":[2]},"z":{"direction":"output","bits":[3]}},"cells":{"b":{"type":"pass","port_directions":{"x":"input","y":"output"},"connections":{"x":[2],"y":[3]}}}},
          "pass":{"ports":{"x":{"direction":"input","bits":[4]},"y":{"direction":"output","bits":[4]}},"cells":{}}
        }}"#).unwrap();
        let mut p = n.project("top").unwrap();
        let id = *p.instances.iter().find(|(_, i)| i.name == "b").unwrap().0;
        let wires = p.connections.clone();
        p.review.hidden_blocks.insert(id);
        let edges = bypasses(&p);
        assert_eq!(edges.len(), 1);
        assert_eq!(p.instances[&edges[0].0.instance].name, "$inputs");
        assert_eq!(p.instances[&edges[0].1.instance].name, "$outputs");
        assert!(p.connections == wires);
        p.modules.get_mut("pass").unwrap().connections.clear();
        assert!(bypasses(&p).is_empty());
    }
}
