use super::Netlist;

pub(super) fn elaborate(work: &tempfile::TempDir, script: &str) -> Result<Netlist, String> {
    std::fs::write(work.path().join("import.ys"), script).map_err(|e| e.to_string())?;
    let programs = if let Some(exe) = std::env::var_os("SILICONWORKS_YOSYS") {
        vec![exe]
    } else {
        let mut programs = vec!["yosys".into(), "yowasp-yosys".into()];
        if let Some(base) = std::env::var_os("LOCALAPPDATA") {
            let bundled = std::path::PathBuf::from(&base)
                .join("SiliconWorks/tools/slang/Scripts/yowasp-yosys.exe");
            if bundled.is_file() {
                programs.insert(0, bundled.into_os_string());
            }
            programs.push(
                std::path::PathBuf::from(base)
                    .join("SiliconWorks/tools/yosys/Scripts/yowasp-yosys.exe")
                    .into_os_string(),
            );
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
        match cmd
            .current_dir(work.path())
            .args(["-Q", "-q", "-s", "import.ys"])
            .output()
        {
            Ok(out) if out.status.success() => {
                let mut netlist = Netlist::read(&work.path().join("design.json"))?;
                let stderr = String::from_utf8_lossy(&out.stderr);
                netlist.warnings.extend(
                    stderr
                        .lines()
                        .filter(|s| s.contains("Warning:"))
                        .take(4)
                        .map(str::to_owned),
                );
                return Ok(netlist);
            }
            Ok(out) => {
                return Err(format!(
                    "RTL elaboration failed: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                ))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("Verilog import requires Yosys on PATH or SILICONWORKS_YOSYS. You can also open a Yosys JSON netlist.".into())
}
