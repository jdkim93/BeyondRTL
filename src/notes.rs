//! Notes belong to a concrete occurrence. Child maps use local instance IDs at
//! each level, so two uses of one module can carry different notes.
use crate::model::{End, Id, Kind, Project};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub type NoteTree = BTreeMap<Id, Notes>;
#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Notes {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub hsr: crate::hsr::Blocks,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub followups: Vec<crate::followup::Issue>,
    pub title: String,
    pub body: Vec<Part>,
}

impl Notes {
    /// A planned name is scoped to this occurrence, including its function notes.
    pub fn resolve_pending(&mut self, name: &str, target: Target, label: &str) -> bool {
        let mut changed = false;
        for part in self.functions.iter_mut().flat_map(|entry| &mut entry.body) {
            if matches!(part, Part::Pending(s) if s == name) {
                *part = Part::Reference {
                    target,
                    label: label.to_owned(),
                };
                changed = true;
            }
        }
        changed
    }
}

impl NoteEntry {
    pub fn verification_id(&mut self) -> Result<&str, String> {
        if self.note_id.is_none() {
            let mut random = [0u8; 16];
            getrandom::fill(&mut random).map_err(|e| e.to_string())?;
            self.note_id = Some(format!("{:032x}", u128::from_le_bytes(random)));
        }
        Ok(self.note_id.as_deref().unwrap())
    }
}

impl From<Vec<Part>> for NoteEntry {
    fn from(body: Vec<Part>) -> Self {
        Self {
            note_id: None,
            followups: vec![],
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
    let entries: Vec<NoteEntry> = Vec::<Format>::deserialize(d)?
        .into_iter()
        .map(|entry| match entry {
            Format::Entry(entry) => entry,
            Format::Legacy(body) => body.into(),
        })
        .collect();
    if entries
        .iter()
        .flat_map(|entry| &entry.body)
        .any(|part| matches!(part, Part::Pending(_)))
    {
        return Err(serde::de::Error::custom(
            "Verification notes may only reference implemented items",
        ));
    }
    let mut ids = std::collections::BTreeSet::new();
    if entries
        .iter()
        .filter_map(|e| e.note_id.as_ref())
        .any(|id| id.is_empty() || !ids.insert(id))
    {
        return Err(serde::de::Error::custom(
            "Verification note IDs must be nonempty and unique within an occurrence",
        ));
    }
    Ok(entries)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Target {
    Rdl(Id),
    Port(Id),
    Child(Id),
    LocalInstance(Id),
    LocalPin(End),
    ChildPin(End),
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Part {
    Text(String),
    Pending(String),
    Reference { target: Target, label: String },
}
pub struct Symbol {
    pub target: Target,
    pub label: String,
    pub detail: String,
}
pub const KEYWORDS: [&str; 7] = [
    "inputs",
    "outputs",
    "modules",
    "combi",
    "sequential",
    "regs",
    "fields",
];

fn block_namespace(kind: Kind) -> &'static str {
    match kind {
        Kind::Module => KEYWORDS[2],
        Kind::Combi => KEYWORDS[3],
        Kind::Sequential => KEYWORDS[4],
    }
}

pub fn resolve(p: &Project, owner: Id, target: Target) -> Option<Symbol> {
    resolve_in(p, p, owner, target)
}
pub(crate) fn resolve_in(root: &Project, p: &Project, owner: Id, target: Target) -> Option<Symbol> {
    if let Target::Rdl(id) = target {
        let (source, item) = root.rdl.lookup(id)?;
        return Some(Symbol {
            target,
            label: item.label(),
            detail: format!("{} · {}", item.detail(), source.file.display()),
        });
    }
    let owner_def = &p.definitions[&p.instances.get(&owner)?.definition];
    if let Target::Port(id) = target {
        let port = owner_def.ports.iter().find(|q| q.id == id)?;
        return Some(Symbol {
            target,
            label: format!("{}.{}", KEYWORDS[usize::from(port.output)], port.name),
            detail: format!(
                "{} · {} bit",
                if port.output { "OUT" } else { "IN" },
                port.width
            ),
        });
    }
    let sheet = match target {
        Target::Child(_) | Target::ChildPin(_) => {
            let key = owner_def.rtl_type.as_ref()?;
            p.modules.get(key).or_else(|| root.modules.get(key))?
        }
        _ => p,
    };
    let (id, pin) = match target {
        Target::Child(id) | Target::LocalInstance(id) => (id, None),
        Target::LocalPin(end) | Target::ChildPin(end) => (end.instance, Some(sheet.port(end)?)),
        Target::Port(_) | Target::Rdl(_) => unreachable!(),
    };
    let inst = sheet.instances.get(&id)?;
    let def = &sheet.definitions[&inst.definition];
    let (label, detail) = if let Some(pin) = pin {
        (
            format!(
                "{}.{}.{}",
                KEYWORDS[usize::from(pin.output)],
                inst.name,
                pin.name
            ),
            format!("{} bit", pin.width),
        )
    } else {
        (
            format!("{}.{}", block_namespace(def.kind), inst.name),
            def.name.clone(),
        )
    };
    Some(Symbol {
        target,
        label,
        detail,
    })
}
pub fn symbols(p: &Project, owner: Id) -> Vec<Symbol> {
    let def = &p.definitions[&p.instances[&owner].definition];
    let mut result: Vec<_> = def
        .ports
        .iter()
        .filter_map(|q| resolve(p, owner, Target::Port(q.id)))
        .collect();
    let child = def.rtl_type.as_ref().and_then(|k| p.modules.get(k));
    let sheet = child.unwrap_or(p);
    for (&id, inst) in &sheet.instances {
        if sheet.definitions[&inst.definition]
            .boundary_output
            .is_some()
        {
            continue;
        }
        let target = if child.is_some() {
            Target::Child(id)
        } else {
            Target::LocalInstance(id)
        };
        if let Some(symbol) = resolve(p, owner, target) {
            result.push(symbol);
        }
    }
    for source in &p.rdl.sources {
        for (&id, item) in &source.items {
            result.push(Symbol {
                target: Target::Rdl(id),
                label: item.label(),
                detail: format!("{} · {}", item.detail(), source.file.display()),
            });
        }
    }
    result
}
pub(crate) fn display_part<'a>(part: &'a Part, syms: &'a [Symbol]) -> (&'a str, bool) {
    match part {
        Part::Text(text) | Part::Pending(text) => (text, false),
        Part::Reference { target, label } => syms
            .iter()
            .find(|s| s.target == *target)
            .map_or((label.as_str(), false), |s| (s.label.as_str(), true)),
    }
}

fn display<'a>(part: &'a Part, syms: &'a [Symbol]) -> &'a str {
    display_part(part, syms).0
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
pub fn put(tree: &mut NoteTree, id: Id, mut note: Notes) {
    for e in note.functions.iter_mut().chain(&mut note.checks) {
        e.prune_followups();
    }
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

pub struct Suggestion<'a> {
    pub pending: bool,
    pub label: std::borrow::Cow<'a, str>,
    pub detail: &'a str,
    pub target: Option<Target>,
}
impl Suggestion<'_> {
    pub fn part(&self) -> Part {
        match self.target {
            Some(target) => Part::Reference {
                target,
                label: self.label.to_string(),
            },
            None if self.pending => Part::Pending(self.label.to_string()),
            None => Part::Text(self.label.to_string()),
        }
    }
}
pub fn completion<'a>(
    text: &str,
    caret: usize,
    parts: &[Part],
    symbols: &'a [Symbol],
    allow_pending: bool,
) -> Option<(std::ops::Range<usize>, Vec<Suggestion<'a>>)> {
    // A reference is a token boundary even without intervening whitespace.
    let mut left = 0;
    let mut right = text.len();
    let mut at = 0;
    for part in parts {
        let end = at + display(part, symbols).len();
        if matches!(part, Part::Reference { .. } | Part::Pending(_)) {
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
    if token.is_empty() {
        return None;
    }
    if !token.contains('.') {
        let tail = &text[caret..right];
        let suffix = tail
            .chars()
            .take_while(|&c| c != '.' && word(c))
            .map(char::len_utf8)
            .sum::<usize>();
        let end = caret + suffix + usize::from(tail[suffix..].starts_with('.'));
        let options: Vec<_> = KEYWORDS
            .iter()
            .filter(|keyword| keyword.starts_with(token))
            .map(|keyword| Suggestion {
                pending: false,
                label: format!("{keyword}.").into(),
                detail: "Keyword",
                target: None,
            })
            .collect();
        return (!options.is_empty()).then_some((start..end, options));
    }
    let (namespace, name) = token.split_once('.')?;
    let namespace = match namespace {
        "input" | "inputs" => "inputs",
        "output" | "outputs" => "outputs",
        "module" | "modules" => "modules",
        "combi" => "combi",
        "sequential" => "sequential",
        "regs" | "reg" => "regs",
        "fields" | "field" => "fields",
        _ => return None,
    };
    let token = format!("{namespace}.{name}");
    let mut options: Vec<_> = symbols
        .iter()
        .filter(|s| s.label.starts_with(&token))
        .map(|s| Suggestion {
            pending: false,
            label: s.label.as_str().into(),
            detail: &s.detail,
            target: Some(s.target),
        })
        .collect();
    let rest = text[caret..right]
        .chars()
        .take_while(|&c| word(c))
        .map(char::len_utf8)
        .sum::<usize>();
    if allow_pending
        && !matches!(namespace, "regs" | "fields")
        && rest == 0
        && !name.is_empty()
        && !name.ends_with('.')
        && !options.iter().any(|s| s.label == token)
    {
        options.push(Suggestion {
            label: token.into(),
            detail: "Create unimplemented reference",
            pending: true,
            target: None,
        });
    }
    (!options.is_empty()).then_some((start..caret + rest, options))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Kind;
    #[test]
    fn pending_names_are_explicit_function_note_parts_and_resolve_per_occurrence() {
        let text = "sequential.rx_error_latch";
        let plain = vec![Part::Text(text.into())];
        assert!(completion(text, text.len(), &plain, &[], false).is_none());
        let (_, candidates) = completion(text, text.len(), &plain, &[], true).unwrap();
        let pending = candidates[0].part();
        assert!(matches!(&pending, Part::Pending(s) if s == text));
        let mut notes = Notes {
            functions: vec![vec![pending.clone()].into(); 2],
            checks: vec![plain.into()],
            ..Default::default()
        };
        let copy: Notes = serde_json::from_str(&serde_json::to_string(&notes).unwrap()).unwrap();
        let target = Target::Child(42);
        assert!(notes.resolve_pending(text, target, "sequential.error_ff"));
        for e in notes.functions {
            assert_eq!(
                e.body,
                [Part::Reference {
                    target,
                    label: "sequential.error_ff".into()
                }]
            );
        }
        assert_eq!(copy.functions[0].body, [pending]);
        assert_eq!(notes.checks[0].body, [Part::Text(text.into())]);
        assert!(serde_json::from_str::<Notes>(
            r#"{"checks":[{"title":"test","body":[{"Pending":"modules.future"}]}]}"#
        )
        .is_err());
    }
    #[test]
    fn keyword_completion_needs_no_design_objects() {
        for keyword in KEYWORDS {
            let text = format!("설계 {}", &keyword[..1]);
            let mut body = vec![Part::Text(text.clone())];
            let (range, candidates) = completion(&text, text.len(), &body, &[], false).unwrap();
            replace(&mut body, &[], range, candidates[0].part());
            assert_eq!(body, [Part::Text(format!("설계 {keyword}."))]);
            let complete = render(&body, &[]);
            assert!(completion(&complete, complete.len(), &body, &[], false).is_none());
        }
        assert!(completion("signal", 6, &[Part::Text("signal".into())], &[], false).is_none());
    }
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
            note_id: None,
            followups: vec![],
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
        let (range, items) =
            completion(original, "확인 inputs.c".len(), &parts, &s, false).unwrap();
        assert_eq!(items[0].target, Some(Target::Port(pin)));
        replace(&mut parts, &s, range, items[0].part());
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
