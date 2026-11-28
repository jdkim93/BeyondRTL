use crate::model::{End, Wire};
use std::collections::BTreeMap;

/// Derived from project wires. Positions refer to the current wire vector.
#[derive(Default)]
pub struct ConnectionIndex {
    endpoints: Vec<(End, End)>,
    outgoing: BTreeMap<End, Vec<usize>>,
    incoming: BTreeMap<End, End>,
}

impl ConnectionIndex {
    pub fn sync(&mut self, wires: &[Wire]) {
        if self
            .endpoints
            .iter()
            .copied()
            .eq(wires.iter().map(|w| (w.from, w.to)))
        {
            return;
        }
        self.endpoints.clear();
        self.outgoing.clear();
        self.incoming.clear();
        for (i, w) in wires.iter().enumerate() {
            self.endpoints.push((w.from, w.to));
            self.outgoing.entry(w.from).or_default().push(i);
            self.incoming.insert(w.to, w.from);
        }
    }

    pub fn receivers(&self, from: End) -> &[usize] {
        self.outgoing
            .get(&from)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub fn driver(&self, to: End) -> Option<End> {
        self.incoming.get(&to).copied()
    }
}
