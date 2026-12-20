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
    owner: String,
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
        fs::write(dir.join("partitions.py"), include_str!("partitions.py"))
            .map_err(|e| e.to_string())?;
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
        for (done, (i, job)) in jobs.iter().enumerate().rev().enumerate() {
            let folder = dir.join(format!("part{i}"));
            let label = format!("{} · {done} / {} modules complete", job.owner, jobs.len());
            progress::partition(done, jobs.len(), label.clone());
            progress::info("YOSYS", label);
            let files = job
                .files
                .iter()
                .map(|n| format!("unit{n}.sv"))
                .collect::<Vec<_>>()
                .join(" ");
            let script = Self::script_files(&job.owner, &files);
            let n = yosys::run(&folder, &script)
                .map_err(|e| format!("Partition {} failed: {e}", job.owner))?;
            warnings.extend(n.warnings);
            cache.insert(job.owner.clone(), (folder, job));
        }
        let mut result = Netlist {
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
            if !used.insert(owner.clone()) {
                reused += 1;
            }
            progress::stage(format!("Restoring {path} · {reused} reused"))?;
            let (folder, job) = cache
                .get(&owner)
                .ok_or_else(|| format!("Missing partition job {owner}"))?;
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
        progress::info(
            "YOSYS",
            format!("{} partition jobs · {reused} reused", jobs.len()),
        );
        Ok(Some(result))
    }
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
                .get(owner)
                .is_some_and(|stub| same_ports(root, stub)))
    {
        return Err(format!("Partition port mismatch at {path}"));
    }
    for (key, mut m) in part.modules {
        if job.stubs.contains(&key) {
            if !m.attributes.contains_key("blackbox") {
                return Err(format!("Unverified partition stub {key}"));
            }
            // read_slang omits offset/upto for black-box ports. Fill only
            // omitted metadata from the original elaborated declaration.
            for (name, &(offset, upto)) in &job.bounds[&key] {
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
            if job.stubs.contains(&cell.ty) {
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
