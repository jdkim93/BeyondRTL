//! Project each digital inout as a receive port and a transmit port.
//! A device never drives its own receive port via the external wire.
use super::{
    blocks::{Block, Pin},
    Bit,
};
use crate::model::Kind;
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn base(name: &str) -> Option<&str> {
    name.strip_suffix(" (input)")
        .or_else(|| name.strip_suffix(" (output)"))
}
// Shared child terminals use a single visible pin. Keep one routing anchor
// per net (prefer the actual driver). The anchor does not imply drive priority.
#[derive(Default)]
pub(super) struct Shared {
    pub nets: BTreeSet<Bit>,
    pub omit: BTreeSet<(usize, usize, usize)>,
}
pub(super) fn resolve(blocks: &mut Vec<Block>) -> Result<Shared, String> {
    let buses: BTreeSet<_> = blocks
        .iter()
        .flat_map(|b| &b.pins)
        .filter(|p| base(&p.name).is_some())
        .flat_map(|p| p.bits.iter())
        .filter_map(|bit| {
            if let Bit::Signal(n) = bit {
                Some(*n)
            } else {
                None
            }
        })
        .collect();
    let mut shared = Shared::default();
    if buses.is_empty() {
        return Ok(shared);
    }
    let mut peers = BTreeMap::<Bit, Vec<(usize, usize, usize)>>::new();
    let mut ordinary = BTreeSet::new();
    let mut pad = BTreeSet::new();
    for (bi, b) in blocks.iter().enumerate() {
        for (pi, p) in b.pins.iter().enumerate().filter(|(_, p)| p.output) {
            for (i, bit) in p.bits.iter().enumerate() {
                if !matches!(bit, Bit::Signal(_)) {
                    continue;
                }
                if b.original.is_some() && base(&p.name).is_some() {
                    peers.entry(bit.clone()).or_default().push((bi, pi, i));
                } else {
                    if base(&p.name).is_some() {
                        pad.insert(bit.clone());
                    }
                    ordinary.insert(bit.clone());
                }
            }
        }
    }
    for (bit, ends) in peers {
        // A lone child connected to a parent pad retains its two hierarchy
        // crossings. A real driver sharing a pin must still feed other loads.
        if ends.len() < 2 && (!ordinary.contains(&bit) || pad.contains(&bit)) {
            continue;
        }
        for (index, (bi, pi, i)) in ends.into_iter().enumerate() {
            // cell_pin emits the receive half immediately before transmit.
            let drop_pin = if index == 0 && !ordinary.contains(&bit) {
                pi - 1
            } else {
                pi
            };
            shared.omit.insert((bi, drop_pin, i));
        }
        shared.nets.insert(bit);
    }
    let buses: BTreeSet<_> = buses
        .into_iter()
        .filter(|&n| !shared.nets.contains(&Bit::Signal(n)))
        .collect();
    if buses.is_empty() {
        return Ok(shared);
    }
    let mut next = blocks
        .iter()
        .flat_map(|b| &b.pins)
        .flat_map(|p| &p.bits)
        .filter_map(|bit| {
            if let Bit::Signal(n) = bit {
                Some(*n)
            } else {
                None
            }
        })
        .max()
        .unwrap_or(0);
    let mut fresh = || -> Result<Bit, String> {
        next = next.checked_add(1).ok_or("Signal index overflow")?;
        Ok(Bit::Signal(next))
    };
    let mut drivers = BTreeMap::<u64, Vec<(Option<(String, String, usize)>, Bit)>>::new();
    let endpoint = |owner: &Option<String>, name: &str, i| {
        base(name).map(|n| (owner.clone().unwrap_or_default(), n.to_owned(), i))
    };
    for b in blocks.iter_mut() {
        for pin in b.pins.iter_mut().filter(|p| p.output) {
            for (i, bit) in pin.bits.iter_mut().enumerate() {
                let Bit::Signal(n) = *bit else { continue };
                if buses.contains(&n) {
                    *bit = fresh()?;
                    drivers
                        .entry(n)
                        .or_default()
                        .push((endpoint(&b.original, &pin.name, i), bit.clone()));
                }
            }
        }
    }
    let mut junctions = BTreeMap::<Vec<Bit>, Bit>::new();
    for b in blocks.iter_mut() {
        for pin in b.pins.iter_mut().filter(|p| !p.output) {
            for (i, bit) in pin.bits.iter_mut().enumerate() {
                let Bit::Signal(n) = *bit else { continue };
                if !buses.contains(&n) {
                    continue;
                }
                let me = endpoint(&b.original, &pin.name, i);
                let candidates: Vec<_> = drivers
                    .get(&n)
                    .into_iter()
                    .flatten()
                    .filter(|(owner, _)| me.is_none() || me != *owner)
                    .map(|(_, v)| v.clone())
                    .collect();
                *bit = match candidates.as_slice() {
                    [] => Bit::Open,
                    [v] => v.clone(),
                    _ => junctions.entry(candidates).or_insert(fresh()?).clone(),
                };
            }
        }
    }
    // A junction represents possible drivers of one bit, never a priority
    // choice. Keep independent bits separate even on multi-bit buses.
    for (i, (inputs, out)) in junctions.into_iter().enumerate() {
        let mut pins: Vec<_> = inputs
            .into_iter()
            .enumerate()
            .map(|(j, v)| Pin {
                name: format!("D{j}"),
                bits: vec![v],
                output: false,
            })
            .collect();
        pins.push(Pin {
            name: "Y".into(),
            bits: vec![out],
            output: true,
        });
        blocks.push(Block {
            original: Some(format!("$siw_resolve_{i}")),
            name: format!("$resolve_{i}"),
            ty: "$siw_resolve".into(),
            kind: Kind::Combi,
            pins,
            column: 1,
        });
    }
    Ok(shared)
}
