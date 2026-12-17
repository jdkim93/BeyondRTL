//! The Python adapter runs only during import. All generated files live in the import tempdir.
use super::{yosys::elaborate, Netlist};
use serde::Deserialize;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Deserialize)]
struct Analysis {
    stopped: std::collections::BTreeSet<String>,
    structure: std::collections::BTreeMap<String, super::wiring::Sheet>,
    regions: std::collections::BTreeMap<String, String>,
    tags: std::collections::BTreeMap<String, super::Tags>,
    holes: Vec<(String, String)>,
    port_types: std::collections::BTreeMap<
        String,
        std::collections::BTreeMap<String, crate::model::RealType>,
    >,
    choices: Vec<String>,
    sources: usize,
    warnings: Vec<String>,
    locations: std::collections::BTreeMap<String, String>,
}

pub(super) struct Slang(PathBuf);
impl Slang {
    pub fn installed() -> Option<Self> {
        if let Some(exe) = crate::app_paths::tool_override("SLANG_PYTHON") {
            return Some(Self(exe.into()));
        }
        crate::app_paths::tool("slang/Scripts/python.exe").map(Self)
    }
    pub fn open(
        &self,
        work: &tempfile::TempDir,
        top: &Path,
        files: &[PathBuf],
        settings: &super::defines::Settings,
    ) -> Result<Vec<String>, String> {
        let dir = work.path();
        fs::write(dir.join("staging.py"), include_str!("staging.py")).map_err(|e| e.to_string())?;
        fs::write(dir.join("wiring.py"), include_str!("wiring.py")).map_err(|e| e.to_string())?;
        fs::write(dir.join("regions.py"), include_str!("regions.py")).map_err(|e| e.to_string())?;
        fs::write(dir.join("annotations.py"), include_str!("annotations.py"))
            .map_err(|e| e.to_string())?;
        fs::write(dir.join("analyze.py"), include_str!("analyze.py")).map_err(|e| e.to_string())?;
        fs::write(dir.join("boundaries.py"), include_str!("boundaries.py"))
            .map_err(|e| e.to_string())?;
        fs::write(dir.join("analog.py"), include_str!("analog.py")).map_err(|e| e.to_string())?;
        fs::write(
            dir.join("analog_objects.py"),
            include_str!("analog_objects.py"),
        )
        .map_err(|e| e.to_string())?;
        fs::write(dir.join("real_ports.py"), include_str!("real_ports.py"))
            .map_err(|e| e.to_string())?;
        fs::write(dir.join("mixed_flow.py"), include_str!("mixed_flow.py"))
            .map_err(|e| e.to_string())?;
        let request = serde_json::json!({"top":top, "files":files,
            "defines":settings.defines,"includes":settings.includes});
        fs::write(dir.join("request.json"), request.to_string()).map_err(|e| e.to_string())?;
        Ok(self.run(work, None)?.choices)
    }
    fn run(&self, work: &tempfile::TempDir, name: Option<&str>) -> Result<Analysis, String> {
        let mut cmd = Command::new(&self.0);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let out = super::progress::output(
            cmd.current_dir(work.path())
                .args(["-B", "-X", "utf8", "analyze.py"])
                .args(name),
        )
        .map_err(|e| format!("Cannot run Slang adapter {}: {e}", self.0.display()))?;
        if !out.status.success() {
            return Err(format!(
                "Slang: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        serde_json::from_slice(&out.stdout).map_err(|e| format!("Invalid Slang response: {e}"))
    }
    pub fn compile(&self, work: &tempfile::TempDir, name: &str) -> Result<Netlist, String> {
        self.compile_attempt(work, name, false)
    }
    fn compile_attempt(
        &self,
        work: &tempfile::TempDir,
        name: &str,
        retried: bool,
    ) -> Result<Netlist, String> {
        let report = self.run(work, Some(name))?;
        for message in &report.warnings {
            super::progress::warn("SLANG", message);
        }
        let files = (0..report.sources)
            .map(|n| format!("unit{n}.sv"))
            .collect::<Vec<_>>()
            .join(" ");
        // Preserve RAM boundaries. Lowering an entire SoC to individual
        // memory bits can exhaust the WASM runtime before JSON export.
        let script = format!(
            "read_slang -j 1 --no-proc --no-synthesis-define --timescale 1ns/1ps --single-unit --keep-hierarchy --top {name} {files}\n\
             hierarchy -check -top {name}\ntee -o hierarchy.done log hierarchy\n\
             setattr -set keep 1 t:* t:$* %d\n\
             design -save original\nsetattr -set keep 1 w:*\nproc\ndelete t:$print\nmemory -nomap\n\
             write_json -noscopeinfo original.json\ntee -o original.done log original\ndesign -load original\ndesign -delete original\nproc\ndelete t:$print\nmemory -nomap\nopt\ntee -o checks.log check\ntee -o checks.done log checked\n\
             write_json -noscopeinfo design.json\n"
        );
        let mut flattened = false;
        let mut result = match elaborate(work, &script) {
            Err(e)
                if report.regions.is_empty()
                    && e.contains("hierarchical reference across preserved module boundary") =>
            {
                flattened = true;
                let mut flat = elaborate(work, &script.replace(" --keep-hierarchy", ""))?;
                flat.warnings.insert(
                    0,
                    "Cross-module reference: flattened preview. Instance hierarchy is unavailable."
                        .into(),
                );
                flat
            }
            Err(e)
                if !retried
                    && e.starts_with("RTL elaboration failed:")
                    && e.contains("unit")
                    && e.contains(".sv:") =>
            {
                // Only the staged copy is rewritten. The adapter must prove an
                // unambiguous error inside a child body before retrying.
                fs::write(work.path().join("isolate-error.txt"), &e)
                    .map_err(|err| err.to_string())?;
                super::progress::stage("Checking failed child boundaries")?;
                return self
                    .compile_attempt(work, name, true)
                    .map_err(|reason| format!("{e}\nIsolation failed: {reason}"));
            }
            other => other?,
        };
        super::progress::stage("Comparing original and optimized signals")?;
        super::retention::compare(
            &mut result,
            Netlist::read(&work.path().join("original.json"))?,
        );
        restore_names(&mut result, name);
        result.stopped = report.stopped;
        result.tags = report.tags;
        result.regions = report.regions;
        if !flattened {
            super::wiring::bind(&mut result, name, report.structure)?;
        }
        result.real_ports = report.port_types;
        // A dummy slot keeps positional syntax valid only during elaboration.
        for (ty, pin) in report.holes {
            if let Some(m) = result.modules.get_mut(&ty) {
                m.ports.remove(&pin);
            }
            for c in result
                .modules
                .values_mut()
                .flat_map(|m| m.cells.values_mut())
                .filter(|c| c.ty == ty)
            {
                if c.connections.get(&pin).is_some_and(|bits| !bits.is_empty()) {
                    return Err(format!("Unexpected driver at unresolved slot {ty}.{pin}"));
                }
                c.connections.remove(&pin);
                c.port_directions.remove(&pin);
            }
        }
        for module in result.modules.values_mut() {
            for cell in module.cells.values_mut() {
                if let Some(src) = cell.attributes.src.as_deref().filter(|s| !s.contains('|')) {
                    if let Some((path, position)) = src.split_once(':') {
                        let line = position.split('.').next().unwrap_or_default();
                        cell.source = report.locations.get(&format!("{path}:{line}")).cloned();
                    }
                }
            }
        }
        result.warnings.extend(report.warnings);
        Ok(result)
    }
}

/// read_slang specializes a module as <type>$<top>.<instance>. Keep distinct
/// variants separate, but retain the original key when it is unambiguous.
fn restore_names(netlist: &mut Netlist, top: &str) {
    use std::collections::BTreeMap;
    let marker = format!("${top}.");
    let mut by_type = BTreeMap::<String, Vec<String>>::new();
    for key in netlist.modules.keys() {
        if let Some((ty, _)) = key.split_once(&marker) {
            by_type.entry(ty.to_owned()).or_default().push(key.clone());
        }
    }
    let mut renamed = BTreeMap::new();
    for (ty, keys) in by_type {
        if keys.len() == 1 && !netlist.modules.contains_key(&ty) {
            let m = netlist.modules.remove(&keys[0]).unwrap();
            netlist.modules.insert(ty.clone(), m);
            renamed.insert(keys[0].clone(), ty);
        } else {
            for k in keys {
                netlist
                    .modules
                    .get_mut(&k)
                    .unwrap()
                    .attributes
                    .insert("hdlname".into(), ty.clone().into());
            }
        }
    }
    for m in netlist.modules.values_mut() {
        for c in m.cells.values_mut() {
            if let Some(ty) = renamed.get(&c.ty) {
                c.ty.clone_from(ty);
            }
        }
    }
}
