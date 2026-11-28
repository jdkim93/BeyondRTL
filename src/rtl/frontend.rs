//! Run the external elaborator in an isolated temporary directory.
use super::Netlist;
impl Netlist {
    pub fn verilog(paths: &[std::path::PathBuf]) -> Result<Self, String> {
        if paths.is_empty() {
            return Err("Select at least one RTL file.".into());
        }
        let work = tempfile::tempdir().map_err(|e| e.to_string())?;
        let mut script = String::new();
        for (i, path) in paths.iter().enumerate() {
            let sv = path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("sv"));
            let file = format!("input_{i}.v");
            std::fs::copy(path, work.path().join(&file)).map_err(|e| e.to_string())?;
            script.push_str(&format!(
                "read_verilog {} {file}\n",
                if sv { "-sv" } else { "" }
            ));
        }
        script.push_str(
            "hierarchy -check -auto-top\nproc\nopt_clean\ncheck -assert\nwrite_json design.json\n",
        );
        std::fs::write(work.path().join("import.ys"), script).map_err(|e| e.to_string())?;
        let programs = if let Some(exe) = std::env::var_os("SILICONWORKS_YOSYS") {
            vec![exe]
        } else {
            let mut programs = vec!["yosys".into(), "yowasp-yosys".into()];
            if let Some(base) = std::env::var_os("LOCALAPPDATA") {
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
                    return Self::read(&work.path().join("design.json"))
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
}
