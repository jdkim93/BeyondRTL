//! Stage sources without compiling unrelated compilation units. The elaborator
//! decides which instance types are active after parameter and generate expansion.
use super::{yosys::elaborate, Netlist};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
};

pub struct TopImport {
    slang: Option<super::slang::Slang>,
    work: tempfile::TempDir,
    root: PathBuf,
    files: Vec<PathBuf>,
    top: PathBuf,
    pub choices: Vec<String>,
}

fn source(path: &Path) -> bool {
    matches!(extension(path).as_str(), "v" | "sv")
}

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

#[derive(Default)]
struct Discovery {
    folders: usize,
    rtl: usize,
}
impl Discovery {
    fn report(&self, dir: &Path) -> Result<(), String> {
        super::progress::stage(format!(
            "{} folders · {} RTL files found\n{}",
            self.folders, self.rtl, dir.display()
        ))
    }

    fn collect(&mut self, dir: &Path, files: &mut Vec<PathBuf>) -> Result<(), String> {
        self.folders += 1;
        self.report(dir)?;
        for entry in fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
            let entry = entry.map_err(|e| e.to_string())?;
            let ty = entry.file_type().map_err(|e| e.to_string())?;
            if ty.is_dir() && !entry.file_name().to_string_lossy().starts_with('.') {
                self.collect(&entry.path(), files)?;
                self.report(dir)?;
            } else if ty.is_file() {
                let path = entry.path();
                if matches!(extension(&path).as_str(), "sv" | "v" | "vh" | "svh") {
                    self.rtl += 1;
                }
                files.push(path);
                if files.len() % 16 == 0 {
                    self.report(dir)?;
                }
            }
        }
        self.report(dir)
    }
}

fn script_path(path: &Path) -> Result<String, String> {
    let s = path
        .to_str()
        .ok_or("Unsupported filename encoding")?
        .replace('\\', "/");
    if s.contains('"') || s.chars().any(char::is_control) {
        return Err(format!("Unsupported RTL path: {s}"));
    }
    Ok(s)
}

// This index only finds candidate files. No instance, macro or generate
// decision is made by the index; Yosys elaborates every selected definition.
fn declarations(bytes: &[u8]) -> Vec<String> {
    let mut modules = Vec::new();
    let mut expect_name = false;
    let mut i = 0;
    while i < bytes.len() {
        let tail = &bytes[i..];
        if tail.starts_with(b"//") {
            i += tail.iter().position(|c| *c == b'\n').unwrap_or(tail.len());
        } else if tail.starts_with(b"/*") {
            i += tail
                .windows(2)
                .skip(1)
                .position(|p| p == b"*/")
                .map_or(tail.len(), |n| n + 3);
        } else if bytes[i] == b'"' {
            i += 1;
            while i < bytes.len() {
                let c = bytes[i];
                i += 1;
                if c == b'"' {
                    break;
                }
                if c == b'\\' && i < bytes.len() {
                    i += 1;
                }
            }
        } else if bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'$') {
            let end = tail
                .iter()
                .position(|c| !c.is_ascii_alphanumeric() && !matches!(c, b'_' | b'$'))
                .unwrap_or(tail.len());
            let token = &tail[..end];
            if expect_name && !matches!(token, b"automatic" | b"static") {
                modules.push(String::from_utf8_lossy(token).into_owned());
                expect_name = false;
            } else if matches!(token, b"module" | b"macromodule") {
                expect_name = true;
            }
            i += end;
        } else {
            i += 1;
        }
    }
    modules
}

impl TopImport {
    pub fn open(path: &Path) -> Result<Self, String> {
        let file = super::defines::default_file(path, None);
        Self::configured(path, super::defines::Settings::load(file.as_deref(), &[])?)
    }
    pub fn configured(path: &Path, settings: super::defines::Settings) -> Result<Self, String> {
        let absolute = std::path::absolute(path).map_err(|e| e.to_string())?;
        let path = absolute.as_path();
        let root = path.parent().ok_or("Missing RTL folder")?.to_path_buf();
        let work = tempfile::tempdir().map_err(|e| e.to_string())?;
        let mut files = Vec::new();
        super::progress::stage("Scanning RTL folder")?;
        let mut scan = Discovery::default();
        scan.collect(&root, &mut files)?;
        let mut entry = Self {
            slang: super::slang::Slang::installed(),
            top: path.to_owned(),
            root,
            work,
            files,
            choices: Vec::new(),
        };
        if let Some(engine) = &entry.slang {
            entry.choices = engine.open(&entry.work, path, &entry.files, &settings)?;
            return Ok(entry);
        }
        if !settings.defines.is_empty() || !settings.includes.is_empty() {
            return Err("RTL defines and include directories require the Slang runtime.".into());
        }
        let command = entry.read_command(path)?;
        let netlist = entry.run(&format!("{command}write_json design.json\n"))?;
        let prefix = format!("{}:", entry.staged_name(path)?);
        for (key, module) in netlist.modules {
            if module
                .attributes
                .get("src")
                .and_then(|v| v.as_str())
                .is_some_and(|s| s.starts_with(&prefix))
            {
                if let Some(name) = key.strip_prefix("$abstract\\") {
                    entry.choices.push(name.to_owned());
                }
            }
        }
        if entry.choices.is_empty() {
            return Err(format!("No active module declared in {}", path.display()));
        }
        Ok(entry)
    }
    fn staged_name(&self, path: &Path) -> Result<String, String> {
        script_path(
            &Path::new("src").join(path.strip_prefix(&self.root).map_err(|e| e.to_string())?),
        )
    }
    fn stage(&self, path: &Path) -> Result<String, String> {
        let name = self.staged_name(path)?;
        let dest = self.work.path().join(&name);
        if !dest.exists() {
            fs::create_dir_all(dest.parent().unwrap())
                .and_then(|_| fs::copy(path, &dest))
                .map_err(|e| format!("{}: {e}", path.display()))?;
        }
        Ok(name)
    }
    fn read_command(&self, path: &Path) -> Result<String, String> {
        let name = self.stage(path)?;
        let mode = if extension(path) == "sv" { "-sv" } else { "" };
        Ok(format!(
            "read_verilog -nosynthesis -defer {mode} -Iinc \"{name}\"\n"
        ))
    }
    fn run(&self, script: &str) -> Result<Netlist, String> {
        loop {
            let err = match elaborate(&self.work, script) {
                Ok(n) => return Ok(n),
                Err(e) => e,
            };
            let Some(header) = err
                .split("Can't open include file `")
                .nth(1)
                .and_then(|s| s.split_once('\''))
                .map(|p| p.0)
            else {
                return Err(err);
            };
            let rel = Path::new(header);
            // Yosys omits the includer's name from this diagnostic. Mirror
            // local candidates in their original directories, then let its
            // preprocessor pick relative to the actual including file.
            let mut staged_local = false;
            let root = self.root.canonicalize().map_err(|e| e.to_string())?;
            if !rel.is_absolute() {
                for owner in &self.files {
                    let relative = owner.strip_prefix(&self.root).unwrap();
                    if !self.work.path().join("src").join(relative).is_file() {
                        continue;
                    }
                    let Some(file) = owner.parent().and_then(|d| d.join(rel).canonicalize().ok())
                    else {
                        continue;
                    };
                    let Ok(relative) = file.strip_prefix(&root) else {
                        continue;
                    };
                    if file.is_file() && !self.work.path().join("src").join(relative).exists() {
                        self.stage(&self.root.join(relative))?;
                        staged_local = true;
                    }
                }
            }
            if staged_local {
                continue;
            }
            if !rel
                .components()
                .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
            {
                return Err(err);
            }
            let matches: Vec<_> = self.files.iter().filter(|p| p.ends_with(rel)).collect();
            let [file] = matches.as_slice() else {
                return Err(format!(
                    "{err}\nHeader candidates for {header}: {matches:?}"
                ));
            };
            let name = self.stage(file)?;
            let alias = self.work.path().join("inc").join(rel);
            if alias.exists() {
                return Err(err);
            }
            fs::create_dir_all(alias.parent().unwrap())
                .and_then(|_| fs::write(alias, format!("`include \"{name}\"\n")))
                .map_err(|e| e.to_string())?;
        }
    }
    pub fn design(self, name: &str) -> Result<(crate::model::Project, Vec<String>), String> {
        let netlist = self.compile(name)?;
        let mut messages = netlist.warnings.clone();
        let project = netlist.outline(name, &mut messages)?;
        let limits = crate::trace_settings::Limits::load();
        let mut reported = BTreeSet::new();
        for sheet in std::iter::once(&project).chain(project.modules.values()) {
            for inst in sheet.instances.values() {
                let def = &sheet.definitions[&inst.definition];
                if let Some(ty) = def.rtl_type.as_deref() {
                    if def.kind == crate::model::Kind::Module
                        && !project.modules.contains_key(ty)
                        && !ty.starts_with("SIW_analog_")
                        && !def.trace_blocked
                        && limits.stop(def)
                        && reported.insert(ty)
                    {
                        messages.push(format!("Black box {ty}: internal Trace disabled by port limits (View → Tool settings)"));
                    }
                }
                for q in &def.ports {
                    if let Some(reason) = q.rtl_gap.as_ref().filter(|_| !q.output) {
                        messages.push(format!(
                            "{}.{}.{} · {reason} (no driver)",
                            sheet.name, inst.name, q.name
                        ));
                    }
                }
            }
        }
        for message in &messages[netlist.warnings.len()..] {
            super::progress::warn("RTL", message);
        }
        Ok((project, messages))
    }
    pub fn compile(self, name: &str) -> Result<Netlist, String> {
        if !self.choices.iter().any(|n| n == name)
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_$".contains(&c))
        {
            return Err(format!("Unsupported top module name: {name}"));
        }
        super::progress::stage(format!(
            "Resolving {name} · Slang hierarchy and dependencies"
        ))?;
        if let Some(engine) = &self.slang {
            return engine.compile(&self.work, name);
        }
        let mut reads = self.read_command(&self.top)?;
        let mut loaded = BTreeSet::from([self.top.clone()]);
        let mut index: BTreeMap<String, BTreeSet<PathBuf>> = BTreeMap::new();
        let mut indexed = false;
        loop {
            let script = format!("{reads}hierarchy -check -top {name}\nproc\ndelete t:$print\nmemory\nopt\ntee -o checks.log check\nwrite_json design.json\n");
            let err = match self.run(&script) {
                Ok(mut n) => {
                    n.warnings.insert(
                        0,
                        "Slang runtime not installed. Legacy Verilog import only.".into(),
                    );
                    return Ok(n);
                }
                Err(e) => e,
            };
            let Some(missing) = err
                .lines()
                .find(|l| l.contains("is not part of the design"))
                .and_then(|l| l.split("Module `\\").nth(1))
                .and_then(|s| s.split_once('\''))
                .map(|s| s.0)
            else {
                return Err(err);
            };
            if !indexed {
                for file in self.files.iter().filter(|p| source(p)) {
                    if let Ok(bytes) = fs::read(file) {
                        for decl in declarations(&bytes) {
                            index.entry(decl).or_default().insert(file.clone());
                        }
                    }
                }
                indexed = true;
            }
            let Some(paths) = index.get(missing) else {
                return Err(err);
            };
            if paths.len() != 1 {
                return Err(format!("Ambiguous module {missing}: {paths:?}"));
            }
            let file = paths.first().unwrap();
            if !loaded.insert(file.clone()) {
                return Err(err);
            }
            reads.push_str(&self.read_command(file)?);
        }
    }
}

#[test]
fn source_discovery_counts_folders_and_only_hdl_files() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    for name in ["top.v", "sub/lib.SV", "sub/defs.vh", "note.txt"] {
        std::fs::write(dir.path().join(name), "").unwrap();
    }
    let root = dir.path().to_owned();
    let j = super::progress::Job::spawn(move || {
        let mut files = Vec::new();
        Discovery::default().collect(&root, &mut files)?;
        Ok(files.len())
    });
    while !j.is_finished() {
        std::thread::yield_now();
    }
    assert!(
        j.status().starts_with("2 folders · 3 RTL files found"),
        "{}",
        j.status()
    );
    assert_eq!(j.join().unwrap().unwrap(), 4);
}
