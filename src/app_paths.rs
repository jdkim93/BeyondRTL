//! New installations take priority. Existing tools and preferences stay in place.
use std::{
    env,
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
};

pub fn tool_override(suffix: &str) -> Option<OsString> {
    env::var_os(format!("BEYONDRTL_{suffix}"))
        .or_else(|| env::var_os(format!("SILICONWORKS_{suffix}")))
}
pub fn tool(relative: &str) -> Option<PathBuf> {
    let base = PathBuf::from(env::var_os("LOCALAPPDATA")?);
    ["BeyondRTL", "SiliconWorks"]
        .into_iter()
        .map(|dir| base.join(dir).join("tools").join(relative))
        .find(|p| p.is_file())
}
pub fn read_setting(path: &Path) -> io::Result<Vec<u8>> {
    match fs::read(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let Some(parent) = path.parent().filter(|p| p.ends_with("BeyondRTL")) else {
                return Err(e);
            };
            fs::read(
                parent
                    .with_file_name("SiliconWorks")
                    .join(path.file_name().unwrap()),
            )
        }
        result => result,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preferences_fall_back_per_file_until_saved() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("SiliconWorks");
        let new = dir.path().join("BeyondRTL");
        fs::create_dir(&old).unwrap();
        fs::create_dir(&new).unwrap();
        fs::write(old.join("recent-projects.json"), b"old").unwrap();
        let path = new.join("recent-projects.json");
        assert_eq!(read_setting(&path).unwrap(), b"old");
        fs::write(&path, b"new").unwrap();
        assert_eq!(read_setting(&path).unwrap(), b"new");
    }
}
