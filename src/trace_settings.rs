//! User-local policy. Keep thresholds out of the design so a different
//! reviewer can change them without importing RTL again.
use crate::model::Definition;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, fs, io::Write, path::PathBuf};

#[derive(Clone, Copy, Serialize, Deserialize, Debug, PartialEq)]
pub struct Limits {
    pub inputs: u16,
    pub outputs: u16,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            inputs: 32,
            outputs: 32,
        }
    }
}
#[derive(Clone, Copy, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    #[serde(flatten)]
    pub limits: Limits,
    pub reopen_last: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            limits: Limits::default(),
            reopen_last: true,
        }
    }
}
impl Settings {
    fn path() -> Option<PathBuf> {
        crate::theme::CanvasTheme::settings_path().map(|p| p.with_file_name("trace-settings.json"))
    }
    pub fn load() -> Self {
        Self::path().map(|p| Self::read(&p)).unwrap_or_default()
    }
    fn read(path: &std::path::Path) -> Self {
        crate::app_paths::read_setting(path)
            .ok()
            .and_then(|v| serde_json::from_slice::<Self>(&v).ok())
            .filter(|s| s.limits.inputs > 0 && s.limits.outputs > 0)
            .unwrap_or_default()
    }
    pub fn save(self) -> std::io::Result<()> {
        let path = Self::path().ok_or_else(|| std::io::Error::other("No user settings folder"))?;
        write_json(&path, &self)
    }
    pub fn last_path() -> Option<PathBuf> {
        Self::path().map(|p| p.with_file_name("last-project.json"))
    }
    pub fn startup(self, file: &std::path::Path, explicit: Option<PathBuf>) -> Option<PathBuf> {
        if explicit.is_some() || !self.reopen_last {
            return explicit;
        }
        let path: PathBuf = serde_json::from_slice(&crate::app_paths::read_setting(file).ok()?).ok()?;
        path.is_absolute().then_some(path)
    }
    pub fn remember(
        self,
        file: &std::path::Path,
        folder: Option<&std::path::Path>,
    ) -> std::io::Result<()> {
        let path = folder
            .filter(|_| self.reopen_last)
            .map(std::path::absolute)
            .transpose()?;
        write_json(file, &path)
    }
}
pub(crate) fn write_json(path: &std::path::Path, value: &impl Serialize) -> std::io::Result<()> {
    let dir = path.parent().unwrap();
    fs::create_dir_all(dir)?;
    let mut f = tempfile::NamedTempFile::new_in(dir)?;
    f.write_all(&serde_json::to_vec_pretty(value)?)?;
    f.persist(path).map_err(|e| e.error)?;
    Ok(())
}
impl Limits {
    pub fn load() -> Self {
        Settings::load().limits
    }
    pub fn stop(self, d: &Definition) -> bool {
        if d.trace_blocked {
            return true;
        }
        if let Some(boundary) = d.review_boundary {
            return boundary.limited;
        }
        let mut counts = [BTreeSet::new(), BTreeSet::new()];
        for q in &d.ports {
            // Count a split bus once, even with multiple bit ranges.
            let side = usize::from(q.output);
            counts[side].insert(
                q.rtl_span
                    .as_ref()
                    .map_or(q.name.as_str(), |v| v.0.as_str()),
            );
            if counts[side].len() >= usize::from(if q.output { self.outputs } else { self.inputs })
            {
                return true;
            }
        }
        false
    }
}

#[test]
fn default_cutoff_applies_to_each_side_independently() {
    use crate::model::{Kind, Project};
    let limits = Limits::default();
    for output in [false, true] {
        let mut p = Project::empty();
        let id = p.place(Kind::Module, [0., 0.]);
        p.add_port(id, !output);
        for count in 1..=32 {
            p.add_port(id, output);
            let def = &p.definitions[&p.instances[&id].definition];
            assert_eq!(limits.stop(def), count >= 32);
        }
    }
}

#[test]
fn local_thresholds_roundtrip_and_recover() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("trace-settings.json");
    for limits in [
        Limits::default(),
        Limits {
            inputs: 1,
            outputs: 513,
        },
    ] {
        write_json(&file, &limits).unwrap();
        let settings = Settings::read(&file);
        assert_eq!(settings.limits, limits);
        assert!(settings.reopen_last);
    }
    fs::write(&file, r#"{"inputs":0,"outputs":1}"#).unwrap();
    assert_eq!(Settings::read(&file), Settings::default());
}
