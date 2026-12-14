//! The loader and validate command share structural rules; incomplete wiring is advisory.
use crate::model::{End, Id, Project};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Serialize)]
pub struct Issue {
    pub code: &'static str,
    pub field: String,
    pub instance_path: String,
    pub message: String,
}
#[derive(Default, Serialize)]
pub struct Report {
    pub valid: bool,
    pub errors: Vec<Issue>,
    pub incomplete: Vec<Issue>,
}
fn issue(
    code: &'static str,
    field: String,
    instance_path: String,
    message: impl Into<String>,
) -> Issue {
    Issue {
        code,
        field,
        instance_path,
        message: message.into(),
    }
}
fn escape(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}
fn visit(
    p: &Project,
    base: &str,
    path: &str,
    report: &mut Report,
    advice: bool,
    locations: &BTreeMap<*const Project, String>,
) {
    let instance = |id: Id| {
        format!(
            "{path}/{}",
            p.instances
                .get(&id)
                .map(|i| i.name.clone())
                .unwrap_or_else(|| format!("@{id}"))
        )
    };
    let mut error = |code, field: String, owner: Option<Id>, msg: String| {
        report.errors.push(issue(
            code,
            format!("{base}/{field}"),
            owner.map_or_else(|| path.into(), instance),
            msg,
        ));
    };
    if let Err(e) = p.check_logic() {
        error("logic_group", "logic_blocks".into(), None, e)
    }
    if let Err(e) = p.rdl.validate() {
        error("rdl_catalog", "rdl".into(), None, e)
    }
    if let Some(links) = &p.audit {
        if links.iter().any(|link| !link.valid(p)) {
            error(
                "audit_influence",
                "audit".into(),
                None,
                "Invalid audit endpoint or bit range".into(),
            );
        }
    }
    if p.version != (if p.audit.is_some() { 2 } else { 1 }) {
        error(
            "version",
            "version".into(),
            None,
            format!("Unsupported format version {}", p.version),
        )
    }
    if p.next_id == 0 || p.next_id == Id::MAX {
        error(
            "id_range",
            "next_id".into(),
            None,
            "Invalid allocation range".into(),
        )
    }
    for (kind, entries) in [
        (
            "logic_blocks",
            p.logic_blocks
                .iter()
                .filter_map(|(id, b)| b.siw_id.as_ref().map(|v| (*id, v)))
                .collect::<Vec<_>>(),
        ),
        (
            "groups",
            p.groups
                .iter()
                .filter_map(|(id, g)| g.siw_id.as_ref().map(|v| (*id, v)))
                .collect(),
        ),
    ] {
        let mut seen = BTreeSet::new();
        for (id, token) in entries {
            if token.trim().is_empty()
                || token.trim() != token
                || token.chars().any(char::is_control)
                || !seen.insert(token)
            {
                error(
                    "design_id",
                    format!("{kind}/{id}/siw_id"),
                    None,
                    format!("Duplicate or invalid {kind} permanent ID {token:?}"),
                );
            }
        }
    }
    let mut ids = BTreeSet::new();
    let mut check_id = |id, field: String| {
        if id == 0 || id >= p.next_id || !ids.insert(id) {
            error(
                "object_id",
                field,
                None,
                format!("Duplicate or out-of-range ID {id}"),
            )
        }
    };
    for id in p.groups.keys() {
        check_id(*id, format!("groups/{id}"))
    }
    for id in p.instances.keys() {
        check_id(*id, format!("instances/{id}"))
    }
    for (id, d) in &p.definitions {
        check_id(*id, format!("definitions/{id}"));
        for (j, q) in d.ports.iter().enumerate() {
            check_id(q.id, format!("definitions/{id}/ports/{j}/id"))
        }
    }
    for (id, d) in &p.definitions {
        for (j, q) in d.ports.iter().enumerate() {
            if q.real_type.is_some() && q.width != 1 {
                error(
                    "real_width",
                    format!("definitions/{id}/ports/{j}/width"),
                    None,
                    format!("Real port {} must have one lane", q.name),
                );
            } else if q.width == 0 {
                error(
                    "port_width",
                    format!("definitions/{id}/ports/{j}/width"),
                    None,
                    format!("Port {} has zero width", q.name),
                )
            }
        }
    }
    for (&id, i) in &p.instances {
        if !p.definitions.contains_key(&i.definition) {
            error(
                "unknown_definition",
                format!("instances/{id}/definition"),
                Some(id),
                format!("Unknown definition {}", i.definition),
            )
        }
        if !p.layout.contains_key(&id) {
            error(
                "missing_layout",
                format!("layout/{id}"),
                Some(id),
                "Missing block position".into(),
            )
        }
    }
    for id in p.layout.keys().filter(|k| !p.instances.contains_key(k)) {
        error(
            "unknown_instance",
            format!("layout/{id}"),
            Some(*id),
            "Layout refers to an unknown instance".into(),
        )
    }
    for (id, g) in &p.groups {
        if g.blocks[0] == g.blocks[1] || !g.blocks.iter().all(|i| p.instances.contains_key(i)) {
            error(
                "group_endpoints",
                format!("groups/{id}/blocks"),
                None,
                "Expected two distinct existing blocks".into(),
            )
        }
    }
    let mut sinks = BTreeSet::new();
    let mut connected = BTreeSet::new();
    for (i, w) in p.connections.iter().enumerate() {
        let field = format!("connections/{i}");
        if let Some(id) = w.group {
            if !p.groups.get(&id).is_some_and(|g| {
                w.from.instance != w.to.instance
                    && [w.from, w.to]
                        .iter()
                        .all(|e| g.blocks.contains(&e.instance))
            }) {
                error(
                    "wire_group",
                    format!("{field}/group"),
                    None,
                    format!("Invalid signal group {id} for these endpoints"),
                )
            }
        }
        for (name, e, out) in [("from", w.from, true), ("to", w.to, false)] {
            match p.port(e) {
                None => error(
                    "unknown_endpoint",
                    format!("{field}/{name}"),
                    Some(e.instance),
                    format!("Cannot resolve port {} on instance {}", e.port, e.instance),
                ),
                Some(q) if q.output != out => error(
                    "port_direction",
                    format!("{field}/{name}"),
                    Some(e.instance),
                    format!("Wrong direction for port {}", q.name),
                ),
                Some(_) => {
                    connected.insert(e);
                    let other = if out { w.to.instance } else { w.from.instance };
                    connected.insert(p.boundary_end(e, other));
                }
            }
        }
        if p.port(w.from)
            .zip(p.port(w.to))
            .is_some_and(|(a, b)| a.real_type.is_some() != b.real_type.is_some())
        {
            error(
                "real_connection",
                field.clone(),
                Some(w.to.instance),
                "Real and digital ports require a converter".into(),
            );
        }
        if w.width == 0
            || p.port(w.from)
                .zip(p.port(w.to))
                .is_some_and(|(a, b)| w.width > w.available_width(a.width, b.width))
        {
            error(
                "wire_width",
                format!("{field}/width"),
                Some(w.to.instance),
                format!("Invalid connection width {}", w.width),
            )
        }
        if p.port(w.to).is_some() && p.bound_sinks(w.to).into_iter().any(|e| !sinks.insert(e)) {
            error(
                "duplicate_driver",
                format!("{field}/to"),
                Some(w.to.instance),
                "Input already has a driver".into(),
            )
        }
    }
    if advice {
        for (&host, g) in &p.logic_blocks {
            if g.members.is_empty() && g.paths.is_none() {
                report.incomplete.push(issue(
                    "empty_logic_group",
                    format!("{base}/logic_blocks/{host}/members"),
                    instance(host),
                    "No internal logic yet",
                ))
            }
            for ends in g.bindings.values() {
                for &e in ends {
                    connected.insert(e);
                }
            }
        }
        for (&id, i) in &p.instances {
            if let Some(d) = p.definitions.get(&i.definition) {
                for (j, q) in d.ports.iter().enumerate() {
                    if !connected.contains(&End {
                        instance: id,
                        port: q.id,
                    }) {
                        if q.output && q.rtl_gap.is_some() {
                            continue;
                        }
                        report.incomplete.push(issue(
                            match q.rtl_gap.as_deref() {
                                Some("Open") => "open_input",
                                Some(_) => "undriven",
                                None => "unconnected_port",
                            },
                            format!("{base}/definitions/{}/ports/{j}", i.definition),
                            instance(id),
                            q.rtl_gap.as_ref().map_or_else(
                                || format!("No wire for port {}", q.name),
                                |s| format!("{} · {s} (no driver)", q.name),
                            ),
                        ))
                    }
                }
            }
        }
    }
    for (name, child) in &p.modules {
        let location = format!("{base}/modules/{}", escape(name));
        // Shared module bodies are checked once. Report a concrete path if instantiated.
        let fallback = format!("modules[{name}]");
        visit(
            child,
            &location,
            locations
                .get(&(child as *const Project))
                .unwrap_or(&fallback),
            report,
            advice,
            locations,
        );
    }
}
fn report(p: &Project, advice: bool) -> Report {
    fn paths(
        root: &Project,
        sheet: &Project,
        path: String,
        known: &mut BTreeMap<*const Project, String>,
    ) {
        if known.contains_key(&(sheet as *const Project)) {
            return;
        }
        known.insert(sheet, path.clone());
        for i in sheet.instances.values() {
            if let Some(child) = sheet
                .definitions
                .get(&i.definition)
                .and_then(|d| d.rtl_type.as_ref())
                .and_then(|k| sheet.modules.get(k).or_else(|| root.modules.get(k)))
            {
                paths(root, child, format!("{path}/{}", i.name), known)
            }
        }
    }
    let mut locations = BTreeMap::new();
    paths(p, p, p.name.clone(), &mut locations);
    let mut r = Report::default();
    visit(
        p,
        "",
        &p.name,
        &mut r,
        advice && p.audit.is_none(),
        &locations,
    );
    r.valid = r.errors.is_empty();
    r
}
pub fn errors(p: &Project) -> Vec<Issue> {
    report(p, false).errors
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draft_ports_are_advisory_and_structural_errors_have_locations() {
        let mut p = Project::empty();
        let host = p.place_logic_block([0., 0.]);
        p.add_port(host, false);
        let draft = design(&p);
        assert!(draft.valid);
        assert!(draft
            .incomplete
            .iter()
            .any(|i| i.code == "empty_logic_group"));
        assert!(draft
            .incomplete
            .iter()
            .any(|i| i.code == "unconnected_port"));
        p.layout.remove(&host);
        let definition = p.instances[&host].definition;
        p.definitions.get_mut(&definition).unwrap().ports[0].width = 0;
        let broken = design(&p);
        assert!(!broken.valid);
        assert!(broken
            .errors
            .iter()
            .any(|i| i.field == format!("/layout/{host}")));
        assert!(broken.errors.iter().any(|i| i.code == "port_width"));
    }
}
pub fn design(p: &Project) -> Report {
    report(p, true)
}
pub fn file(input: &Path) -> Report {
    let path = if input.is_dir() {
        crate::project_files::data_dir(input).join("project.json")
    } else {
        input.to_owned()
    };
    let problem = match std::fs::read(&path) {
        Ok(bytes) => match serde_json::from_slice::<Project>(
            bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes),
        ) {
            Ok(p) => return design(&p),
            Err(e) => issue(
                "invalid_json",
                String::new(),
                String::new(),
                format!("{}: {e}", path.display()),
            ),
        },
        Err(e) => issue(
            "read_failed",
            String::new(),
            String::new(),
            format!("{}: {e}", path.display()),
        ),
    };
    Report {
        errors: vec![problem],
        ..Default::default()
    }
}
