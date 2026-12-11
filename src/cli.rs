//! Read-only queries over a validated, saved design. Paths may be ambiguous:
//! response keys use occurrence and port IDs and can be passed back verbatim.
use crate::{
    model::{Id, Project},
    notes::{Notes, Part, Target},
    trace::{Graph, Path, Pin, Relation},
};
use serde_json::{json, Value};
use std::{collections::BTreeSet, ffi::OsString};
pub const HELP:&str="SiliconWorks validate PROJECT_OR_JSON\nSiliconWorks inspect PROJECT [INSTANCE]\nSiliconWorks connections PROJECT PORT\nSiliconWorks trace PROJECT FROM [TO]\nSiliconWorks --font-license\nPROJECT is a project directory. Paths and @ID keys come from inspect.";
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
    json!({"key":format!("{}#{}",key(&p.block),p.id),"path":g.labels[n],"name":p.name,"direction":if p.output{"output"}else{"input"},"width":p.width})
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
            g.labels[i] == arg || format!("{}#{}", key(&g.pins[i].block), g.pins[i].id) == arg
        }),
        arg,
    )
}
fn inspect(root: &Project, g: &Graph, path: &Path) -> Result<Value, String> {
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
    let notes = note.cloned().unwrap_or_default();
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
    let children = g
        .names
        .keys()
        .filter(|p| p.len() == path.len() + 1 && p.starts_with(path))
        .map(|p| json!({"key":key(p),"path":g.path_name(p),"name":g.names[p]}))
        .collect::<Vec<_>>();
    Ok(
        json!({"instance":g.path_name(path),"key":key(path),"definition":definition.map(|d|&d.name),"kind":definition.map(|d|d.kind),"logic_group":g.virtual_groups.contains(path),"children":children,
    "ports":g.ports.get(path).into_iter().flatten().map(|&n|pin(g,n)).collect::<Vec<_>>(),"function_notes":notes.functions,"verification_notes":notes.checks,
    "rdl":ids.into_iter().map(|id|json!({"id":id,"item":root.rdl.lookup(id).map(|(_,i)|i)})).collect::<Vec<_>>() }),
    )
}
pub fn run(args: &[OsString]) -> Result<Value, String> {
    let cmd = args.first().and_then(|v| v.to_str()).unwrap_or("");
    if cmd == "validate" && args.len() == 2 {
        return serde_json::to_value(crate::diagnostics::file(std::path::Path::new(&args[1])))
            .map_err(|e| e.to_string());
    }
    if !matches!(
        (cmd, args.len()),
        ("inspect", 2 | 3) | ("connections", 3) | ("trace", 3 | 4)
    ) {
        return Err(HELP.into());
    }
    let project = crate::project_files::load(std::path::Path::new(&args[1]))?;
    let graph = Graph::build(&project);
    let arg = |i: usize| args[i].to_str().ok_or("Path must be Unicode");
    let edge = |i: usize| {
        let e = &graph.edges[i];
        let mut value = json!({"from":pin(&graph,e.a),"to":pin(&graph,e.b),"relation":format!("{:?}",e.kind),"span":e.span()});
        if graph.audit {
            value["transfer"] = json!(e.transfer);
        }
        value
    };
    match cmd {
        "inspect" => {
            let path = if args.len() == 2 {
                vec![]
            } else {
                let name = arg(2)?;
                one(
                    graph
                        .names
                        .keys()
                        .filter(|p| graph.path_name(p) == name || key(p) == name),
                    name,
                )?
                .clone()
            };
            inspect(&project, &graph, &path)
        }
        "connections" => {
            let n = port(&graph, arg(2)?)?;
            let direct =
                |i: &&usize| matches!(graph.edges[**i].kind, Relation::Wire | Relation::Boundary);
            Ok(
                json!({"port":pin(&graph,n),"incoming":graph.up[n].iter().filter(direct).copied().map(edge).collect::<Vec<_>>(),
                "outgoing":graph.down[n].iter().filter(direct).copied().map(edge).collect::<Vec<_>>() }),
            )
        }
        _ => {
            let from = port(&graph, arg(2)?)?;
            let to = if args.len() == 4 {
                Some(port(&graph, arg(3)?)?)
            } else {
                None
            };
            let result = graph.query_task(from, to, &Default::default());
            Ok(
                json!({"from":pin(&graph,from),"to":to.map(|n|pin(&graph,n)),"reachable":to.map(|n|result.pins.contains(&n)),
                "ports":result.pins.into_iter().map(|n|pin(&graph,n)).collect::<Vec<_>>(),"edges":result.edges.into_iter().map(edge).collect::<Vec<_>>() }),
            )
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inspect_direct_and_transitive_queries_share_saved_occurrence_keys() {
        let p = Project::example();
        let folder = tempfile::tempdir().unwrap();
        crate::project_files::create(folder.path(), &p).unwrap();
        let g = Graph::build(&p);
        let w = &p.connections[0];
        let src = g.ids[&(vec![w.from.instance], w.from.port)];
        let dst = g.ids[&(vec![w.to.instance], w.to.port)];
        let run_cmd = |cmd: &str, args: &[&str]| {
            let mut argv = vec![OsString::from(cmd), folder.path().as_os_str().to_owned()];
            argv.extend(args.iter().map(OsString::from));
            run(&argv)
        };
        let root = run_cmd("inspect", &[]).unwrap();
        assert!(!root["children"].as_array().unwrap().is_empty());
        let block = run_cmd("inspect", &[&key(&[w.from.instance])]).unwrap();
        assert!(!block["function_notes"].as_array().unwrap().is_empty());
        let src_key = pin(&g, src)["key"].as_str().unwrap().to_owned();
        assert!(!run_cmd("connections", &[&src_key]).unwrap()["outgoing"]
            .as_array()
            .unwrap()
            .is_empty());
        assert_eq!(
            run_cmd("trace", &[&src_key, &g.labels[dst]]).unwrap()["reachable"],
            true
        );
        assert!(run_cmd("connections", &["missing"]).is_err());
    }
}
