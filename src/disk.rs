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
    pub baseline: Arc<Vec<u8>>,
    last: Arc<Vec<u8>>,
    next: Instant,
    worker: Option<
        std::thread::JoinHandle<Result<Option<(Arc<Vec<u8>>, Result<Project, String>)>, String>>,
    >,
    settling: Option<Project>,
    pub pending: Option<Project>,
    pub error: Option<String>,
}
impl Watch {
    pub fn new(path: PathBuf, bytes: Arc<Vec<u8>>) -> Self {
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
                    self.last = Arc::new(Vec::new());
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
            let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
            if !retry && matches_bytes(&mut file, &last).map_err(|e| e.to_string())? {
                return Ok(None);
            }
            use std::io::Seek;
            file.rewind().map_err(|e| e.to_string())?;
            let mut data = Vec::new();
            file.read_to_end(&mut data).map_err(|e| e.to_string())?;
            let bytes = Arc::new(data);
            let result = Project::decode(&bytes);
            Ok(Some((bytes, result)))
        }));
    }
    fn observe(&mut self, bytes: Arc<Vec<u8>>, result: Result<Project, String>) {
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
    #[ignore = "requires a large analysis JSON in SIW_STORAGE_FIXTURE"]
    fn streamed_project_roundtrip() {
        let data = std::env::var_os("SIW_STORAGE_FIXTURE")
            .map(|path| fs::read(path).unwrap())
            .unwrap_or_else(|| serde_json::to_vec(&Project::example()).unwrap());
        let design = Project::decode(&data).unwrap();
        drop(data);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("project.json");
        let t = Instant::now();
        let original = design.snapshot_bytes().unwrap();
        fs::write(&path, &original).unwrap();
        eprintln!(
            "Buffer and write {:?}, {} bytes",
            t.elapsed(),
            original.len()
        );
        let t = Instant::now();
        let mut temp = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
        let bytes = stage(&design, &mut temp).unwrap();
        eprintln!("Stream, sync and read baseline {:?}", t.elapsed());
        assert_eq!(bytes.as_slice(), &*original);
        drop(temp);
        drop(original);
        let t = Instant::now();
        let (saved, backup) = save(&path, &bytes, &design).unwrap();
        assert!(backup.is_none());
        assert_eq!(saved, bytes);
        eprintln!("Guarded save {:?}", t.elapsed());
        let t = Instant::now();
        let reopened = Project::load(dir.path()).unwrap();
        eprintln!("Reopen {:?}", t.elapsed());
        assert_eq!(reopened.modules.len(), design.modules.len());
        assert!(reopened == design);
    }

    #[test]
    fn consecutive_rewrites_only_publish_the_last_stable_design() {
        let mut watch = Watch::new(PathBuf::new(), Arc::new(b"original".to_vec()));
        for name in ["first", "second", "third"] {
            let mut p = Project::empty();
            p.name = name.into();
            watch.observe(Arc::new(name.as_bytes().to_vec()), Ok(p));
            assert!(watch.pending.is_none());
        }
        watch.confirm_stable();
        assert_eq!(watch.pending.take().unwrap().name, "third");
        watch.confirm_stable();
        assert!(watch.pending.is_none());
    }
}

fn matches_bytes(file: &mut fs::File, expected: &[u8]) -> std::io::Result<bool> {
    if file.metadata()?.len() != expected.len() as u64 {
        return Ok(false);
    }
    let mut buf = [0; 65536];
    for chunk in expected.chunks(buf.len()) {
        file.read_exact(&mut buf[..chunk.len()])?;
        if &buf[..chunk.len()] != chunk {
            return Ok(false);
        }
    }
    Ok(file.read(&mut buf[..1])? == 0)
}

// Keep exactly one copy for the editor's external-change guard. Read it
// from the staged handle before atomic replacement, never from a raced path.
pub fn stage(
    project: &Project,
    temp: &mut tempfile::NamedTempFile,
) -> Result<Arc<Vec<u8>>, String> {
    use std::io::Seek;
    project.validate()?;
    let mut writer = std::io::BufWriter::with_capacity(128 * 1024, temp.as_file_mut());
    serde_json::to_writer_pretty(&mut writer, project).map_err(|e| e.to_string())?;
    writer.flush().map_err(|e| e.to_string())?;
    drop(writer);
    temp.as_file().sync_all().map_err(|e| e.to_string())?;
    let size = temp.stream_position().map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(size as usize)
        .map_err(|e| e.to_string())?;
    temp.rewind().map_err(|e| e.to_string())?;
    bytes.resize(size as usize, 0);
    temp.read_exact(&mut bytes).map_err(|e| e.to_string())?;
    Ok(Arc::new(bytes))
}

/// Compare immediately before replacement. On Windows the displaced revision is
/// retained if another writer renamed the file during the compare/replace window.
pub fn save(
    path: &Path,
    expected: &[u8],
    project: &Project,
) -> Result<(Arc<Vec<u8>>, Option<PathBuf>), String> {
    let dir = path.parent().ok_or("Missing project directory")?;
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    let bytes = stage(project, &mut temp)?;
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
    if !matches_bytes(&mut guard, expected).map_err(|e| e.to_string())? {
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
    if !fs::File::open(&backup)
        .and_then(|mut f| matches_bytes(&mut f, expected))
        .unwrap_or(false)
    {
        let _ = recovery.keep();
        return Ok(Some(backup));
    }
    Ok(None)
}
