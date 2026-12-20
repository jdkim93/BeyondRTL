//! Per-import file cache. The caller's TempDir owns every job and its exports.
use super::{Analysis, Netlist, Slang};
use crate::rtl::{progress, retention, yosys, Module};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    process::Command,
};
#[derive(Deserialize)]
struct Job {
    slot: usize,
    owner: String,
    paths: BTreeSet<String>,
    standalone: bool,
    specialized: bool,
    ports: BTreeMap<String, (bool, usize)>,
    own_bounds: BTreeMap<String, (i64, u8)>,
    overrides: Vec<String>,
    unchanged: bool,
    files: Vec<usize>,
    stubs: BTreeSet<String>,
    bounds: BTreeMap<String, BTreeMap<String, (i64, u8)>>,
}
struct Reset;
impl Drop for Reset {
    fn drop(&mut self) {
        progress::partition(0, 0, String::new());
    }
}

impl Slang {
    pub(super) fn partition(
        &self,
        work: &tempfile::TempDir,
        top: &str,
        report: &Analysis,
    ) -> Result<Option<Netlist>, String> {
        let dir = work.path();
        let request = serde_json::json!({"top":top,"count":report.sources,"excluded":report.regions.keys().collect::<Vec<_>>()});
        fs::write(dir.join("partition.json"), request.to_string()).map_err(|e| e.to_string())?;
        let mut cmd = Command::new(&self.0);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let out =
            progress::output(
                cmd.current_dir(dir)
                    .args(["-B", "-X", "utf8", "partitions.py"]),
            )
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(format!(
                "Partition planner: {}",
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        let jobs: Vec<Job> = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
        if jobs.len() < 2 {
            progress::info("YOSYS", "No independent boundary · using whole hierarchy");
            return Ok(None);
        }
        let _reset = Reset;
        let mut warnings = vec![];
        let mut cache = BTreeMap::new();
        let mut failed = BTreeMap::new();
        // Bound the worker lifetime, while amortizing YoWASP startup. Each
        // read_slang has its own top, sources, checks and JSON exports.
        let mut pending = Vec::new();
        for (done, job) in jobs.iter().rev().enumerate() {
            let i = job.slot;
            let folder = dir.join(format!("part{i}"));
            let script = job.script("");
            let stamp = folder.join("success.json");
            let saved = job
                .unchanged
                .then(|| fs::read(&stamp).ok())
                .flatten()
                .and_then(|data| serde_json::from_slice::<(String, Vec<String>)>(&data).ok())
                .filter(|(previous, _)| previous == &script);
            if job.specialized
                && job
                    .paths
                    .iter()
                    .all(|path| report.stopped.contains(&job.key(path)))
            {
                // Slang has already identified every instance of this configuration.
                job.fail(&mut failed, "Slang isolation");
            } else if let Some((_, notes)) = saved {
                progress::info("YOSYS", format!("Reusing verified export {}", job.owner));
                warnings.extend(notes);
            } else {
                fs::write(&stamp, []).map_err(|e| e.to_string())?;
                pending.push((i, job));
            }
            for path in &job.paths {
                let key = job.key(path);
                if cache.insert(key, (folder.clone(), job)).is_some() && job.specialized {
                    return Err(format!("Duplicate specialized path {path}"));
                }
                if !job.specialized {
                    break;
                }
            }
            if !pending.is_empty() && (pending.len() == 8 || done + 1 == jobs.len()) {
                let count = done + 1 - pending.len();
                let label = format!(
                    "Bottom-up · {} · {count} / {} modules complete",
                    pending
                        .iter()
                        .map(|(_, j)| if j.specialized {
                            format!("{}({})", j.owner, j.overrides.join(","))
                        } else {
                            j.owner.clone()
                        })
                        .collect::<Vec<_>>()
                        .join(", "),
                    jobs.len()
                );
                progress::partition(count, jobs.len(), label.clone());
                progress::info("YOSYS", label);
                let notes = export_jobs(dir, &pending, top, &mut failed)?;
                for note in &notes {
                    progress::warn("YOSYS", note);
                }
                warnings.extend(notes);
                pending.clear();
            }
        }
        progress::partition(
            jobs.len(),
            jobs.len(),
            "Restoring module connections".into(),
        );
        progress::advance(progress::YOSYS, 0.);
        let mut result = Netlist {
            stopped: failed.keys().cloned().collect(),
            warnings,
            ..Default::default()
        };
        let mut todo = vec![(top.to_owned(), top.to_owned())];
        let mut used = BTreeSet::new();
        let mut reused = 0;
        let mut verified = BTreeMap::new();
        let mut restored = BTreeSet::new();
        while let Some((owner, path)) = todo.pop() {
            if !restored.insert(path.clone()) || !report.structure.contains_key(&path) {
                return Err(format!("Unknown or duplicate partition occurrence {path}"));
            }
            let key = format!("{owner}${path}");
            let (folder, job) = cache
                .get(&key)
                .or_else(|| cache.get(&owner))
                .ok_or_else(|| format!("Missing partition job {path}"))?;
            if !job.paths.contains(&path) {
                return Err(format!("Unexpected partition path {path}"));
            }
            if !used.insert(job.slot) {
                reused += 1;
            }
            progress::stage(format!("Restoring {path} · {reused} reused"))?;
            restore(
                &mut result,
                folder,
                job,
                &owner,
                &path,
                &mut todo,
                &mut verified,
            )?;
        }
        // A failed independent job retains its verified stub from the caller.
        // Never install a stub for an unreachable child of an already cut parent.
        for (ty, cause) in failed {
            if let Some(mut stub) = verified.remove(&ty) {
                let (folder, job) = &cache[&ty];
                if !job.matches(&stub) {
                    return Err(format!("Unverified failed interface {ty}"));
                }
                if cause.starts_with("RTL check failed:") {
                    let actual = Netlist::read(&folder.join("design.json"))?;
                    if !actual
                        .modules
                        .get(&job.owner)
                        .is_some_and(|m| same_ports(m, &stub))
                    {
                        return Err(format!("Inconsistent failed interface {ty}"));
                    }
                }
                stub.attributes.insert("blackbox".into(), 1.into());
                stub.cells.clear();
                stub.netnames.clear();
                if result.modules.insert(ty.clone(), stub).is_some() {
                    return Err(format!("Ambiguous failed module {ty}"));
                }
                if cause == "Slang isolation" {
                    continue;
                }
                let note = format!(
                    "Black box {}: {}. {cause}. Internal Trace disabled",
                    job.owner,
                    ty.split_once('$')
                        .map_or("independent module check", |(_, path)| path)
                );
                progress::warn("YOSYS", &note);
                result.warnings.push(note);
            } else {
                result.stopped.remove(&ty);
            }
        }
        progress::info(
            "YOSYS",
            format!("{} partition jobs · {reused} reused", jobs.len()),
        );
        Ok(Some(result))
    }
}

impl Job {
    fn stub_warning(&self, warning: &str) -> bool {
        let Some(wire) = warning
            .strip_prefix("Warning: Wire ")
            .and_then(|s| s.strip_suffix(" is used but has no driver."))
        else {
            return false;
        };
        let Some((ty, path)) = wire.split_once('$') else {
            return false;
        };
        self.stubs.contains(ty)
            && !self.bounds.contains_key(ty)
            && path
                .strip_prefix(&self.owner)
                .is_some_and(|p| p.starts_with('.'))
    }
    fn key(&self, path: &str) -> String {
        if self.specialized {
            format!("{}${path}", self.owner)
        } else {
            self.owner.clone()
        }
    }
    fn fail(&self, failed: &mut BTreeMap<String, String>, error: &str) {
        for path in &self.paths {
            failed.insert(self.key(path), error.to_owned());
        }
    }
    fn matches(&self, m: &Module) -> bool {
        self.ports.len() == m.ports.len()
            && self.ports.iter().all(|(name, &(out, width))| {
                m.ports.get(name).is_some_and(|p| {
                    p.direction == if out { "output" } else { "input" }
                        && p.bits.len() == width
                        && self
                            .own_bounds
                            .get(name)
                            .is_none_or(|&b| b == (p.offset, p.upto))
                })
            })
    }
    fn script(&self, prefix: &str) -> String {
        let args = self
            .overrides
            .iter()
            .map(|v| format!("-G {v}"))
            .chain(self.files.iter().map(|i| format!("{prefix}unit{i}.sv")))
            .collect::<Vec<_>>()
            .join(" ");
        Slang::script_in(&self.owner, &args, prefix)
    }
    fn accept(
        &self,
        folder: &Path,
        top: &str,
        failed: &mut BTreeMap<String, String>,
        warnings: Option<&[String]>,
    ) -> Result<(), String> {
        // Only a confirmed loop in this exact standalone root is local.
        if let Err(error) = yosys::check_export(folder) {
            if self.owner != top
                && error
                    == format!(
                        "RTL check failed: Warning: found logic loop in module {}:",
                        self.owner
                    )
            {
                self.fail(failed, &error);
                return Ok(());
            }
            return Err(error);
        }
        let Some(warnings) = warnings else {
            return Ok(());
        };
        let data = serde_json::to_vec(&(self.script(""), warnings)).map_err(|e| e.to_string())?;
        fs::write(folder.join("success.json"), data).map_err(|e| e.to_string())
    }
}

fn export_jobs(
    dir: &Path,
    jobs: &[(usize, &Job)],
    top: &str,
    failed: &mut BTreeMap<String, String>,
) -> Result<Vec<String>, String> {
    if jobs.len() > 1 {
        let script = jobs
            .iter()
            .map(|(i, job)| job.script(&format!("part{i}/")))
            .collect::<Vec<_>>()
            .join("design -reset\n");
        match yosys::export(dir, &script) {
            Ok(mut notes) => {
                notes.retain(|note| !jobs.iter().any(|(_, job)| job.stub_warning(note)));
                // A combined stderr stream cannot assign warnings to one
                // job reliably. Only cache silent batches across retries.
                let saved = notes.is_empty().then_some(notes.as_slice());
                for (i, job) in jobs {
                    job.accept(&dir.join(format!("part{i}")), top, failed, saved)?;
                }
                return Ok(notes);
            }
            Err(e) if e.contains("cancelled") => return Err(e),
            Err(_) => progress::info("YOSYS", "Retrying modules in separate processes"),
        }
    }
    let mut warnings = vec![];
    for (i, job) in jobs {
        let folder = dir.join(format!("part{i}"));
        progress::stage(format!("Analyzing {}", job.owner))?;
        let output = yosys::export(&folder, &job.script(""));
        if let Err(error) = &output {
            if job.specialized
                && job.standalone
                && error.starts_with("RTL elaboration failed:")
                && original_lines(dir, &folder, error)
            {
                job.fail(failed, error);
                continue;
            }
        }
        let mut notes = output.map_err(|error| {
            if error.starts_with("RTL elaboration failed:") && !original_lines(dir, &folder, &error)
            {
                format!("Unverified location in {}: {error}", job.owner)
            } else {
                error
            }
        })?;
        notes.retain(|note| !job.stub_warning(note));
        job.accept(&folder, top, failed, Some(&notes))?;
        warnings.extend(notes);
    }
    Ok(warnings)
}

// Removing a neighboring declaration can shift columns on the same line.
// Only forward diagnostics that identify unchanged source to RTL recovery.
fn original_lines(dir: &Path, folder: &Path, error: &str) -> bool {
    let mut found = false;
    for line in error.lines() {
        let Some((_, location)) = line.split_once("unit") else {
            continue;
        };
        let Some((unit, rest)) = location.split_once(".sv:") else {
            continue;
        };
        let (Ok(index), Some(row)) = (
            unit.parse::<usize>(),
            rest.split(':')
                .next()
                .and_then(|n| n.parse::<usize>().ok())
                .and_then(|n| n.checked_sub(1)),
        ) else {
            return false;
        };
        let file = format!("unit{index}.sv");
        let (Ok(original), Ok(part)) = (
            fs::read_to_string(dir.join(&file)),
            fs::read_to_string(folder.join(&file)),
        ) else {
            return false;
        };
        let Some(source) = original.lines().nth(row) else {
            return false;
        };
        if source.trim().is_empty() || part.lines().nth(row) != Some(source) {
            return false;
        }
        found = true;
    }
    found
}

fn restore(
    result: &mut Netlist,
    dir: &Path,
    job: &Job,
    owner: &str,
    path: &str,
    todo: &mut Vec<(String, String)>,
    verified: &mut BTreeMap<String, Module>,
) -> Result<(), String> {
    let mut part = Netlist::read(&dir.join("design.json"))?;
    retention::compare_file(&mut part, &dir.join("original.json"))?;
    result.warnings.append(&mut part.warnings);
    let marker = format!("${owner}.");
    let rename = |key: &str| -> String {
        if key == owner && path != owner {
            format!("{owner}${path}")
        } else {
            key.replacen(&marker, &format!("${path}."), 1)
        }
    };
    let root = part
        .modules
        .get(owner)
        .ok_or_else(|| format!("Missing partition {owner}"))?;
    if root.attributes.contains_key("blackbox")
        || (owner != path
            && !verified
                .get(&job.key(path))
                .is_some_and(|stub| same_ports(root, stub)))
        || (job.specialized && !job.matches(root))
    {
        return Err(format!("Partition port mismatch at {path}"));
    }
    for (key, mut m) in part.modules {
        // Empty parameterized definitions elaborate to type$owner.instance.
        // Qualify the stub by its actual parent path, even for reused jobs.
        if let Some((ty, _)) = key.split_once(&marker) {
            if job.stubs.contains(ty) && !job.bounds.contains_key(ty) {
                if !m.cells.is_empty() || verified.insert(rename(&key), m).is_some() {
                    return Err(format!("Invalid specialized stub {key}"));
                }
                continue;
            }
        }
        if job.stubs.contains(&key) {
            if !m.attributes.contains_key("blackbox") {
                return Err(format!("Unverified partition stub {key}"));
            }
            // read_slang omits offset/upto for black-box ports. Fill only
            // omitted metadata from the original elaborated declaration.
            let bounds = job
                .bounds
                .get(&key)
                .ok_or_else(|| format!("Missing specialization {key}"))?;
            for (name, &(offset, upto)) in bounds {
                if let Some(port) = m.ports.get_mut(name) {
                    if port.offset == 0 && port.upto == 0 {
                        port.offset = offset;
                        port.upto = upto;
                    }
                }
            }
            if verified.get(&key).is_some_and(|old| !same_ports(old, &m)) {
                return Err(format!("Inconsistent partition stub {key}"));
            }
            verified.insert(key, m);
            continue;
        }
        if path != owner {
            m.attributes.remove("top");
        }
        let key = rename(&key);
        let parent = key.split_once('$').map_or(path, |(_, p)| p);
        for (name, cell) in &mut m.cells {
            if let Some((ty, _)) = cell.ty.split_once(&marker) {
                if job.stubs.contains(ty) && !job.bounds.contains_key(ty) {
                    let child = format!("{parent}.{name}");
                    let target = format!("{ty}${child}");
                    if rename(&cell.ty) != target {
                        return Err(format!("Ambiguous specialization {child}"));
                    }
                    if !result.stopped.contains(&target) {
                        todo.push((ty.to_owned(), child));
                    }
                    cell.ty = target;
                    continue;
                }
            }
            if job.stubs.contains(&cell.ty) {
                if result.stopped.contains(&cell.ty) {
                    continue;
                }
                let child = format!("{parent}.{name}");
                todo.push((cell.ty.clone(), child.clone()));
                cell.ty = format!("{}${child}", cell.ty);
            } else {
                cell.ty = rename(&cell.ty);
            }
        }
        if let Some(old) = result.modules.get(&key) {
            if old.attributes.contains_key("blackbox")
                && m.attributes.contains_key("blackbox")
                && same_ports(old, &m)
            {
                continue;
            }
            return Err(format!("Ambiguous partition key {key}"));
        }
        result.modules.insert(key, m);
    }
    Ok(())
}
fn same_ports(a: &Module, b: &Module) -> bool {
    a.ports.len() == b.ports.len()
        && a.ports.iter().all(|(k, v)| {
            b.ports.get(k).is_some_and(|p| {
                p.direction == v.direction
                    && p.bits.len() == v.bits.len()
                    && p.offset == v.offset
                    && p.upto == v.upto
            })
        })
}
