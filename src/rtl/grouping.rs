//! Explicit tags are barriers. Only direct primitive wires join untagged components.
use crate::model::{BlockRole, Id, Kind, Project};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn partition(
    p: &Project,
    regions: &BTreeMap<String, String>,
) -> Result<BTreeMap<Id, String>, String> {
    let mut names = BTreeMap::new();
    let mut adjacent = BTreeMap::<Id, Vec<Id>>::new();
    let mut reserved = BTreeSet::new();
    for (&id, i) in &p.instances {
        if let Some(block) = p.definitions[&i.definition]
            .rtl_type
            .as_ref()
            .and_then(|key| regions.get(key))
        {
            names.insert(id, block.clone());
            continue;
        }
        if !matches!(
            p.block_role(id),
            BlockRole::Design(Kind::Combi | Kind::Sequential)
                | BlockRole::Auxiliary(Kind::Combi | Kind::Sequential)
        ) || p.definitions[&i.definition].removed()
        {
            reserved.insert(i.name.clone());
            continue;
        }
        adjacent.insert(id, vec![]);
    }
    for name in names.values() {
        if reserved.contains(name) {
            return Err(format!(
                "{}: siw_block {name} conflicts with an existing instance",
                p.name
            ));
        }
    }
    reserved.extend(names.values().cloned());
    for w in &p.connections {
        let (a, b) = (w.from.instance, w.to.instance);
        if adjacent.contains_key(&a) && adjacent.contains_key(&b) {
            adjacent.get_mut(&a).unwrap().push(b);
            adjacent.get_mut(&b).unwrap().push(a);
        }
    }
    let mut seq = 0;
    while let Some((&first, _)) = adjacent.first_key_value() {
        let name = loop {
            seq += 1;
            let s = format!("logic_{seq}");
            if reserved.insert(s.clone()) {
                break s;
            }
        };
        let mut queue = vec![first];
        while let Some(id) = queue.pop() {
            if let Some(next) = adjacent.remove(&id) {
                names.insert(id, name.clone());
                queue.extend(next);
            }
        }
    }
    Ok(names)
}

#[test]
fn shared_source_is_not_a_bridge() {
    let mut p = Project::empty();
    let source = p.place(Kind::Module, [0.; 2]);
    let a = p.place(Kind::Combi, [0.; 2]);
    let b = p.place(Kind::Sequential, [0.; 2]);
    let c = p.place(Kind::Combi, [0.; 2]);
    let out = crate::model::End {
        instance: source,
        port: p.add_port(source, true),
    };
    for id in [a, b, c] {
        let from = if id == b {
            crate::model::End {
                instance: a,
                port: p.add_port(a, true),
            }
        } else {
            out
        };
        let to = crate::model::End {
            instance: id,
            port: p.add_port(id, false),
        };
        p.connect(from, to).unwrap();
    }
    let names = partition(&p, &BTreeMap::new()).unwrap();
    assert_eq!(names.len(), 3);
    assert_eq!(names[&a], names[&b]);
    assert_ne!(names[&a], names[&c]);
}
