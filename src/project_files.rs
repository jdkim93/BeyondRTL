//! Project roots are portable directories. Legacy flat projects continue to
//! save to the same location until the user explicitly saves a new copy.
use crate::model::Project;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};

pub fn data_dir(root: &Path) -> PathBuf {
    let managed = root.join("siliconworks");
    if managed.join("project.json").exists() || !root.join("project.json").exists() {
        managed
    } else {
        root.to_owned()
    }
}
pub fn load(root: &Path) -> Result<Project, String> {
    Project::load(&data_dir(root))
        .map_err(|e| format!("Could not open project {}: {e}", root.display()))
}
pub fn create(root: &Path, project: &Project) -> Result<Arc<[u8]>, String> {
    if data_dir(root).join("project.json").exists() {
        return Err("This folder already contains a SiliconWorks project.".into());
    }
    let bytes = project.snapshot_bytes()?;
    for name in ["rtl", "rdl", "siliconworks"] {
        fs::create_dir_all(root.join(name)).map_err(|e| format!("Could not create {name}: {e}"))?;
    }
    crate::project_guides::ensure(root)?;
    let file = root.join("siliconworks/defines.f");
    match fs::File::create_new(&file) {
        Ok(mut f) => {
            f.write_all(crate::rtl::defines::TEMPLATE.as_bytes())
                .map_err(|e| e.to_string())?;
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(format!("{}: {e}", file.display())),
    }
    let dir = root.join("siliconworks");
    let mut temp = tempfile::NamedTempFile::new_in(&dir).map_err(|e| e.to_string())?;
    temp.write_all(&bytes).map_err(|e| e.to_string())?;
    Project::persist_json(temp, &dir, true)?;
    Ok(bytes)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn new_and_legacy_roots_are_portable_and_never_replace_an_existing_project() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("fctrl");
        fs::create_dir_all(root.join("rtl")).unwrap();
        fs::write(root.join("rtl/fctrl.v"), "original").unwrap();
        let p = Project::example();
        let bytes = create(&root, &p).unwrap();
        assert_eq!(&*bytes, serde_json::to_vec_pretty(&p).unwrap());
        assert_eq!(
            &*bytes,
            fs::read(data_dir(&root).join("project.json")).unwrap()
        );
        assert!(root.join("rdl").is_dir() && root.join("siliconworks/project.json").is_file());
        assert!(create(&root, &Project::empty()).is_err());
        let moved = dir.path().join("moved");
        fs::rename(root, &moved).unwrap();
        assert!(load(&moved).unwrap() == p);
        assert_eq!(
            fs::read_to_string(moved.join("rtl/fctrl.v")).unwrap(),
            "original"
        );
        p.save(dir.path()).unwrap();
        assert_eq!(&*bytes, fs::read(dir.path().join("project.json")).unwrap());
        assert!(load(dir.path()).unwrap() == p);
    }
}
