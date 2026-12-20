use super::Netlist;
use std::{ffi::OsString, process::Command};

pub(super) fn oom(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "out of memory",
        "out-of-memory",
        "bad_alloc",
        "cannot allocate memory",
        "memory allocation failed",
        "failed to allocate memory",
        "memory exhausted",
        "unable to grow memory",
        "memoryerror",
        "insufficient memory",
        "paging file is too small",
    ]
    .iter()
    .any(|s| lower.contains(s))
}
fn command(exe: &OsString) -> Command {
    let mut cmd = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd
}
fn probe(exe: &OsString, slang: bool) -> Option<bool> {
    thread_local! { static LAST:std::cell::RefCell<Option<(OsString,bool,bool)>>=const{std::cell::RefCell::new(None)};}
    if let Some((_, _, plugin)) = LAST
        .with(|c| c.borrow().clone())
        .filter(|(path, mode, _)| path == exe && *mode == slang)
    {
        return Some(plugin);
    }
    let plugin = detect(exe, slang)?;
    LAST.with(|c| *c.borrow_mut() = Some((exe.clone(), slang, plugin)));
    Some(plugin)
}
fn detect(exe: &OsString, slang: bool) -> Option<bool> {
    let version = command(exe).arg("-V").output().ok()?;
    if !version.status.success() {
        return None;
    }
    super::progress::info(
        "YOSYS",
        format!(
            "{:?} · {}",
            exe,
            String::from_utf8_lossy(&version.stdout).trim()
        ),
    );
    if !slang {
        return Some(false);
    }
    for plugin in [false, true] {
        let mut cmd = command(exe);
        if plugin {
            cmd.args(["-m", "slang"]);
        }
        let out = cmd.args(["-Q", "-p", "help read_slang"]).output().ok()?;
        if out.status.success() && String::from_utf8_lossy(&out.stdout).contains("keep-hierarchy") {
            return Some(plugin);
        }
    }
    None
}

pub(super) fn elaborate(work: &tempfile::TempDir, script: &str) -> Result<Netlist, String> {
    run(work.path(), script)
}
pub(super) fn run(dir: &std::path::Path, script: &str) -> Result<Netlist, String> {
    let warnings = export(dir, script)?;
    for warning in &warnings {
        super::progress::warn("YOSYS", warning);
    }
    if script.lines().any(|line| line == "tee -o checks.log check") {
        check_export(dir)?;
    }
    super::progress::stage("Reading optimized hierarchy")?;
    let mut netlist = Netlist::read(&dir.join("design.json"))?;
    netlist.warnings.extend(warnings);
    Ok(netlist)
}

// Each reset-separated design has its own check report. A failed check
// does not invalidate exports for other jobs in a successful process.
pub(super) fn check_export(dir: &std::path::Path) -> Result<(), String> {
    let log = std::fs::read_to_string(dir.join("checks.log")).map_err(|e| e.to_string())?;
    for line in log.lines().filter(|s| s.starts_with("Warning:")) {
        if !line.ends_with("is used but has no driver.") {
            return Err(format!("RTL check failed: {line}"));
        }
    }
    Ok(())
}

// Partition restoration reads design.json once the parent ports are known.
pub(super) fn export(dir: &std::path::Path, script: &str) -> Result<Vec<String>, String> {
    std::fs::write(dir.join("import.ys"), script).map_err(|e| e.to_string())?;
    let pinned = crate::app_paths::tool_override("YOSYS");
    let explicit = pinned.is_some();
    let programs = if let Some(exe) = pinned {
        vec![exe]
    } else {
        let mut programs = vec![];
        if let Some(exe) = crate::app_paths::tool("yosys/bin/yosys.exe") {
            programs.push(exe.into_os_string());
        }
        if let Some(root) = crate::app_paths::tool("yosys/native-path.txt") {
            if let Ok(path) = std::fs::read_to_string(root) {
                let path = std::path::Path::new(path.trim_start_matches('\u{feff}').trim());
                if path.is_absolute() && path.is_file() {
                    programs.push(path.as_os_str().to_owned());
                }
            }
        }
        if let Some(path) = std::env::var_os("PATH") {
            for bin in std::env::split_paths(&path).filter(|p| p.is_absolute()) {
                let file = bin.join(format!("yosys{}", std::env::consts::EXE_SUFFIX));
                if file.is_file() {
                    programs.push(file.into_os_string());
                }
            }
        }
        if let Some(exe) = crate::app_paths::tool("slang/Scripts/yowasp-yosys.exe") {
            programs.push(exe.into_os_string());
        }
        if let Some(exe) = crate::app_paths::tool("yosys/Scripts/yowasp-yosys.exe") {
            programs.push(exe.into_os_string());
        }
        programs.push("yowasp-yosys".into());
        programs
    };
    let mut exhausted = None;
    let mut seen = std::collections::BTreeSet::new();
    for exe in programs {
        if !seen.insert(exe.clone()) {
            continue;
        }
        let wasm = exe.to_string_lossy().to_lowercase().contains("yowasp");
        #[cfg(windows)]
        if !explicit && !wasm && !native64(std::path::Path::new(&exe)) {
            continue;
        }
        if wasm && exhausted.is_some() {
            break;
        }
        let Some(plugin) = probe(&exe, script.contains("read_slang")) else {
            if explicit {
                return Err(format!(
                    "Yosys {:?} is unavailable or lacks compatible read_slang support",
                    exe
                ));
            }
            continue;
        };
        let mut cmd = command(&exe);
        if plugin {
            cmd.args(["-m", "slang"]);
        }
        super::progress::info(
            "YOSYS",
            format!("Running {:?} · slang plugin={plugin}", exe),
        );
        super::progress::advance(super::progress::YOSYS, 0.);
        super::progress::stage("Analyzing digital logic · Yosys")?;
        match super::progress::output(cmd.current_dir(dir).args(["-Q", "-q", "-s", "import.ys"])) {
            Ok(out) if out.status.success() => {
                let mut warnings = vec![];
                let stderr = String::from_utf8_lossy(&out.stderr);
                warnings.extend(
                    stderr
                        .lines()
                        .filter(|s| s.contains("Warning:"))
                        .map(str::to_owned),
                );
                return Ok(warnings);
            }
            Ok(out) => {
                let mut error = String::from_utf8_lossy(&out.stderr).trim().to_owned();
                if oom(&error)
                    || oom(&String::from_utf8_lossy(&out.stdout))
                    || matches!(
                        out.status.code().map(|v| v as u32),
                        Some(0xc0000017 | 0xc000012d)
                    )
                {
                    let msg=format!("Yosys out of memory ({exe:?}). No RTL isolation applied. Check available memory or configure 64-bit BEYONDRTL_YOSYS. {}",error.chars().take(400).collect::<String>());
                    super::progress::warn("YOSYS", &msg);
                    exhausted = Some(msg);
                    continue;
                }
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
    Err(exhausted.unwrap_or_else(|| {
        "Verilog import requires compatible Yosys with read_slang on PATH or BEYONDRTL_YOSYS."
            .into()
    }))
}

#[cfg(windows)]
fn native64(path: &std::path::Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    fn machine(path: &std::path::Path) -> std::io::Result<u16> {
        let mut f = std::fs::File::open(path)?;
        let mut buf = [0; 6];
        f.seek(SeekFrom::Start(60))?;
        f.read_exact(&mut buf[..4])?;
        f.seek(SeekFrom::Start(
            u32::from_le_bytes(buf[..4].try_into().unwrap()) as u64,
        ))?;
        f.read_exact(&mut buf)?;
        Ok(if &buf[..4] == b"PE\0\0" {
            u16::from_le_bytes([buf[4], buf[5]])
        } else {
            0
        })
    }
    matches!(machine(path), Ok(0x8664 | 0xaa64))
}

#[test]
fn distinguish_memory_failures() {
    for line in [
        "ERROR: /unit0.sv: out of memory",
        "std::bad_alloc",
        "Cannot allocate memory",
        "Memory allocation failed",
    ] {
        assert!(oom(line));
    }
    assert!(!oom("unit0.sv:12: error: missing memory address"));
}
