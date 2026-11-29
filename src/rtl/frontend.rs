//! Run the external elaborator in an isolated temporary directory.
use super::Netlist;
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};
fn collect(dir: &Path, files: &mut Vec<PathBuf>) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let ty = entry.file_type().map_err(|e| e.to_string())?;
        let path = entry.path();
        if ty.is_dir() {
            collect(&path, files)?
        } else if ty.is_file() && matches!(extension(&path).as_str(), "v" | "sv" | "vh" | "svh") {
            files.push(path);
        }
    }
    Ok(())
}
fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}
impl Netlist {
    pub fn folder(dir: &Path) -> Result<Self, String> {
        let mut files = Vec::new();
        collect(dir, &mut files)?;
        files.sort();
        let work = tempfile::tempdir().map_err(|e| e.to_string())?;
        let mut sources = Vec::new();
        let mut includes = BTreeSet::new();
        for path in files {
            let rel = Path::new("src").join(path.strip_prefix(dir).map_err(|e| e.to_string())?);
            let name = rel
                .to_str()
                .ok_or("Unsupported filename encoding")?
                .replace('\\', "/");
            if name.chars().any(|c| c.is_control() || matches!(c, '"')) {
                return Err(format!("Unsupported RTL path: {name}"));
            }
            let staged = work.path().join(&rel);
            fs::create_dir_all(staged.parent().unwrap()).map_err(|e| e.to_string())?;
            fs::copy(&path, &staged).map_err(|e| e.to_string())?;
            let parent = name.rsplit_once('/').unwrap().0.to_owned();
            includes.insert(parent);
            if matches!(extension(&path).as_str(), "v" | "sv") {
                sources.push((name, extension(&path) == "sv"));
            }
        }
        if sources.is_empty() {
            return Err("No .v or .sv source files in this folder.".into());
        }
        let mut flags = String::from("-Isrc");
        for (index, parent) in includes.iter().enumerate() {
            // Use whitespace-free include switches even when source folders contain spaces.
            if parent
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"/_-.".contains(&c))
            {
                if parent != "src" {
                    flags.push_str(&format!(" -I{parent}"));
                }
                continue;
            }
            let alias = format!("include_{index}");
            let base = work.path().join(parent);
            let dest = work.path().join(&alias);
            fs::create_dir(&dest).map_err(|e| e.to_string())?;
            for file in fs::read_dir(base).map_err(|e| e.to_string())? {
                let file = file.map_err(|e| e.to_string())?;
                if file.file_type().map_err(|e| e.to_string())?.is_file() {
                    fs::hard_link(file.path(), dest.join(file.file_name()))
                        .or_else(|_| fs::copy(file.path(), dest.join(file.file_name())).map(|_| ()))
                        .map_err(|e| e.to_string())?;
                }
            }
            flags.push_str(&format!(" -I{alias}"));
        }
        let mut script = String::new();
        for (name, sv) in sources {
            script.push_str(&format!(
                "read_verilog {} {flags} \"{name}\"\n",
                if sv { "-sv" } else { "" }
            ));
        }
        script.push_str("hierarchy -check\nproc\ndelete t:$print\nmemory\nopt\ncheck -assert\nwrite_json design.json\n");
        Self::elaborate(&work, script)
    }
    #[cfg(test)]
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
        Self::elaborate(&work, script)
    }
    fn elaborate(work: &tempfile::TempDir, script: String) -> Result<Self, String> {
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
