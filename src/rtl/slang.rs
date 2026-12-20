//! The Python adapter runs only during import. All generated files live in the import tempdir.
use super::{yosys::elaborate, Netlist};
#[path = "partition.rs"]
mod partition;
use serde::Deserialize;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Deserialize)]
struct Analysis {
    aliases: std::collections::BTreeMap<String, String>,
    stopped: std::collections::BTreeSet<String>,
    structure: std::collections::BTreeMap<String, super::wiring::Sheet>,
    regions: std::collections::BTreeMap<String, String>,
    tags: std::collections::BTreeMap<String, super::Tags>,
    holes: Vec<(String, String)>,
    port_types:
        std::collections::BTreeMap<String, std::collections::BTreeMap<String, super::RealPort>>,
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
        fs::write(dir.join("partitions.py"), include_str!("partitions.py"))
            .map_err(|e| e.to_string())?;
        fs::write(dir.join("variants.py"), include_str!("variants.py"))
            .map_err(|e| e.to_string())?;
        fs::write(dir.join("units.py"), include_str!("units.py")).map_err(|e| e.to_string())?;
        fs::write(dir.join("interfaces.py"), include_str!("interfaces.py"))
            .map_err(|e| e.to_string())?;
        fs::write(dir.join("staging.py"), include_str!("staging.py")).map_err(|e| e.to_string())?;
        fs::write(dir.join("wiring.py"), include_str!("wiring.py")).map_err(|e| e.to_string())?;
        fs::write(dir.join("regions.py"), include_str!("regions.py")).map_err(|e| e.to_string())?;
        fs::write(dir.join("annotations.py"), include_str!("annotations.py"))
            .map_err(|e| e.to_string())?;
        fs::write(dir.join("analyze.py"), include_str!("analyze.py")).map_err(|e| e.to_string())?;
        fs::write(dir.join("isolation.py"), include_str!("isolation.py"))
            .map_err(|e| e.to_string())?;
        fs::write(dir.join("recovery.py"), include_str!("recovery.py"))
            .map_err(|e| e.to_string())?;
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
        use std::collections::BTreeSet;
        let mut tried = BTreeSet::new();
        let mut terminal = false;
        let mut previous = None;
        for pass in 0..=64 {
            let report = self.run(work, Some(name)).map_err(|e| match &previous {
                Some(cause) => format!("{cause}\nIsolation failed: {e}"),
                None => e,
            })?;
            for message in &report.warnings {
                super::progress::warn("SLANG", message);
            }
            let script = Self::script(name, report.sources, "unit");
            let size: u64 = (0..report.sources)
                .filter_map(|i| fs::metadata(work.path().join(format!("unit{i}.sv"))).ok())
                .map(|m| m.len())
                .sum();
            super::progress::info(
                "YOSYS",
                format!(
                    "{} units · {size} bytes · {} occurrences",
                    report.sources,
                    report.structure.len()
                ),
            );
            let already_top = report
                .stopped
                .iter()
                .any(|ty| ty == &format!("SIW_failed_top_{name}"));
            let count = report.sources;
            match self.compile_attempt(work, name, report, &script) {
                Err(error)
                    if !terminal
                        && !already_top
                        && (error.starts_with("RTL elaboration failed:")
                            || error.starts_with("RTL check failed:")) =>
                {
                    super::progress::yosys_recovery(pass + 1, &error);
                    super::progress::stage("Checking failed RTL boundaries")?;
                    let located = error.contains("unit") && error.contains(".sv:");
                    let mut mask = vec![];
                    terminal = pass >= 63;
                    if !terminal && (!located || !tried.insert(error.clone())) {
                        mask = self.probe_hierarchy(work, name, count, &error)?;
                        terminal = mask.is_empty() || !tried.insert(format!("probe {mask:?}"));
                    }
                    let action = serde_json::json!({
                        "error": error, "mask": mask, "top": terminal, "attempt": pass + 1
                    });
                    fs::write(work.path().join("retry.json"), action.to_string())
                        .map_err(|e| e.to_string())?;
                    previous = Some(error);
                }
                result => return result,
            }
        }
        Err(previous.unwrap_or_else(|| "RTL recovery exhausted".into()))
    }

    fn script(name: &str, sources: usize, prefix: &str) -> String {
        let files = (0..sources)
            .map(|n| format!("{prefix}{n}.sv"))
            .collect::<Vec<_>>()
            .join(" ");
        Self::script_files(name, &files)
    }
    fn script_files(name: &str, files: &str) -> String {
        Self::script_in(name, files, "")
    }
    fn script_in(name: &str, files: &str, prefix: &str) -> String {
        // Preserve RAM boundaries. Lowering an entire SoC to individual
        // memory bits can exhaust the WASM runtime before JSON export.
        format!(
            "read_slang -j 1 --no-proc --no-synthesis-define --timescale 1ns/1ps --keep-hierarchy --top {name} {files}\n\
             hierarchy -check -top {name}\ntee -o {prefix}hierarchy.done log hierarchy\n\
             setattr -set keep 1 t:* t:$* %d\n\
             design -save original\nsetattr -set keep 1 w:*\nproc\ndelete t:$print\nmemory -nomap\n\
             write_json -noscopeinfo {prefix}original.json\ntee -o {prefix}original.done log original\ndesign -load original\ndesign -delete original\nproc\ndelete t:$print\nmemory -nomap\nopt\ntee -o {prefix}checks.log check\ntee -o {prefix}checks.done log checked\n\
             write_json -noscopeinfo {prefix}design.json\n"
        )
    }

    fn probe_hierarchy(
        &self,
        work: &tempfile::TempDir,
        name: &str,
        count: usize,
        error: &str,
    ) -> Result<Vec<String>, String> {
        let dir = work.path();
        let prepare = |mask: Option<&[String]>| -> Result<Vec<String>, String> {
            super::progress::stage("Locating RTL failure by hierarchy")?;
            let mut req = serde_json::json!({"count":count,"top":name});
            if let Some(names) = mask {
                req["mask"] = serde_json::json!(names);
            }
            fs::write(dir.join("probe.json"), req.to_string()).map_err(|e| e.to_string())?;
            let mut cmd = Command::new(&self.0);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x08000000);
            }
            let out = super::progress::output(cmd.current_dir(dir).args([
                "-B",
                "-X",
                "utf8",
                "isolation.py",
            ]))
            .map_err(|e| e.to_string())?;
            if !out.status.success() {
                return Err(format!(
                    "RTL hierarchy probe failed: {}",
                    String::from_utf8_lossy(&out.stderr)
                ));
            }
            serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())
        };
        let mut candidates = prepare(None)?;
        if candidates.is_empty() {
            return Ok(vec![]);
        }
        let trial = Self::script(name, count, "probe");
        let works = |names: &[String]| -> Result<bool, String> {
            prepare(Some(names))?;
            match elaborate(work, &trial) {
                Ok(_) => Ok(true),
                Err(e)
                    if e.starts_with("RTL elaboration failed:")
                        || e.starts_with("RTL check failed:") =>
                {
                    Ok(false)
                }
                Err(e) => Err(e),
            }
        };
        // Yosys names a specialized module as type$top.path. Confirm
        // the proposed cut before falling back to a hierarchy-wide search.
        if let Some((ty, _)) = error
            .strip_prefix("RTL check failed: Warning: found logic loop in module ")
            .and_then(|key| key.split_once('$'))
        {
            if let Some(candidate) = candidates.iter().find(|s| s.as_str() == ty) {
                if works(std::slice::from_ref(candidate))? {
                    return Ok(vec![candidate.clone()]);
                }
            }
        }
        // Keep the original selected top and parameter bindings for every test.
        // Commit only a set whose removal actually restored the entire design.
        if !works(&candidates)? {
            return Ok(vec![]);
        }
        // Restore parents before leaves. If both halves contain errors,
        // continue shrinking each half while holding the other cuts fixed.
        let mut pending = vec![(0, candidates.len())];
        let mut probes = 0;
        while let Some((lo, hi)) = pending.pop() {
            if hi - lo <= 1 || probes >= 24 {
                continue;
            }
            let mid = lo + (hi - lo) / 2;
            let mut left = candidates.clone();
            left.drain(mid..hi);
            probes += 1;
            if works(&left)? {
                candidates = left;
                pending.push((lo, mid));
                continue;
            }
            if probes >= 24 {
                break;
            }
            let mut right = candidates.clone();
            right.drain(lo..mid);
            probes += 1;
            if works(&right)? {
                candidates = right;
                pending.push((lo, lo + hi - mid));
            } else {
                // Process the higher range first, keeping lower indices stable.
                pending.push((lo, mid));
                pending.push((mid, hi));
            }
        }
        Ok(candidates)
    }

    fn compile_attempt(
        &self,
        work: &tempfile::TempDir,
        name: &str,
        report: Analysis,
        script: &str,
    ) -> Result<Netlist, String> {
        super::progress::advance(super::progress::YOSYS, 0.);
        let mode = std::env::var("BEYONDRTL_PARTITION").unwrap_or_default();
        if mode != "0" && mode != "auto" && report.structure.len() > 1 {
            super::progress::stage("Planning independent modules")?;
            match self.partition(work, name, &report) {
                Ok(Some(result)) => return Self::finish(result, name, report, false),
                Ok(None) => (),
                Err(e)
                    if e.starts_with("RTL elaboration failed:")
                        || mode == "1"
                        || e.contains("cancelled")
                        || e.starts_with("Yosys out of memory") =>
                {
                    return Err(e)
                }
                Err(e) => super::progress::warn(
                    "YOSYS",
                    &format!("Module analysis failed, checking whole hierarchy: {e}"),
                ),
            }
        }
        let mut flattened = false;
        let mut result = match elaborate(work, script) {
            Err(e) if e.starts_with("Yosys out of memory") && mode == "auto" => {
                super::progress::stage("Memory limit · planning independent modules")?;
                return match self.partition(work, name, &report) {
                    Ok(Some(mut result)) => {
                        result.warnings.push("Yosys memory limit reached. Independent module analysis recovered the hierarchy.".into());
                        Self::finish(result, name, report, false)
                    }
                    Ok(None) => Err(e),
                    Err(reason) => Err(format!("{e}\nPartition retry failed: {reason}")),
                };
            }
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
            other => other?,
        };
        super::progress::stage("Comparing original and optimized signals")?;
        super::retention::compare_file(&mut result, &work.path().join("original.json"))?;
        Self::finish(result, name, report, flattened)
    }
    fn finish(
        mut result: Netlist,
        name: &str,
        report: Analysis,
        flattened: bool,
    ) -> Result<Netlist, String> {
        result.stopped.extend(report.stopped);
        for key in &result.stopped {
            if key.contains('$') {
                if let Some(m) = result.modules.get_mut(key) {
                    m.attributes.insert("blackbox".into(), 1.into());
                    m.cells.clear();
                    m.netnames.clear();
                }
            }
        }
        restore_names(&mut result, name);
        result.tags = report.tags;
        result.regions = report.regions;
        if !flattened {
            super::wiring::bind(&mut result, name, report.structure)?;
        }
        for (alias, original) in report.aliases {
            if let Some(module) = result.modules.get_mut(&alias) {
                module.attributes.insert("hdlname".into(), original.into());
            }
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
                        let path = path.rsplit(['/', '\\']).next().unwrap_or(path);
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

#[test]
#[ignore = "requires Slang and Yosys"]
fn shared_interface_preserves_partitioned_modport_connections() {
    let engine = Slang::installed().unwrap();
    let src = tempfile::tempdir().unwrap();
    let mut files = Vec::new();
    for (name, text) in [
        ("intf.svh", "`include \"bus.svh\"\n"),
        ("bus.svh", "interface bus; logic a; modport rx(input a); endinterface\n"),
        ("top.sv", "`include \"intf.svh\"\nmodule top(input i,output o); bus b(); assign b.a=i; iotop u_iotop(b,o); endmodule"),
        ("io.sv", "`include \"intf.svh\"\nmodule iotop(bus.rx b,output o); dtop u_dtop(b.a,o); endmodule"),
        ("digital.sv", "`include \"intf.svh\"\nmodule dtop(input i,output o); assign o=~i; endmodule"),
    ] {
        let path = src.path().join(name);
        fs::write(&path, text).unwrap();
        files.push(path);
    }
    let work = tempfile::tempdir().unwrap();
    engine
        .open(&work, &files[2], &files, &Default::default())
        .unwrap();
    let report = engine.run(&work, Some("top")).unwrap();
    assert!(report.stopped.is_empty());
    let parts = engine
        .partition(&work, "top", &report)
        .unwrap()
        .expect("independent dtop");
    let split = Slang::finish(parts, "top", report, false).unwrap();
    assert!(split.stopped.is_empty());
    for name in ["top", "iotop", "dtop"] {
        assert!(split.modules.contains_key(name), "{name}");
    }
    let report = engine.run(&work, Some("top")).unwrap();
    let mut whole = elaborate(&work, &Slang::script("top", report.sources, "unit")).unwrap();
    super::retention::compare_file(&mut whole, &work.path().join("original.json")).unwrap();
    let reference = Slang::finish(whole, "top", report, false)
        .unwrap()
        .project("top")
        .unwrap();
    let actual = split.project("top").unwrap();
    assert!(actual.connections == reference.connections);
    for (key, module) in reference.modules {
        assert!(
            actual.modules[&key].connections == module.connections,
            "{key}"
        );
    }
}

#[test]
#[ignore = "requires Slang and Yosys"]
fn partition_reuses_occurrences_and_preserves_specializations() {
    let Some(engine) = Slang::installed() else {
        panic!("missing Slang")
    };
    let src = tempfile::tempdir().unwrap();
    let file = src.path().join("top.sv");
    fs::write(
        &file,
        r#"module top(input [3:0] a,output [3:0] y);
        mid u0(a[1:0],y[1:0]); mid u1(a[3:2],y[3:2]); endmodule
        module mid(input [0:1] a,output [5:4] y);
        leaf #(2) sub(a,y); endmodule
        module leaf #(parameter W=1)(input [W-1:0] a,output [W-1:0] y);
        assign y=~a; endmodule"#,
    )
    .unwrap();
    let work = tempfile::tempdir().unwrap();
    engine
        .open(
            &work,
            &file,
            std::slice::from_ref(&file),
            &Default::default(),
        )
        .unwrap();
    let report = engine.run(&work, Some("top")).unwrap();
    let parts = engine
        .partition(&work, "top", &report)
        .unwrap()
        .expect("independent mid");
    // Replanning without changed units must reuse the same successful exports.
    let stamp = work.path().join("part2/success.json");
    let modified = fs::metadata(&stamp).unwrap().modified().unwrap();
    let retry = engine.partition(&work, "top", &report).unwrap().unwrap();
    assert_eq!(modified, fs::metadata(&stamp).unwrap().modified().unwrap());
    assert_eq!(
        parts.modules.keys().collect::<Vec<_>>(),
        retry.modules.keys().collect::<Vec<_>>()
    );
    let split = Slang::finish(parts, "top", report, false).unwrap();
    let report = engine.run(&work, Some("top")).unwrap();
    let mut whole = elaborate(&work, &Slang::script("top", report.sources, "unit")).unwrap();
    super::retention::compare_file(&mut whole, &work.path().join("original.json")).unwrap();
    let whole = Slang::finish(whole, "top", report, false).unwrap();
    assert_eq!(
        whole.modules.keys().collect::<Vec<_>>(),
        split.modules.keys().collect::<Vec<_>>()
    );
    assert_eq!(split.modules.len(), 5);
    let a = whole.project("top").unwrap();
    let b = split.project("top").unwrap();
    assert!(a.connections == b.connections);
    for (name, m) in &a.modules {
        assert!(m.connections == b.modules[name].connections, "{name}");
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
            if netlist.stopped.remove(&keys[0]) {
                netlist.stopped.insert(ty.clone());
            }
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
