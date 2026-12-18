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
    time::Duration,
};
pub const PHASES: [&str; 6] = [
    "Source discovery",
    "Slang analysis",
    "Yosys analysis",
    "Design construction",
    "Logic grouping",
    "Final validation",
];
const START: [u8; 7] = [0, 5, 30, 65, 80, 97, 100];
#[derive(Default)]
struct State {
    log: crate::session_log::Log,
    overall: Mutex<(usize, u8)>,
    stop: AtomicBool,
    stage: Mutex<String>,
}
thread_local! {static ACTIVE:RefCell<Option<Arc<State>>>=const{RefCell::new(None)};}
pub struct Job<T> {
    state: Arc<State>,
    handle: Option<thread::JoinHandle<Result<T, String>>>,
}
impl<T: Send + 'static> Job<T> {
    pub fn spawn(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Self {
        Self::logged(Default::default(), false, f)
    }
    pub fn logged(
        log: crate::session_log::Log,
        compile: bool,
        f: impl FnOnce() -> Result<T, String> + Send + 'static,
    ) -> Self {
        let i = usize::from(compile);
        log.info("RTL", PHASES[i]);
        let state = Arc::new(State {
            log,
            overall: Mutex::new((i, START[i])),
            ..Default::default()
        });
        let worker = state.clone();
        let handle = thread::spawn(move || {
            ACTIVE.with(|a| a.replace(Some(worker)));
            f()
        });
        Self {
            state,
            handle: Some(handle),
        }
    }
    pub fn cancel(&self) {
        self.state.stop.store(true, Ordering::Release);
    }
    pub fn overall(&self) -> (usize, u8) {
        *self.state.overall.lock().unwrap()
    }
    pub fn status(&self) -> String {
        if self.state.stop.load(Ordering::Acquire) {
            return "Cancelling".into();
        }
        self.state.stage.lock().unwrap().clone()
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
// Each phase owns a fixed band. Discovery may revisit the same units.
pub fn advance(phase: usize, fraction: f32) {
    ACTIVE.with(|a| {
        if let Some(s) = a.borrow().as_ref() {
            let mut current = s.overall.lock().unwrap();
            if phase < current.0 {
                return;
            }
            if phase > current.0 {
                let area = match phase {
                    1 => "SLANG",
                    2 => "YOSYS",
                    _ => "RTL",
                };
                s.log.info(
                    area,
                    format!("{} · {:.2}s since start", PHASES[phase], s.log.elapsed()),
                );
            }
            let pct = START[phase]
                + ((START[phase + 1] - START[phase]) as f32 * fraction.clamp(0., 1.)) as u8;
            *current = (phase, current.1.max(pct.min(99)));
        }
    });
}
pub fn warn(source: &str, warning: &str) {
    ACTIVE.with(|a| {
        if let Some(s) = a.borrow().as_ref() {
            let area = if warning.contains("black box")
                || warning.contains("Black box")
                || warning.contains("Missing definition")
            {
                "BLACKBOX"
            } else {
                source
            };
            let level = if warning.starts_with("Black box ")
                && warning.contains("Internal Trace disabled")
                && !warning.contains("disabled by port limits")
            {
                "ERROR"
            } else {
                "WARN"
            };
            s.log.write(level, area, warning);
        }
    });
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
pub fn count(label: &str, done: usize, total: usize) -> Result<(), String> {
    stage(format!(
        "{label} · {done} / {total} · {} remaining",
        total.saturating_sub(done)
    ))
}
pub fn output(cmd: &mut Command) -> io::Result<Output> {
    if ACTIVE.with(|a| a.borrow().is_none()) {
        return cmd.output();
    }
    // Files drain both channels even while a compiler is printing a large diagnostic.
    let mut out = tempfile::tempfile()?;
    let mut err = tempfile::tempfile()?;
    let folder = cmd.get_current_dir().map(|v| v.to_path_buf());
    let is_slang = cmd.get_args().any(|a| a == "analyze.py");
    let is_yosys = cmd.get_args().any(|a| a == "import.ys");
    if is_slang {
        cmd.env("SIW_PROGRESS", "1");
        if let Some(dir) = &folder {
            let _ = std::fs::remove_file(dir.join("progress.txt"));
        }
    }
    let markers = ["hierarchy.done", "original.done", "checks.done"];
    if is_yosys {
        if let Some(dir) = &folder {
            for marker in markers {
                let _ = std::fs::remove_file(dir.join(marker));
            }
        }
    }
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
        if let Some(dir) = &folder {
            if is_slang {
                if let Ok(msg) = std::fs::read_to_string(dir.join("progress.txt")) {
                    if !msg.trim().is_empty() {
                        if let Some((percent, detail)) = msg.split_once('|') {
                            if let Ok(k) = percent.parse::<u8>() {
                                let first =
                                    cmd.get_args().last().is_some_and(|x| x == "analyze.py");
                                advance(usize::from(!first), k as f32 / 100.);
                            }
                            let _ = stage(detail);
                        }
                    }
                }
            } else if is_yosys && dir.join("analyze.py").exists() {
                let done = markers.iter().take_while(|f| dir.join(f).exists()).count();
                advance(2, done as f32 / 4.);
                let work = [
                    "Reading hierarchy",
                    "Capturing original logic",
                    "Optimizing and checking",
                    "Exporting netlist",
                ];
                let _ = stage(format!("Yosys step {} / 4 · {}", done + 1, work[done]));
            }
        }
        thread::sleep(Duration::from_millis(100));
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
    let python = crate::app_paths::tool("slang/Scripts/python.exe").unwrap();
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
    let start = std::time::Instant::now();
    while !path.exists() && !job.is_finished() && start.elapsed().as_secs() < 6 {
        thread::sleep(Duration::from_millis(50));
    }
    assert!(path.exists());
    job.cancel();
    assert!(job.join().unwrap().is_err());
    assert!(start.elapsed().as_secs() < 10);
}

#[test]
fn worker_counts_without_elapsed_time() {
    let job = Job::spawn(|| count("Modules", 250, 1000));
    while !job.is_finished() {
        thread::yield_now();
    }
    assert_eq!(job.status(), "Modules · 250 / 1000 · 750 remaining");
    job.join().unwrap().unwrap();
}

#[test]
fn repeated_substeps_never_move_back() {
    let j = Job::spawn(|| {
        advance(1, 0.6);
        advance(1, 0.1);
        advance(0, 1.);
        Ok(())
    });
    while !j.is_finished() {
        thread::yield_now()
    }
    assert_eq!(j.overall(), (1, 20));
    j.join().unwrap().unwrap();
}
