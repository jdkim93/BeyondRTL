//! Notes belong to a concrete occurrence. Child maps use local instance IDs at
//! each level, so two uses of one module can carry different notes.
use crate::model::{Id, Project};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub type NoteTree = BTreeMap<Id, Notes>;
#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Notes {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[serde(alias = "function", deserialize_with = "read_functions")]
    pub functions: Vec<NoteEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[serde(deserialize_with = "read_checks")]
    pub checks: Vec<NoteEntry>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub children: NoteTree,
}
#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
pub struct NoteEntry {
    pub title: String,
    pub body: Vec<Part>,
}

impl From<Vec<Part>> for NoteEntry {
    fn from(body: Vec<Part>) -> Self {
        Self {
            title: String::new(),
            body,
        }
    }
}

// Older projects stored one bare function body and a list of bare checks.
fn read_functions<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<NoteEntry>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Format {
        Entries(Vec<NoteEntry>),
        Legacy(Vec<Part>),
    }
    Ok(match Format::deserialize(d)? {
        Format::Entries(entries) => entries,
        Format::Legacy(body) => vec![body.into()],
    })
}

fn read_checks<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<NoteEntry>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Format {
        Entry(NoteEntry),
        Legacy(Vec<Part>),
    }
    Ok(Vec::<Format>::deserialize(d)?
        .into_iter()
        .map(|entry| match entry {
            Format::Entry(entry) => entry,
            Format::Legacy(body) => body.into(),
        })
        .collect())
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Target {
    Port(Id),
    Child(Id),
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Part {
    Text(String),
    Reference { target: Target, label: String },
}
pub struct Symbol {
    pub target: Target,
    pub label: String,
    pub detail: String,
}
pub fn symbols(p: &Project, owner: Id) -> Vec<Symbol> {
    let def = &p.definitions[&p.instances[&owner].definition];
    let mut result: Vec<_> = def
        .ports
        .iter()
        .map(|q| Symbol {
            target: Target::Port(q.id),
            label: format!("{}.{}", if q.output { "outputs" } else { "inputs" }, q.name),
            detail: format!("{} · {} bit", if q.output { "OUT" } else { "IN" }, q.width),
        })
        .collect();
    if let Some(child) = def.rtl_type.as_ref().and_then(|k| p.modules.get(k)) {
        for (&id, inst) in &child.instances {
            if child.definitions[&inst.definition]
                .boundary_output
                .is_some()
            {
                continue;
            }
            result.push(Symbol {
                target: Target::Child(id),
                label: format!("modules.{}", inst.name),
                detail: child.definitions[&inst.definition].name.clone(),
            });
        }
    }
    result
}
fn display<'a>(part: &'a Part, syms: &'a [Symbol]) -> &'a str {
    match part {
        Part::Text(t) => t,
        Part::Reference { target, label } => syms
            .iter()
            .find(|s| s.target == *target)
            .map_or(label.as_str(), |s| s.label.as_str()),
    }
}
pub fn render(parts: &[Part], syms: &[Symbol]) -> String {
    parts.iter().map(|p| display(p, syms)).collect()
}
/// Keep references wholly outside the edited character range. Editing inside
/// one deliberately converts its visible label to ordinary text.
pub fn replace(
    parts: &mut Vec<Part>,
    syms: &[Symbol],
    range: std::ops::Range<usize>,
    insert: Part,
) {
    let mut left = vec![];
    let mut right = vec![];
    let mut at = 0;
    for part in parts.drain(..) {
        let value = display(&part, syms);
        let end = at + value.len();
        if end <= range.start {
            left.push(part);
        } else if at >= range.end {
            right.push(part);
        } else {
            if at < range.start {
                left.push(Part::Text(value[..range.start - at].into()));
            }
            if end > range.end {
                right.push(Part::Text(value[range.end - at..].into()));
            }
        }
        at = end;
    }
    for p in left.into_iter().chain([insert]).chain(right) {
        match p {
            Part::Text(t) if t.is_empty() => {}
            Part::Text(t) => {
                if let Some(Part::Text(last)) = parts.last_mut() {
                    last.push_str(&t)
                } else {
                    parts.push(Part::Text(t))
                }
            }
            other => parts.push(other),
        }
    }
}
pub fn edit(parts: &mut Vec<Part>, syms: &[Symbol], old: &str, new: &str) {
    let prefix = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum::<usize>();
    let suffix = old[prefix..]
        .chars()
        .rev()
        .zip(new[prefix..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum::<usize>();
    replace(
        parts,
        syms,
        prefix..old.len() - suffix,
        Part::Text(new[prefix..new.len() - suffix].into()),
    );
}
pub fn put(tree: &mut NoteTree, id: Id, note: Notes) {
    if note == Notes::default() {
        tree.remove(&id);
    } else {
        tree.insert(id, note);
    }
}
/// Convert legacy definition text into independent occurrence snapshots.
pub fn migrate(p: &mut Project) {
    fn convert(p: &mut Project) -> bool {
        let mut changed = false;
        for (&id, i) in &p.instances {
            let text = &p.definitions[&i.definition].note;
            if !text.is_empty() {
                p.notes.entry(id).or_default().functions =
                    vec![vec![Part::Text(text.clone())].into()];
                p.note_drafts.entry(i.definition).or_default().functions =
                    vec![vec![Part::Text(text.clone())].into()];
                changed = true;
            }
        }
        for d in p.definitions.values_mut() {
            d.note.clear();
        }
        changed
    }
    let mut changed = convert(p);
    for m in p.modules.values_mut() {
        changed |= convert(m);
    }
    if !changed {
        return;
    }
    fn seed(
        p: &Project,
        lib: &BTreeMap<String, Project>,
        seen: &mut std::collections::BTreeSet<String>,
    ) -> NoteTree {
        let mut result = p.notes.clone();
        for (&id, i) in &p.instances {
            if let Some(key) = &p.definitions[&i.definition].rtl_type {
                if let Some(m) = lib.get(key) {
                    if seen.insert(key.clone()) {
                        let child = seed(m, lib, seen);
                        seen.remove(key);
                        if !child.is_empty() {
                            result.entry(id).or_default().children = child;
                        }
                    }
                }
            }
        }
        result
    }
    p.notes = seed(p, &p.modules, &mut Default::default());
}

pub fn completion<'a>(
    text: &str,
    caret: usize,
    parts: &[Part],
    symbols: &'a [Symbol],
) -> Option<(std::ops::Range<usize>, Vec<&'a Symbol>)> {
    // A reference is a token boundary even without intervening whitespace.
    let mut left = 0;
    let mut right = text.len();
    let mut at = 0;
    for part in parts {
        let end = at + display(part, symbols).len();
        if matches!(part, Part::Reference { .. }) {
            if end <= caret {
                left = end;
            } else if at >= caret {
                right = at;
                break;
            } else {
                return None;
            }
        }
        at = end;
    }
    let prefix = text.get(left..caret)?;
    let word = |c: char| c.is_alphanumeric() || "_.[]:$".contains(c);
    let token = prefix.rsplit(|c| !word(c)).next()?;
    let start = caret - token.len();
    let (namespace, name) = token.split_once('.')?;
    let namespace = match namespace {
        "input" | "inputs" => "inputs",
        "output" | "outputs" => "outputs",
        "module" | "modules" => "modules",
        _ => return None,
    };
    let token = format!("{namespace}.{name}");
    let options: Vec<_> = symbols
        .iter()
        .filter(|s| s.label.starts_with(&token))
        .collect();
    let rest = text[caret..right]
        .chars()
        .take_while(|&c| word(c))
        .map(char::len_utf8)
        .sum::<usize>();
    (!options.is_empty()).then_some((start..caret + rest, options))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Kind;
    #[test]
    fn old_and_titled_notes_round_trip_without_losing_references() {
        let legacy = r#"{"function":[{"Reference":{"target":{"Child":7},"label":"module.regs"}}],"checks":[[{"Text":"check"}],[]]}"#;
        let mut notes: Notes = serde_json::from_str(legacy).unwrap();
        assert_eq!(notes.functions.len(), 1);
        assert_eq!(notes.checks.len(), 2);
        assert!(matches!(
            notes.functions[0].body[0],
            Part::Reference {
                target: Target::Child(7),
                ..
            }
        ));
        notes.functions[0].title = "First".into();
        notes.functions.push(NoteEntry {
            title: "Second".into(),
            body: vec![],
        });
        notes.checks[1].title = "Timing".into();
        let saved = serde_json::to_string(&notes).unwrap();
        assert_eq!(serde_json::from_str::<Notes>(&saved).unwrap(), notes);
    }

    #[test]
    fn first_reuse_snapshots_both_note_types() {
        let mut p = Project::empty();
        let first = p.place(Kind::Module, [0., 0.]);
        let base = Notes {
            functions: vec![vec![Part::Text("initial function".into())].into()],
            checks: vec![vec![Part::Text("initial check".into())].into()],
            ..Default::default()
        };
        p.notes.insert(first, base.clone());
        let second = p.reuse_instance(first, [10., 0.]);
        p.notes.get_mut(&first).unwrap().functions.clear();
        p.notes.get_mut(&second).unwrap().checks.clear();
        let third = p.reuse_instance(second, [20., 0.]);
        assert_eq!(p.notes[&third], base);
        assert!(p.notes[&first].functions.is_empty());
        assert!(p.notes[&second].checks.is_empty());
    }
    #[test]
    fn old_definition_notes_migrate_to_each_existing_occurrence() {
        let mut p = Project::empty();
        let first = p.place(Kind::Module, [0., 0.]);
        let def = p.instances[&first].definition;
        p.definitions.get_mut(&def).unwrap().note = "legacy".into();
        let second = p.instantiate(def, [60., 0.]);
        let dir = tempfile::tempdir().unwrap();
        p.save(dir.path()).unwrap();
        let mut p = Project::load(dir.path()).unwrap();
        assert_eq!(p.notes[&first].functions, p.notes[&second].functions);
        p.notes.get_mut(&first).unwrap().functions.clear();
        p.save(dir.path()).unwrap();
        let reopened = Project::load(dir.path()).unwrap();
        assert!(reopened.notes[&first].functions.is_empty());
        assert_eq!(
            reopened.notes[&second].functions,
            [NoteEntry::from(vec![Part::Text("legacy".into())])]
        );
    }
    #[test]
    fn completions_keep_identity_through_rename_and_surrounding_edits() {
        let mut p = Project::empty();
        let owner = p.place(Kind::Module, [0., 0.]);
        let pin = p.add_port(owner, false);
        let def = p.instances[&owner].definition;
        p.definitions.get_mut(&def).unwrap().ports[0].name = "clk".into();
        let s = symbols(&p, owner);
        let original = "확인 inputs.c 이후";
        let mut parts = vec![Part::Text(original.into())];
        let (range, items) = completion(original, "확인 inputs.c".len(), &parts, &s).unwrap();
        assert_eq!(items[0].target, Target::Port(pin));
        replace(
            &mut parts,
            &s,
            range,
            Part::Reference {
                target: items[0].target,
                label: items[0].label.clone(),
            },
        );
        p.definitions.get_mut(&def).unwrap().ports[0].name = "clock".into();
        let s = symbols(&p, owner);
        let text = render(&parts, &s);
        assert_eq!(text, "확인 inputs.clock 이후");
        edit(&mut parts, &s, &text, &format!("재{text}"));
        assert!(matches!(parts[1], Part::Reference { .. }));
        let text = render(&parts, &s);
        edit(
            &mut parts,
            &s,
            &text,
            &text.replace("inputs.clock", "inputs.reset"),
        );
        assert!(parts.iter().all(|p| matches!(p, Part::Text(_))));
    }
}
