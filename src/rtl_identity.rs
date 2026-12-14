//! Sheet-local RTL identities. Names remain the fallback for untagged imports.
use crate::model::{Id, Project};
use std::collections::{BTreeMap, BTreeSet};

// A zero byte cannot occur in an RTL identifier or an accepted attribute.
// It separates persistent tokens from ordinary names in saved review keys.
pub(super) fn token(key: &str) -> Option<&str> {
    key.strip_prefix('\0')
}

#[derive(Default)]
pub(super) struct Identities {
    pub blocks: BTreeMap<Id, String>,
    pub groups: BTreeMap<Id, String>,
}

fn resolve<K: Ord>(
    local: impl Iterator<Item = (Id, K, Option<String>)>,
    incoming: impl Iterator<Item = (K, String)>,
) -> BTreeMap<Id, String> {
    let by_name: BTreeMap<_, _> = incoming.collect();
    if by_name.is_empty() {
        return BTreeMap::new();
    }
    let known: BTreeSet<_> = by_name.values().collect();
    let local: Vec<_> = local.collect();
    let mut count = BTreeMap::new();
    let mut claimed = BTreeSet::new();
    for (_, k, id) in &local {
        *count.entry(k).or_insert(0) += 1;
        if let Some(id) = id {
            claimed.insert(id);
        }
    }
    let mut result = BTreeMap::new();
    for (key, k, id) in &local {
        let matched = match id {
            Some(t) => known.contains(t).then_some(t),
            // One-time adoption for an old design with no persistent ID.
            None if count[k] == 1 => by_name.get(k).filter(|t| !claimed.contains(t)),
            _ => None,
        };
        if let Some(t) = matched {
            result.insert(*key, format!("\0{t}"));
        }
    }
    result
}

impl Identities {
    pub fn for_sheet(p: &Project, rtl: &Project) -> Self {
        let blocks = resolve(
            p.logic_blocks
                .iter()
                .map(|(&id, b)| (id, &p.instances[&id].name, b.siw_id.clone())),
            rtl.logic_blocks
                .iter()
                .filter_map(|(id, b)| Some((&rtl.instances[id].name, b.siw_id.clone()?))),
        );
        let pair = |sheet: &Project, ids: [Id; 2], local: bool| {
            let mut keys = ids.map(|id| {
                let key = if local {
                    blocks.get(&id).cloned()
                } else {
                    sheet
                        .logic_blocks
                        .get(&id)
                        .and_then(|b| b.siw_id.as_ref())
                        .map(|t| format!("\0{t}"))
                };
                key.unwrap_or_else(|| super::block_name(&sheet.instances[&id]).to_owned())
            });
            keys.sort();
            keys
        };
        let groups = resolve(
            p.groups
                .iter()
                .map(|(&id, g)| (id, (&g.name, pair(p, g.blocks, true)), g.siw_id.clone())),
            rtl.groups
                .values()
                .filter_map(|g| Some(((&g.name, pair(rtl, g.blocks, false)), g.siw_id.clone()?))),
        );
        Self { blocks, groups }
    }

    pub fn adopt(self, p: &mut Project) {
        for (id, key) in self.blocks {
            let b = p.logic_blocks.get_mut(&id).unwrap();
            if b.siw_id.is_none() {
                b.siw_id = token(&key).map(str::to_owned);
            }
        }
        for (id, key) in self.groups {
            let g = p.groups.get_mut(&id).unwrap();
            if g.siw_id.is_none() {
                g.siw_id = token(&key).map(str::to_owned);
            }
        }
    }
}
