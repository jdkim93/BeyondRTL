//! Per-import worker state. Non-interactive imports run without a UI handle.
use std::{
    cell::RefCell,
    io::{self, Read, Seek},
    process::{Command, Output, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
#[derive(Default)]
struct State {
    stop: AtomicBool,
    stage: Mutex<String>,
}
thread_local! {static ACTIVE:RefCell<Option<Arc<State>>>=const{RefCell::new(None)};}
pub struct Job<T> {
    state: Arc<State>,
    handle: Option<thread::JoinHandle<Result<T, String>>>,
    start: Instant,
}
impl<T: Send + 'static> Job<T> {
    pub fn spawn(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Self {
        let state = Arc::new(State::default());
        let worker = state.clone();
        let handle = thread::spawn(move || {
            ACTIVE.with(|a| a.replace(Some(worker)));
            f()
        });
        Self {
            state,
            handle: Some(handle),
            start: Instant::now(),
        }
    }
    pub fn cancel(&self) {
        self.state.stop.store(true, Ordering::Release);
    }
    pub fn status(&self) -> String {
        let label = self.state.stage.lock().unwrap();
        format!(
            "{} · {:.1} s",
            if self.state.stop.load(Ordering::Acquire) {
                "Cancelling"
            } else {
                &label
            },
            self.start.elapsed().as_secs_f32()
        )
    }
    pub fn is_finished(&self) -> bool {
        self.handle.as_ref().unwrap().is_finished()
    }
    pub fn join(mut self) -> thread::Result<Result<T, String>> {
        let r = self.handle.take().unwrap().join();
        if self.state.stop.load(Ordering::Acquire) {
            Ok(Err("RTL import cancelled".into()))
        } else {
            r
        }
    }
}
impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        self.state.stop.store(true, Ordering::Release);
    }
}
fn cancelled() -> bool {
    ACTIVE.with(|a| {
        a.borrow()
            .as_ref()
            .is_some_and(|s| s.stop.load(Ordering::Acquire))
    })
}
pub fn stage(label: impl Into<String>) -> Result<(), String> {
    if cancelled() {
        return Err("RTL import cancelled".into());
    }
    ACTIVE.with(|a| {
        if let Some(s) = a.borrow().as_ref() {
            *s.stage.lock().unwrap() = label.into();
        }
    });
    Ok(())
}
pub fn output(cmd: &mut Command) -> io::Result<Output> {
    if ACTIVE.with(|a| a.borrow().is_none()) {
        return cmd.output();
    }
    // Files drain both channels even while a compiler is printing a large diagnostic.
    let mut out = tempfile::tempfile()?;
    let mut err = tempfile::tempfile()?;
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(out.try_clone()?)
        .stderr(err.try_clone()?)
        .spawn()?;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if cancelled() {
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                // YoWASP can be a launcher with a Python child.
                if let Some(root) = std::env::var_os("SystemRoot") {
                    let _ =
                        Command::new(std::path::PathBuf::from(root).join("System32/taskkill.exe"))
                            .creation_flags(0x08000000)
                            .args(["/F", "/T", "/PID", &child.id().to_string()])
                            .output();
                }
            }
            let _ = child.kill();
            child.wait()?;
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "RTL import cancelled",
            ));
        }
        thread::sleep(Duration::from_millis(60));
    };
    let mut result = Output {
        status,
        stdout: vec![],
        stderr: vec![],
    };
    out.rewind()?;
    err.rewind()?;
    out.read_to_end(&mut result.stdout)?;
    err.read_to_end(&mut result.stderr)?;
    Ok(result)
}
#[test]
fn cancelled_job_rejects_late_results() {
    let job = Job::spawn(|| Ok(42));
    job.cancel();
    assert!(job.join().unwrap().is_err());
}

#[test]
#[ignore = "needs installed Slang Python"]
fn background_cancel_running_adapter() {
    let python = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap())
        .join("SiliconWorks/tools/slang/Scripts/python.exe");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ready");
    let signal = path.clone();
    let job = Job::spawn(move || {
        let mut cmd = Command::new(python);
        cmd.args([
            "-c",
            "import pathlib,sys,time; pathlib.Path(sys.argv[1]).touch(); time.sleep(15)",
        ])
        .arg(signal);
        output(&mut cmd).map_err(|e| e.to_string())
    });
    let start = Instant::now();
    while !path.exists() && !job.is_finished() && start.elapsed().as_secs() < 6 {
        thread::sleep(Duration::from_millis(50));
    }
    assert!(path.exists());
    job.cancel();
    assert!(job.join().unwrap().is_err());
    assert!(start.elapsed().as_secs() < 10);
}
