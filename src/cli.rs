//! Read-only queries over a validated, saved design. Paths may be ambiguous:
//! response keys use occurrence and port IDs and can be passed back verbatim.
use crate::{
    model::{Id, Project},
    notes::{Notes, Part, Target},
    trace::{Graph, Path, Pin, Relation},
};
use serde_json::{json, Value};
use std::{collections::BTreeSet, ffi::OsString};
mod analysis;
mod catalog;
mod options;
use options::Args;
pub const HELP:&str="BeyondRTL [--open-project PROJECT] [--define NAME[=value]] ...
BeyondRTL validate|issues PROJECT
BeyondRTL inspect PROJECT [INSTANCE | --id SIW_ID [--scope INSTANCE]] [--details]
BeyondRTL analyze TOP_FILE [--top NAME] [--defines FILE] [--define NAME[=value]]... [--output NEW_JSON]
BeyondRTL diff PROJECT (--rtl TOP_FILE [--top NAME] [--defines FILE] [--define NAME[=value]]... [--scope INSTANCE] | --analysis SNAPSHOT [--scope INSTANCE] | --rdl FILE) [--details]
BeyondRTL search PROJECT TEXT [--scope INSTANCE] [--type module|logic|port|group|note|hsr|register|field]
BeyondRTL references PROJECT KEY_OR_PATH
BeyondRTL registers PROJECT [TEXT]
BeyondRTL connections PROJECT PORT [--driver | --load]
BeyondRTL trace PROJECT FROM [TO] [--from-bits L:R] [--to-bits L:R] [--summary | --reachable]
All queries accept --limit N --offset N per collection. PROJECT is a folder or JSON file. Use paths or @keys from inspect.
BeyondRTL --font-license";
fn key(path: &[Id]) -> String {
    format!(
        "@{}",
        path.iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join("/")
    )
}
fn pin(g: &Graph, n: Pin) -> Value {
    let p = &g.pins[n];
    let mut info = json!({"key":format!("{}#{}",key(&p.block),p.id),"path":g.labels[n],"name":p.name,"direction":if p.output{"output"}else{"input"},"width":p.width});
    if g.shared_io.contains(&n) {
        info["direction"] = json!("inout");
    }
    if let Some(role) = g.input_roles.get(&n) {
        info["input_role"] = json!(role);
    }
    if g.stopped.contains(&p.block) {
        info["trace_blocked"] = json!(true);
    }
    info["uncertain_fanin"] = json!(g.uncertain_fanin.contains(&n));
    if let Some(r) = p.rtl_range {
        info["rtl_range"] = json!(r);
    }
    if let Some(t) = p.real_type {
        info["real_type"] = json!(t);
    }
    info
}
fn one<T>(mut matches: impl Iterator<Item = T>, arg: &str) -> Result<T, String> {
    let first = matches
        .next()
        .ok_or_else(|| format!("Unknown path or key: {arg}"))?;
    if matches.next().is_some() {
        return Err(format!(
            "Ambiguous path: {arg}. Use an @ID key from inspect."
        ));
    }
    Ok(first)
}
fn port(g: &Graph, arg: &str) -> Result<Pin, String> {
    one(
        (0..g.pins.len()).filter(|&i| {
            g.labels[i] == arg
                || (arg.starts_with('@')
                    && format!("{}#{}", key(&g.pins[i].block), g.pins[i].id) == arg)
        }),
        arg,
    )
}
fn inspect(root: &Project, g: &Graph, path: &Path, a: &Args) -> Result<Value, String> {
    let mut sheet = root;
    let mut tree = Some(&root.notes);
    let mut note: Option<&Notes> = None;
    let mut definition = None;
    for (depth, id) in path.iter().enumerate() {
        if depth + 1 < path.len() && g.virtual_groups.contains(&path[..=depth]) {
            continue;
        }
        let inst = sheet.instances.get(id).ok_or("Missing instance")?;
        let def = &sheet.definitions[&inst.definition];
        definition = Some(def);
        note = tree.and_then(|t| t.get(id));
        if depth + 1 < path.len() {
            let ty = def.rtl_type.as_ref().ok_or("No internal sheet")?;
            sheet = sheet
                .modules
                .get(ty)
                .or_else(|| root.modules.get(ty))
                .ok_or("Unknown module")?;
            tree = note.map(|n| &n.children);
        }
    }
    let empty = Notes::default();
    let notes = note.unwrap_or(&empty);
    let ids: BTreeSet<_> = notes
        .functions
        .iter()
        .chain(&notes.checks)
        .flat_map(|n| &n.body)
        .filter_map(|part| match part {
            Part::Reference {
                target: Target::Rdl(id),
                ..
            } => Some(*id),
            _ => None,
        })
        .collect();
    let mut out = json!({"instance":g.path_name(path),"key":key(path),"definition":definition.map(|d|&d.name),"kind":definition.map(|d|d.kind),"logic_group":g.virtual_groups.contains(path)});
    if let Some(id) = path.last() {
        out["trace_blocked"] = json!(g.stopped.contains(path));
        out["rtl_source"] = json!(sheet.instances[id].rtl_source);
        if let Some(b) = sheet.logic_blocks.get(id) {
            out["siw_id"] = json!(b.siw_id);
            out["logic_paths"] = json!(b.paths.as_ref().map(Vec::len));
            if a.has("details") {
                if let Some(paths) = &b.paths {
                    a.page(&mut out, "paths", paths)
                }
            }
        }
    }
    let inner = if path.is_empty() {
        Some(root)
    } else {
        definition
            .and_then(|d| d.rtl_type.as_ref())
            .and_then(|ty| sheet.modules.get(ty).or_else(|| root.modules.get(ty)))
    };
    if let Some(inner) = inner {
        a.page(
            &mut out,
            "signal_groups",
            inner
                .groups
                .keys()
                .map(|id| catalog::group(inner, path, *id, a)),
        );
    }
    a.page(&mut out,"children",g.names.keys().filter(|p|p.len()==path.len()+1&&p.starts_with(path)).map(|p|json!({"key":key(p),"path":g.path_name(p),"name":g.names[p],"role":format!("{:?}",g.roles.get(p).unwrap()),"siw_id":inner.and_then(|s|s.logic_blocks.get(p.last()?)).and_then(|b|b.siw_id.as_ref())})));
    a.page(
        &mut out,
        "ports",
        g.ports.get(path).into_iter().flatten().map(|&n| pin(g, n)),
    );
    a.page(&mut out, "function_notes", &notes.functions);
    a.page(&mut out, "verification_notes", &notes.checks);
    a.page(
        &mut out,
        "rdl",
        ids.into_iter()
            .map(|id| json!({"id":id,"item":root.rdl.lookup(id).map(|(_,i)|i)})),
    );
    Ok(out)
}
fn load(file: &std::path::Path) -> Result<Project, String> {
    if file.is_dir() {
        crate::project_files::load(file)
    } else {
        Project::decode(&std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?)
    }
}
fn scope(g: &Graph, name: &str) -> Result<Path, String> {
    one(
        g.names.keys().filter(|p| {
            if name.starts_with('@') {
                key(p) == name
            } else {
                g.path_name(p) == name
            }
        }),
        name,
    )
    .cloned()
}
pub fn run(args: &[OsString]) -> Result<Value, String> {
    let a = Args::parse(args)?;
    let cmd = args[0].to_str().unwrap();
    let file = std::path::Path::new(&a.pos[0]);
    if cmd == "validate" {
        return catalog::report(crate::diagnostics::file(file), &a);
    }
    if cmd == "analyze" {
        return analysis::analyze(file, &a);
    }
    let project = load(file)?;
    match cmd {
        "diff" => return analysis::diff(&project, file, &a),
        "registers" => return catalog::registers(&project, &a),
        "issues" => return catalog::issues(&project, &a),
        _ => {}
    }
    let graph = match cmd {
        "inspect" if a.pos.len() == 1 && !a.has("id") => catalog::hierarchy(&project, false),
        "search" | "references" => catalog::hierarchy(&project, true),
        _ => Graph::build(&project),
    };
    let arg = |i: usize| {
        a.pos
            .get(i - 1)
            .map(String::as_str)
            .ok_or("Missing argument")
    };
    let edge = |i: usize| {
        let e = &graph.edges[i];
        let mut value = json!({"from":pin(&graph,e.a),"to":pin(&graph,e.b),"evidence":e.kind.evidence(),"relation":format!("{:?}",e.kind),"span":e.span()});
        if let Some(stage) = graph.stages.get(&i) {
            value["stage"] = json!(stage);
            value["transfer"] = json!(e.transfer);
        }
        if graph.audit || matches!(e.kind, Relation::Boundary | Relation::Wire) {
            value["transfer"] = json!(e.transfer);
        }
        value
    };
    match cmd {
        "inspect" => {
            let path = if let Some(id) = a.get("id") {
                return catalog::by_id(&project, &graph, id, &a);
            } else if a.pos.len() == 2 {
                scope(&graph, arg(2)?)?
            } else {
                vec![]
            };
            inspect(&project, &graph, &path, &a)
        }
        "search" | "references" => catalog::query(&project, &graph, &a, cmd == "references"),
        "connections" => {
            let n = port(&graph, arg(2)?)?;
            let direct =
                |i: &&usize| matches!(graph.edges[**i].kind, Relation::Wire | Relation::Boundary);
            let mut out = json!({"port":pin(&graph,n)});
            if !a.has("load") {
                a.page(
                    &mut out,
                    "incoming",
                    graph.up[n].iter().filter(direct).copied().map(edge),
                )
            }
            if !a.has("driver") {
                a.page(
                    &mut out,
                    "outgoing",
                    graph.down[n].iter().filter(direct).copied().map(edge),
                )
            }
            Ok(out)
        }
        _ => {
            let from = port(&graph, arg(2)?)?;
            let to = if a.pos.len() == 3 {
                Some(port(&graph, arg(3)?)?)
            } else {
                None
            };
            let source = bits(&graph, from, a.get("from-bits"))?;
            let sink = to
                .map(|n| bits(&graph, n, a.get("to-bits")))
                .transpose()?
                .flatten();
            let result = graph.query_bits(from, to, source, sink, &Default::default());
            let uncertain = result
                .edges
                .iter()
                .filter(|&&i| graph.edges[i].kind.uncertain())
                .count();
            let reachable = to.and_then(|n| {
                if result.pins.contains(&n) {
                    Some(true)
                } else if result.blocked.is_empty() {
                    Some(false)
                } else {
                    None
                }
            });
            let blocked = result
                .blocked
                .iter()
                .map(|p| graph.path_name(p))
                .collect::<Vec<_>>();
            let mut out = json!({
                "from":pin(&graph,from), "to":to.map(|n|pin(&graph,n)),
                "from_bits":a.get("from-bits"), "to_bits":a.get("to-bits"),
                "outcome":graph.outcome(&result), "blocked":blocked, "reachable":reachable,
                "uncertain_edges":uncertain,
                "incomplete_fanin":!result.blocked.is_empty() || result.pins.iter().any(|n|graph.uncertain_fanin.contains(n))
            });
            if a.has("summary") {
                let blocks = result
                    .pins
                    .iter()
                    .map(|&n| &graph.pins[n].block)
                    .collect::<BTreeSet<_>>();
                out["port_count"] = json!(result.pins.len());
                out["edge_count"] = json!(result.edges.len());
                a.page(&mut out,"blocks",blocks.into_iter().map(|b|json!({"key":key(b),"path":graph.path_name(b),"role":format!("{:?}",graph.roles[b])})));
                a.page(
                    &mut out,
                    "outputs",
                    result
                        .pins
                        .iter()
                        .copied()
                        .filter(|&n| graph.interface_pins.contains(&n) && !graph.pins[n].output)
                        .map(|n| pin(&graph, n)),
                );
            } else if !a.has("reachable") {
                a.page(
                    &mut out,
                    "ports",
                    result.pins.into_iter().map(|n| pin(&graph, n)),
                );
                a.page(&mut out, "edges", result.edges.into_iter().map(edge));
            }
            Ok(out)
        }
    }
}
fn bits(g: &Graph, n: Pin, arg: Option<&str>) -> Result<Option<std::ops::Range<u16>>, String> {
    let Some(text) = arg else { return Ok(None) };
    let p = &g.pins[n];
    if p.real_type.is_some() {
        return Err("Real ports do not have bit lanes".into());
    }
    let [l, r] = p.rtl_range.unwrap_or([i64::from(p.width) - 1, 0]);
    let offset = |s: &str| -> Result<u16, String> {
        let b = s.parse::<i64>().map_err(|_| "Invalid bit index")?;
        if !(l.min(r)..=l.max(r)).contains(&b) {
            return Err(format!("Bit {b} outside [{l}:{r}]"));
        }
        Ok(b.abs_diff(r) as u16)
    };
    let (x, y) = text.split_once(':').unwrap_or((text, text));
    let (x, y) = (offset(x)?, offset(y)?);
    Ok(Some(x.min(y)..x.max(y) + 1))
}
#[cfg(test)]
mod tests;
