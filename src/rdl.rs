use crate::model::Id;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Kind {
    Register,
    Field,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub path: String,
    pub kind: Kind,
    pub address: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub msb: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lsb: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset: Option<String>,
}
impl Item {
    pub fn label(&self) -> String {
        format!(
            "{}.{}",
            if self.kind == Kind::Register {
                "regs"
            } else {
                "fields"
            },
            self.path
        )
    }
    pub fn detail(&self) -> String {
        let mut text = format!("0x{:X}", self.address);
        if let (Some(msb), Some(lsb)) = (self.msb, self.lsb) {
            text += &format!(" · [{msb}:{lsb}]");
        }
        if let Some(width) = self.width {
            text += &format!(" · {width} bits");
        }
        if let Some(access) = &self.access {
            text += &format!(" · SW {access}");
        }
        text
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub file: PathBuf,
    pub items: BTreeMap<Id, Item>,
}
#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Catalog {
    pub sources: Vec<Source>,
    last_id: Id,
}
impl Catalog {
    pub fn validate(&self) -> Result<(), String> {
        let mut ids = BTreeSet::new();
        let mut files = BTreeSet::new();
        for source in &self.sources {
            if !files.insert(&source.file) {
                return Err("Duplicate RDL source".into());
            }
            for &id in source.items.keys() {
                if id == 0 || id > self.last_id || !ids.insert(id) {
                    return Err("Invalid RDL reference ID".into());
                }
            }
        }
        Ok(())
    }
    pub fn empty(&self) -> bool {
        self.sources.is_empty()
    }
    pub fn lookup(&self, id: Id) -> Option<(&Source, &Item)> {
        self.sources
            .iter()
            .find_map(|s| s.items.get(&id).map(|item| (s, item)))
    }
    pub fn update(&mut self, file: PathBuf, rows: Vec<Item>) -> Result<(), String> {
        let old = self.sources.iter().position(|s| s.file == file);
        let ids: BTreeMap<_, _> = old
            .into_iter()
            .flat_map(|i| &self.sources[i].items)
            .map(|(id, v)| ((v.kind, v.path.clone()), *id))
            .collect();
        let mut last = self.last_id;
        let mut seen = BTreeSet::new();
        let mut items = BTreeMap::new();
        for row in rows {
            let key = (row.kind, row.path.clone());
            if !seen.insert(key.clone()) {
                return Err(format!("Duplicate RDL path: {}", row.path));
            }
            let id = match ids.get(&key) {
                Some(id) => *id,
                None => {
                    last = last.checked_add(1).ok_or("RDL reference IDs exhausted")?;
                    last
                }
            };
            items.insert(id, row);
        }
        let source = Source { file, items };
        if let Some(i) = old {
            self.sources[i] = source
        } else {
            self.sources.push(source)
        }
        self.last_id = last;
        Ok(())
    }
}
// Project-local sources remain usable when the entire folder moves. External
// files on the same drive are recorded relative to the project as well.
pub fn source_path(root: &Path, file: &Path) -> PathBuf {
    let mut a = root.components().peekable();
    let mut b = file.components().peekable();
    let mut shared = false;
    while a.peek().is_some() && a.peek() == b.peek() {
        a.next();
        b.next();
        shared = true;
    }
    if !shared {
        return file.to_owned();
    }
    let mut rel = PathBuf::new();
    for _ in a {
        rel.push("..")
    }
    for c in b {
        rel.push(c.as_os_str())
    }
    rel
}
pub fn read(file: &Path) -> Result<Vec<Item>, String> {
    let mut programs = Vec::new();
    if let Some(exe) = std::env::var_os("SILICONWORKS_RDL_PYTHON") {
        programs.push(PathBuf::from(exe));
    } else {
        if let Some(base) = std::env::var_os("LOCALAPPDATA") {
            let exe = PathBuf::from(base).join("SiliconWorks/tools/rdl/Scripts/python.exe");
            if exe.is_file() {
                programs.push(exe);
            }
        }
        programs.push(PathBuf::from("python"));
        programs.push(PathBuf::from("python3"));
    }
    let mut reason = String::new();
    for exe in programs {
        let mut cmd = Command::new(exe);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        match cmd
            .args(["-I", "-X", "utf8", "-c", include_str!("rdl_extract.py")])
            .arg(file)
            .output()
        {
            Ok(out) if out.status.success() => {
                return serde_json::from_slice(&out.stdout)
                    .map_err(|e| format!("Invalid RDL compiler output: {e}"))
            }
            Ok(out) => {
                reason = String::from_utf8_lossy(&out.stderr).trim().to_owned();
                if !reason.is_empty() && !reason.contains("No module named 'systemrdl'") {
                    return Err(reason);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    Err(format!("RDL import requires Python with systemrdl-compiler. Set SILICONWORKS_RDL_PYTHON to its Python executable. {reason}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires systemrdl-compiler"]
    fn compiler_catalog_reimport_and_offline_notes() {
        use crate::{
            model::{Kind as Block, Project},
            notes::{self, Target},
        };
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("fctrl.rdl");
        std::fs::write(
            &path,
            "addrmap fctrl { reg { field { sw=rw; hw=r; } enable[0:0]; } ctrl @ 0x10; };",
        )
        .unwrap();
        let mut p = Project::empty();
        let owner = p.place(Block::Module, [0., 0.]);
        let file = source_path(temp.path(), &path);
        let rows = read(&path).unwrap();
        assert_eq!(rows.len(), 2);
        p.rdl.update(file.clone(), rows.clone()).unwrap();
        let field = *p.rdl.sources[0]
            .items
            .iter()
            .find(|(_, v)| v.kind == Kind::Field)
            .unwrap()
            .0;
        let target = Target::Rdl(field);
        assert_eq!(
            notes::resolve(&p, owner, target).unwrap().label,
            "fields.fctrl.ctrl.enable"
        );
        assert_eq!(p.rdl.lookup(field).unwrap().1.address, 16);
        p.rdl.update(file.clone(), rows.clone()).unwrap();
        assert!(p.rdl.lookup(field).is_some());
        p.notes.entry(owner).or_default().checks.push(
            vec![notes::Part::Reference {
                target,
                label: "fields.fctrl.ctrl.enable".into(),
            }]
            .into(),
        );
        p.save(temp.path()).unwrap();
        std::fs::remove_file(path).unwrap();
        let mut p = Project::load(temp.path()).unwrap();
        assert!(notes::symbols(&p, owner).iter().any(|s| s.target == target));
        p.rdl
            .update(
                file,
                rows.into_iter()
                    .filter(|r| r.kind == Kind::Register)
                    .collect(),
            )
            .unwrap();
        assert!(notes::resolve(&p, owner, target).is_none());
        assert_eq!(
            notes::render(&p.notes[&owner].checks[0].body, &notes::symbols(&p, owner)),
            "fields.fctrl.ctrl.enable"
        );
    }
}
