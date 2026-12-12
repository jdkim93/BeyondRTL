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
    choices: Vec<String>,
    sources: usize,
    warnings: Vec<String>,
    locations: std::collections::BTreeMap<String, String>,
}

pub(super) struct Slang(PathBuf);
impl Slang {
    pub fn installed() -> Option<Self> {
        if let Some(exe) = std::env::var_os("SILICONWORKS_SLANG_PYTHON") {
            return Some(Self(exe.into()));
        }
        let path = PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join("SiliconWorks/tools/slang/Scripts/python.exe");
        path.is_file().then_some(Self(path))
    }
    pub fn open(
        &self,
        work: &tempfile::TempDir,
        top: &Path,
        files: &[PathBuf],
    ) -> Result<Vec<String>, String> {
        let dir = work.path();
        fs::write(dir.join("analyze.py"), include_str!("analyze.py")).map_err(|e| e.to_string())?;
        fs::write(dir.join("boundaries.py"), include_str!("boundaries.py"))
            .map_err(|e| e.to_string())?;
        fs::write(dir.join("analog.py"), include_str!("analog.py")).map_err(|e| e.to_string())?;
        let request = serde_json::json!({"top":top, "files":files});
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
        let out = cmd
            .current_dir(work.path())
            .args(["-B", "-X", "utf8", "analyze.py"])
            .args(name)
            .output()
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
        let report = self.run(work, Some(name))?;
        let files = (0..report.sources)
            .map(|n| format!("unit{n}.sv"))
            .collect::<Vec<_>>()
            .join(" ");
        // Preserve RAM boundaries. Lowering an entire SoC to individual
        // memory bits can exhaust the WASM runtime before JSON export.
        let script = format!(
            "read_slang -j 1 --single-unit --keep-hierarchy --top {name} {files}\n\
             hierarchy -check -top {name}\n\
             proc\ndelete t:$print\nmemory -nomap\nopt\ncheck -assert\n\
             write_json -noscopeinfo design.json\n"
        );
        let mut result = match elaborate(work, &script) {
            Err(e) if e.contains("hierarchical reference across preserved module boundary") => {
                let mut flat = elaborate(work, &script.replace(" --keep-hierarchy", ""))?;
                flat.warnings.insert(
                    0,
                    "Cross-module reference: flattened preview. Instance hierarchy is unavailable."
                        .into(),
                );
                flat
            }
            other => other?,
        };
        restore_names(&mut result, name);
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
