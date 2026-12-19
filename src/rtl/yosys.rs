use super::Netlist;

pub(super) fn elaborate(work: &tempfile::TempDir, script: &str) -> Result<Netlist, String> {
    std::fs::write(work.path().join("import.ys"), script).map_err(|e| e.to_string())?;
    let programs = if let Some(exe) = crate::app_paths::tool_override("YOSYS") {
        vec![exe]
    } else {
        let mut programs = vec!["yosys".into(), "yowasp-yosys".into()];
        if let Some(exe) = crate::app_paths::tool("slang/Scripts/yowasp-yosys.exe") {
            programs.insert(0, exe.into_os_string());
        }
        if let Some(exe) = crate::app_paths::tool("yosys/Scripts/yowasp-yosys.exe") {
            programs.push(exe.into_os_string());
        }
        programs
    };
    for exe in programs {
        let mut cmd = std::process::Command::new(exe);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        super::progress::advance(super::progress::YOSYS, 0.);
        super::progress::stage("Analyzing digital logic · Yosys")?;
        match super::progress::output(cmd.current_dir(work.path()).args([
            "-Q",
            "-q",
            "-s",
            "import.ys",
        ])) {
            Ok(out) if out.status.success() => {
                if script.contains("tee -o checks.log") {
                    let log = std::fs::read_to_string(work.path().join("checks.log"))
                        .map_err(|e| e.to_string())?;
                    for line in log.lines().filter(|s| s.starts_with("Warning:")) {
                        if !line.ends_with("is used but has no driver.") {
                            return Err(format!("RTL check failed: {line}"));
                        }
                    }
                }
                super::progress::stage("Reading optimized hierarchy")?;
                let mut netlist = Netlist::read(&work.path().join("design.json"))?;
                let stderr = String::from_utf8_lossy(&out.stderr);
                netlist.warnings.extend(
                    stderr
                        .lines()
                        .filter(|s| s.contains("Warning:"))
                        .map(str::to_owned),
                );
                for warning in &netlist.warnings {
                    super::progress::warn("YOSYS", warning);
                }
                return Ok(netlist);
            }
            Ok(out) => {
                let mut error = String::from_utf8_lossy(&out.stderr).trim().to_owned();
                // read_slang prints AST diagnostics on stdout and the failure on stderr.
                if error.contains("Feature unimplemented") {
                    for line in String::from_utf8_lossy(&out.stdout).lines() {
                        if let Some(location) = line.trim().strip_prefix("Source line unit") {
                            if let Some((position, _)) = location.split_once(": ") {
                                error.push_str(&format!("\nSource line unit{position}:"));
                            }
                        }
                    }
                }
                return Err(format!("RTL elaboration failed: {error}"));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("Verilog import requires Yosys on PATH or BEYONDRTL_YOSYS. You can also open a Yosys JSON netlist.".into())
}
