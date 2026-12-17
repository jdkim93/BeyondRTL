use std::{
    fs,
    io::{self, Write},
    path::Path,
};
// Only these exact project-relative paths are managed by BeyondRTL.
const FILES: [(&str, &str); 6] = [
    (
        "instructions/beyondrtl-cli.instructions.md",
        include_str!("project_guides/beyondrtl-cli.instructions.md"),
    ),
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
    fs::create_dir_all(dir.join("instructions")).map_err(|e| e.to_string())?;
    let old_cli = dir
        .join("instructions/siliconworks-cli.instructions.md")
        .is_file();
    let old_data = crate::project_files::data_dir(root).ends_with("siliconworks");
    for (name, body) in FILES {
        let mut name = name.to_owned();
        let mut body = body.to_owned();
        if old_cli {
            name = name.replace("beyondrtl-cli.", "siliconworks-cli.");
            body = body.replace("beyondrtl-cli.", "siliconworks-cli.");
        }
        if old_data {
            body = body.replace("beyondrtl/", "siliconworks/");
        }
        let path = dir.join(name);
        refresh(&path, body.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

fn refresh(path: &Path, body: &[u8]) -> io::Result<()> {
    match fs::read(path) {
        Ok(current) if current == body => return Ok(()),
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    file.write_all(body)?;
    file.persist(path).map_err(|e| e.error)?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refreshes_managed_guides_and_preserves_custom_files() {
        let root = tempfile::tempdir().unwrap();
        ensure(root.path()).unwrap();
        let dir = root.path().join(".github");
        for (name, _) in FILES {
            fs::write(dir.join(name), "outdated").unwrap();
        }
        fs::remove_file(dir.join(FILES[0].0)).unwrap();
        let custom = [
            "instructions/rtl-coding-style.instructions.md",
            "workflows/rtl.instructions.md",
            "README.md",
        ];
        for name in custom {
            let file = dir.join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, b"custom\r\n").unwrap();
        }
        ensure(root.path()).unwrap();
        ensure(root.path()).unwrap();
        for (name, body) in FILES {
            assert_eq!(
                std::fs::read_to_string(root.path().join(".github").join(name)).unwrap(),
                body
            );
        }
        for name in custom {
            assert_eq!(fs::read(dir.join(name)).unwrap(), b"custom\r\n");
        }
    }
}
