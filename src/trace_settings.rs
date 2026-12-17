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
            inputs: 64,
            outputs: 64,
        }
    }
}
impl Limits {
    fn path() -> Option<PathBuf> {
        crate::theme::CanvasTheme::settings_path().map(|p| p.with_file_name("trace-settings.json"))
    }
    pub fn load() -> Self {
        Self::path().map(|p| Self::read(&p)).unwrap_or_default()
    }
    fn read(path: &std::path::Path) -> Self {
        fs::read(path)
            .ok()
            .and_then(|v| serde_json::from_slice::<Self>(&v).ok())
            .filter(|l| l.inputs > 0 && l.outputs > 0)
            .unwrap_or_default()
    }
    pub fn save(self) -> std::io::Result<()> {
        let path = Self::path().ok_or_else(|| std::io::Error::other("No user settings folder"))?;
        self.write(&path)
    }
    fn write(self, path: &std::path::Path) -> std::io::Result<()> {
        let dir = path.parent().unwrap();
        fs::create_dir_all(dir)?;
        let mut f = tempfile::NamedTempFile::new_in(dir)?;
        f.write_all(&serde_json::to_vec_pretty(&self)?)?;
        f.persist(path).map_err(|e| e.error)?;
        Ok(())
    }
    pub fn stop(self, d: &Definition) -> bool {
        if d.trace_blocked {
            return true;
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
        limits.write(&file).unwrap();
        assert_eq!(Limits::read(&file), limits);
    }
    fs::write(&file, r#"{"inputs":0,"outputs":1}"#).unwrap();
    assert_eq!(Limits::read(&file), Limits::default());
}
