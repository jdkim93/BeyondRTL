use super::*;
use crate::{
    rdl,
    rtl::{defines, TopImport},
    rtl_changes,
};
use std::{
    collections::BTreeMap,
    io::Write,
    path::{Path as File, PathBuf},
};
fn canonical(path: &File) -> Result<PathBuf, String> {
    path.canonicalize()
        .map_err(|e| format!("{}: {e}", path.display()))
}
fn compile(file: &File, root: Option<&File>, a: &Args) -> Result<(Project, Value), String> {
    let config = a
        .get("defines")
        .map(PathBuf::from)
        .or_else(|| defines::default_file(file, root));
    let settings = defines::Settings::load(config.as_deref(), &a.defines)?;
    let mut out = json!({"file":file,"defines_file":config,"defines":settings.defines,"includes":settings.includes});
    let input = TopImport::configured(file, settings)?;
    let top = match (a.get("top"), input.choices.as_slice()) {
        (None, [only]) => only.clone(),
        (Some(t), choices) if choices.iter().any(|n| n == t) => t.to_owned(),
        _ => return Err(format!("Select --top from {:?}", input.choices)),
    };
    let (p, warnings) = input.design(&top)?;
    out["top"] = json!(top);
    out["import_summary"] = json!(crate::rtl::ImportSummary::new(&p));
    a.page(&mut out, "warnings", warnings);
    Ok((p, out))
}
pub(super) fn analyze(file: &File, a: &Args) -> Result<Value, String> {
    if a.get("output").is_some_and(|name| File::new(name).exists()) {
        return Err("Output already exists".into());
    }
    let (p, mut out) = compile(&canonical(file)?, None, a)?;
    if let Some(name) = a.get("output") {
        let path = File::new(name);
        let parent = path
            .parent()
            .filter(|v| !v.as_os_str().is_empty())
            .unwrap_or(File::new("."));
        let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        p.validate()?;
        let mut writer = std::io::BufWriter::new(&mut tmp);
        serde_json::to_writer(&mut writer, &p).map_err(|e| e.to_string())?;
        writer.flush().map_err(|e| e.to_string())?;
        drop(writer);
        tmp.persist_noclobber(path)
            .map_err(|e| format!("Cannot create {name}: {e}"))?;
        out["output"] = json!(name);
    }
    a.page(&mut out, "analysis", crate::diagnostics::findings(&p));
    a.page(&mut out,"sheets",std::iter::once(&p).chain(p.modules.values()).map(|s|json!({"name":s.name,"instances":s.instances.len(),"logic_blocks":s.logic_blocks.len(),"signal_groups":s.groups.len(),"wires":s.connections.len()})));
    Ok(out)
}
fn scope_filter(p: &Project, path: &str) -> Result<(Option<String>, Option<Id>), String> {
    if path == p.name || path == "@" {
        return Ok((None, None));
    }
    if p.modules.contains_key(path) {
        return Ok((Some(path.to_owned()), None));
    }
    let mut s = p;
    let mut scope = None;
    let mut parts = path
        .strip_prefix(&format!("{}/", p.name))
        .unwrap_or(path)
        .split('/')
        .peekable();
    while let Some(part) = parts.next() {
        let (&id, i) = one(
            s.instances
                .iter()
                .filter(|(&id, _)| s.display_name(id) == part),
            part,
        )?;
        if let Some(ty) = s.definitions[&i.definition]
            .rtl_type
            .as_ref()
            .filter(|ty| p.modules.contains_key(*ty))
        {
            s = &p.modules[ty];
            scope = Some(ty.clone());
        } else if parts.peek().is_none() {
            return Ok((scope, Some(id)));
        } else {
            return Err(format!("No sheet for {part}"));
        }
    }
    Ok((scope, None))
}
pub(super) fn diff(p: &Project, file: &File, a: &Args) -> Result<Value, String> {
    let path = canonical(file)?;
    let mut root = if path.is_dir() {
        path.as_path()
    } else {
        path.parent().unwrap()
    };
    if (root.ends_with("beyondrtl") || root.ends_with("siliconworks")) && !path.is_dir() {
        root = root.parent().unwrap_or(root)
    }
    if ["rtl", "analysis", "rdl"]
        .iter()
        .filter(|k| a.has(k))
        .count()
        != 1
    {
        return Err("Select exactly one input: --rtl, --analysis or --rdl".into());
    }
    if !a.has("rtl") && (a.has("top") || a.has("defines") || !a.defines.is_empty()) {
        return Err("Top and macro options require --rtl".into());
    }
    if let Some(r) = a.get("rdl") {
        if a.has("scope") {
            return Err("RDL comparison covers the source map".into());
        }
        let input = canonical(File::new(r))?;
        return catalog::rdl_diff(p, rdl::source_path(root, &input), rdl::read(&input)?, a);
    }
    let filter = a.get("scope").map(|s| scope_filter(p, s)).transpose()?;
    let (incoming, mut out, source) = if let Some(name) = a.get("analysis") {
        // A standalone snapshot has no authenticated source/top review key.
        let incoming = load(File::new(name))?;
        let out = json!({"snapshot":name,"top":incoming.name,"rtl_reanalyzed":false,"warnings":["Snapshot only. Later RTL edits and compiler warnings are not included."]});
        (incoming, out, String::new())
    } else {
        let input = canonical(File::new(a.get("rtl").ok_or(HELP)?))?;
        let (incoming, mut out) = compile(&input, Some(root), a)?;
        out["rtl_reanalyzed"] = json!(true);
        let source = json!([rdl::source_path(root, &input), out["top"]]).to_string();
        (incoming, out, source)
    };
    let mut rows = rtl_changes::compare(p, &incoming, &source);
    if let Some((module, block)) = filter {
        rows.retain(|c| {
            c.scope() == module.as_deref()
                && block.is_none_or(|id| c.locations[0].is_some_and(|x| x[0] == id))
        });
    }
    let mut statuses = BTreeMap::new();
    let mut categories = BTreeMap::new();
    let mut scopes = BTreeMap::new();
    for c in &rows {
        *statuses.entry(c.status()).or_insert(0usize) += 1;
        *categories.entry(c.category()).or_insert(0usize) += 1;
        *scopes.entry(c.scope().unwrap_or(&p.name)).or_insert(0usize) += 1;
    }
    out["comparison"] = json!("structural");
    out["baseline"] = json!(p.rtl_review.contains_key(&source));
    out["summary"] = json!({"total":rows.len(),"by_status":statuses,"by_kind":categories,"renamed":rows.iter().filter(|r|r.renamed()).count()});
    a.page(
        &mut out,
        "changed_scopes",
        scopes
            .into_iter()
            .map(|(name, count)| json!({"name":name,"count":count})),
    );
    if a.has("details") {
        a.page(
            &mut out,
            "changes",
            rows.iter().map(|c| c.detail(p, &incoming)),
        )
    }
    Ok(out)
}
