use std::{io::Write, path::Path};
const FILES: [(&str, &str); 5] = [
    (
        "instructions/rdl-golden.instructions.md",
        include_str!("../.github/instructions/rdl-golden.instructions.md"),
    ),
    (
        "copilot-instructions.md",
        include_str!("project_guides/copilot-instructions.md"),
    ),
    (
        "instructions/design-data.instructions.md",
        include_str!("project_guides/design-data.instructions.md"),
    ),
    (
        "instructions/rtl.instructions.md",
        include_str!("project_guides/rtl.instructions.md"),
    ),
    (
        "instructions/rdl.instructions.md",
        include_str!("project_guides/rdl.instructions.md"),
    ),
];
pub fn ensure(root: &Path) -> Result<(), String> {
    let dir = root.join(".github");
    std::fs::create_dir_all(dir.join("instructions")).map_err(|e| e.to_string())?;
    for (name, body) in FILES {
        let path = dir.join(name);
        if path.is_file() {
            continue;
        }
        let mut file =
            tempfile::NamedTempFile::new_in(path.parent().unwrap()).map_err(|e| e.to_string())?;
        file.write_all(body.as_bytes()).map_err(|e| e.to_string())?;
        if let Err(e) = file.persist_noclobber(&path) {
            if !path.is_file() {
                return Err(format!("{}: {e}", path.display()));
            }
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn guides_are_created_once_and_preserve_user_rules() {
        let root = tempfile::tempdir().unwrap();
        ensure(root.path()).unwrap();
        for (name, body) in FILES {
            assert_eq!(
                std::fs::read_to_string(root.path().join(".github").join(name)).unwrap(),
                body
            );
        }
        let file = root.path().join(".github/instructions/rtl.instructions.md");
        std::fs::write(&file, "user rules").unwrap();
        ensure(root.path()).unwrap();
        assert_eq!(std::fs::read_to_string(file).unwrap(), "user rules");
    }
}
