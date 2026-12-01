//! A disk baseline is the exact byte sequence that was opened or written.
use crate::model::Project;
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

pub struct Watch {
    pub path: PathBuf,
    pub baseline: Arc<[u8]>,
    last: Arc<[u8]>,
    next: Instant,
    worker: Option<
        std::thread::JoinHandle<Result<Option<(Arc<[u8]>, Result<Project, String>)>, String>>,
    >,
    settling: Option<Project>,
    pub pending: Option<Project>,
    pub error: Option<String>,
}
impl Watch {
    pub fn new(path: PathBuf, bytes: Arc<[u8]>) -> Self {
        Self {
            path,
            baseline: bytes.clone(),
            last: bytes,
            next: Instant::now(),
            worker: None,
            settling: None,
            pending: None,
            error: None,
        }
    }
    pub fn poll(&mut self) {
        if self.worker.as_ref().is_some_and(|w| w.is_finished()) {
            match self
                .worker
                .take()
                .unwrap()
                .join()
                .unwrap_or_else(|_| Err("File reader stopped".into()))
            {
                Ok(Some((bytes, result))) => self.observe(bytes, result),
                Ok(None) => self.confirm_stable(),
                Err(e) => {
                    self.error = Some(e);
                    self.settling = None;
                    self.pending = None;
                    self.last = Arc::from([]);
                }
            }
        }
        if self.worker.is_some() || Instant::now() < self.next {
            return;
        }
        self.next = Instant::now() + Duration::from_secs(1);
        let path = self.path.clone();
        let last = self.last.clone();
        let retry = self.error.is_some() && last.is_empty();
        self.worker = Some(std::thread::spawn(move || {
            let bytes: Arc<[u8]> = fs::read(path).map_err(|e| e.to_string())?.into();
            if !retry && bytes == last {
                return Ok(None);
            }
            let result = Project::decode(&bytes);
            Ok(Some((bytes, result)))
        }));
    }
    fn observe(&mut self, bytes: Arc<[u8]>, result: Result<Project, String>) {
        self.settling = None;
        self.last = bytes;
        self.pending = None;
        self.error = None;
        if self.last != self.baseline {
            match result {
                Ok(p) => self.settling = Some(p),
                Err(e) => self.error = Some(e),
            }
        }
    }
    fn confirm_stable(&mut self) {
        if let Some(project) = self.settling.take() {
            self.pending = Some(project);
        }
    }
    pub fn accepted(&self) -> Self {
        Self::new(self.path.clone(), self.last.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consecutive_rewrites_only_publish_the_last_stable_design() {
        let mut watch = Watch::new(PathBuf::new(), Arc::from(&b"original"[..]));
        for name in ["first", "second", "third"] {
            let mut p = Project::empty();
            p.name = name.into();
            watch.observe(Arc::from(name.as_bytes()), Ok(p));
            assert!(watch.pending.is_none());
        }
        watch.confirm_stable();
        assert_eq!(watch.pending.take().unwrap().name, "third");
        watch.confirm_stable();
        assert!(watch.pending.is_none());
    }
}

/// Compare immediately before replacement. On Windows the displaced revision is
/// retained if another writer renamed the file during the compare/replace window.
pub fn save(
    path: &Path,
    expected: &[u8],
    project: &Project,
) -> Result<(Arc<[u8]>, Option<PathBuf>), String> {
    project.validate()?;
    let bytes: Arc<[u8]> = serde_json::to_vec_pretty(project)
        .map_err(|e| e.to_string())?
        .into();
    let dir = path.parent().ok_or("Missing project directory")?;
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    temp.write_all(&bytes)
        .and_then(|_| temp.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.share_mode(1 | 4);
    }
    let mut guard = opts
        .open(path)
        .map_err(|e| format!("Cannot verify saved project: {e}"))?;
    let mut current = vec![];
    guard.read_to_end(&mut current).map_err(|e| e.to_string())?;
    if current != expected {
        return Err(
            "project.json changed on disk. Reload it or save the local design as a new project."
                .into(),
        );
    }
    #[cfg(windows)]
    let backup = replace_windows(path, temp, expected)?;
    #[cfg(not(windows))]
    let backup = {
        temp.persist(path).map_err(|e| e.to_string())?;
        None
    };
    Ok((bytes, backup))
}
#[cfg(windows)]
fn replace_windows(
    path: &Path,
    temp: tempfile::NamedTempFile,
    expected: &[u8],
) -> Result<Option<PathBuf>, String> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn ReplaceFileW(
            old: *const u16,
            new: *const u16,
            backup: *const u16,
            flags: u32,
            x: *mut std::ffi::c_void,
            y: *mut std::ffi::c_void,
        ) -> i32;
    }
    let recovery = tempfile::Builder::new()
        .prefix("sw-recovery-")
        .tempdir_in(path.parent().unwrap())
        .map_err(|e| e.to_string())?;
    let backup = recovery.path().join("project.json");
    let staged = temp.into_temp_path();
    let wide = |p: &Path| {
        p.as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>()
    };
    let (a, b, c) = (wide(path), wide(&staged), wide(&backup));
    // All three buffers remain live through the synchronous Win32 call.
    let ok = unsafe {
        ReplaceFileW(
            a.as_ptr(),
            b.as_ptr(),
            c.as_ptr(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        let e = std::io::Error::last_os_error();
        if backup.exists() {
            let _ = recovery.keep();
            return Err(format!(
                "{e}. Previous version preserved at {}",
                backup.display()
            ));
        }
        return Err(e.to_string());
    }
    if fs::read(&backup).ok().as_deref() != Some(expected) {
        let _ = recovery.keep();
        return Ok(Some(backup));
    }
    Ok(None)
}
