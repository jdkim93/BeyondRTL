//! One chronological log per open project. Review and import workers share it.
use std::{
    fs::File,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Default)]
pub struct Log(Option<Arc<Mutex<Session>>>);
struct Session {
    file: File,
    path: PathBuf,
    last: String,
    repeats: usize,
    started: Instant,
}
impl Session {
    fn line(&mut self, level: &str, area: &str, msg: &str) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let _ = writeln!(
            self.file,
            "[{:02}:{:02}:{:02} UTC] [{level:<5}] [{area}] {}",
            now / 3600 % 24,
            now / 60 % 60,
            now % 60,
            msg.replace(['\r', '\n'], " ")
        );
    }
    fn summary(&mut self) {
        if self.repeats > 0 {
            let n = std::mem::take(&mut self.repeats);
            self.line(
                "INFO",
                "APP",
                &format!("Previous message repeated {n} more times"),
            );
        }
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.summary();
        self.line("INFO", "APP", "Session ended");
    }
}
impl Log {
    pub fn open(dir: &Path) -> std::io::Result<Self> {
        let path = crate::project_files::data_dir(dir).join("siliconworks.log");
        // Replace rather than truncate through an existing link.
        let tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
        let file = tmp.persist(&path).map_err(|e| e.error)?;
        let log = Self(Some(Arc::new(Mutex::new(Session {
            file,
            path,
            last: String::new(),
            repeats: 0,
            started: Instant::now(),
        }))));
        log.info(
            "APP",
            format!(
                "SiliconWorks {} · opened {}",
                env!("CARGO_PKG_VERSION"),
                dir.display()
            ),
        );
        Ok(log)
    }
    pub fn path(&self) -> Option<PathBuf> {
        Some(self.0.as_ref()?.lock().ok()?.path.clone())
    }
    pub fn write(&self, level: &str, area: &str, msg: impl AsRef<str>) {
        let Some(inner) = &self.0 else { return };
        if let Ok(mut s) = inner.lock() {
            let msg = msg.as_ref();
            let line = format!("{level}:{area}:{msg}");
            if s.last == line {
                s.repeats += 1;
                return;
            }
            s.summary();
            s.last = line;
            s.line(level, area, msg);
            if level != "INFO" {
                let _ = s.file.flush();
            }
        }
    }
    pub fn info(&self, area: &str, msg: impl AsRef<str>) {
        self.write("INFO", area, msg)
    }
    pub fn error(&self, area: &str, msg: impl AsRef<str>) {
        self.write("ERROR", area, msg)
    }
    pub fn start(&self) {
        if let Some(inner) = &self.0 {
            if let Ok(mut s) = inner.lock() {
                s.started = Instant::now()
            }
        }
    }
    pub fn elapsed(&self) -> f32 {
        self.0
            .as_ref()
            .and_then(|s| s.lock().ok().map(|s| s.started.elapsed().as_secs_f32()))
            .unwrap_or_default()
    }
}
#[test]
fn session_appends_and_replaces() {
    let dir = tempfile::tempdir().unwrap();
    let p = crate::model::Project::empty();
    crate::project_files::create(dir.path(), &p).unwrap();
    let a = Log::open(dir.path()).unwrap();
    let path = a.path().unwrap();
    a.info("RTL", "import");
    a.clone().error("RTL", "오류");
    a.error("RTL", "오류");
    drop(a);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("import") && text.contains("오류") && text.contains("repeated 1"));
    drop(Log::open(dir.path()).unwrap());
    assert!(!std::fs::read_to_string(path).unwrap().contains("오류"));
}
