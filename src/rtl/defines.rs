//! Resolve the file and process overrides once, before discovering top modules.
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};

pub const TEMPLATE: &str = "// BeyondRTL RTL import. One option per line. Paths are relative to this file.\n// +define+SYNTHESIS\n// +define+CHIP_REV=2\n// +incdir+../rtl/include\n";

pub fn default_file(top: &Path, project: Option<&Path>) -> Option<PathBuf> {
    let root = project.or_else(|| {
        top.ancestors().skip(1).find(|root| {
            ["beyondrtl", "siliconworks"].iter().any(|dir| {
                let dir = root.join(dir);
                dir.join("project.json").is_file() || dir.join("defines.f").is_file()
            })
        })
    })?;
    let dir = crate::project_files::data_dir(root);
    let file = dir.join("defines.f");
    if file.is_file() {
        return Some(file);
    }
    if dir.join("project.json").is_file() && dir != root {
        return None;
    }
    ["beyondrtl", "siliconworks"]
        .iter()
        .map(|d| root.join(d).join("defines.f"))
        .find(|p| p.is_file())
}

#[derive(Debug, Default)]
pub struct Settings {
    pub defines: Vec<String>,
    pub includes: Vec<PathBuf>,
}

fn define(map: &mut BTreeMap<String, String>, spec: &str) -> Result<(), String> {
    let (name, value) = spec.split_once('=').unwrap_or((spec, "1"));
    if name.is_empty()
        || name.as_bytes()[0].is_ascii_digit()
        || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        || value.contains(['\r', '\n', '\0'])
    {
        return Err(format!(
            "Invalid RTL define '{spec}'. Use NAME or NAME=value."
        ));
    }
    map.insert(name.into(), value.into());
    Ok(())
}

impl Settings {
    pub fn load(file: Option<&Path>, overrides: &[String]) -> Result<Self, String> {
        let mut map = BTreeMap::new();
        let mut includes = Vec::new();
        if let Some(path) = file {
            let path = std::path::absolute(path).map_err(|e| e.to_string())?;
            let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            for (i, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
                let line = line.trim();
                if line.is_empty() || line.starts_with("//") || line.starts_with('#') {
                    continue;
                }
                let at = format!("{}:{}", path.display(), i + 1);
                if let Some(spec) = line.strip_prefix("+define+") {
                    define(&mut map, spec.trim()).map_err(|e| format!("{at}: {e}"))?;
                } else if let Some(dir) = line.strip_prefix("+incdir+") {
                    let dir = dir.trim().trim_matches('"');
                    let dirpath = path.parent().ok_or("Missing defines folder")?.join(dir);
                    if dir.is_empty() || !dirpath.is_dir() {
                        return Err(format!("{at}: Include directory not found: {dir}"));
                    }
                    if !includes.contains(&dirpath) {
                        includes.push(dirpath);
                    }
                } else {
                    return Err(format!(
                        "{at}: Expected +define+NAME[=value] or +incdir+directory"
                    ));
                }
            }
        }
        for spec in overrides {
            define(&mut map, spec)?;
        }
        Ok(Self {
            defines: map.into_iter().map(|(k, v)| format!("{k}={v}")).collect(),
            includes,
        })
    }
}

pub fn launch_args(args: &[OsString]) -> Result<(Option<PathBuf>, Vec<String>), String> {
    let mut folder = None;
    let mut overrides = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--open-project" {
            folder = Some(PathBuf::from(
                args.next().ok_or("--open-project requires a directory")?,
            ));
        } else if arg == "--define" {
            let value = args
                .next()
                .and_then(|v| v.to_str())
                .ok_or("--define requires NAME or NAME=value")?;
            overrides.push(value.to_owned());
        }
    }
    Settings::load(None, &overrides)?;
    Ok((folder, overrides))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn launch_overrides_are_scoped_and_file_errors_have_locations() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.f");
        fs::write(
            &file,
            "\u{feff}// defaults\n+define+REV=1\n+define+FEATURE\n",
        )
        .unwrap();
        let args = [
            "--define",
            "REV=2",
            "--open-project",
            "my project",
            "--define",
            "SYNTHESIS=0",
        ]
        .map(OsString::from);
        let (project, overrides) = launch_args(&args).unwrap();
        assert_eq!(project.unwrap(), Path::new("my project"));
        assert_eq!(
            Settings::load(Some(&file), &overrides).unwrap().defines,
            ["FEATURE=1", "REV=2", "SYNTHESIS=0"]
        );
        assert_eq!(
            Settings::load(Some(&file), &[]).unwrap().defines,
            ["FEATURE=1", "REV=1"]
        );
        assert!(Settings::load(None, &[]).unwrap().defines.is_empty());
        assert!(launch_args(&["--define".into()]).is_err());
        fs::write(&file, "// line 1\n+define+1bad").unwrap();
        assert!(Settings::load(Some(&file), &[])
            .unwrap_err()
            .contains("config.f:2"));
        fs::write(&file, "+incdir+missing").unwrap();
        assert!(Settings::load(Some(&file), &[]).is_err());
    }
}
