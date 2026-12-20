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
pub const PHASES: [&str; 9] = [
    "Source discovery",
    "Dependency resolution",
    "Slang analysis",
    "RTL preparation",
    "Connectivity analysis",
    "Yosys analysis",
    "Design construction",
    "Logic grouping",
    "Final validation",
];
pub const YOSYS: usize = 5;
pub const DESIGN: usize = 6;
pub const GROUPING: usize = 7;
pub const VALIDATION: usize = 8;
const START: [u8; 10] = [0, 5, 12, 18, 26, 30, 65, 80, 97, 100];
#[derive(Default)]
struct State {
    log: crate::session_log::Log,
    overall: Mutex<(usize, u8)>,
    stop: AtomicBool,
    stage: Mutex<String>,
    yosys_recovery: Mutex<String>,
    resource: Mutex<String>,
    partition: Mutex<(usize, usize, String)>,
}
thread_local! {static ACTIVE:RefCell<Option<Arc<State>>>=const{RefCell::new(None)};}
pub struct Job<T> {
    started: Instant,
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
            started: Instant::now(),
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
    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }
    pub fn status(&self) -> String {
        if self.state.stop.load(Ordering::Acquire) {
            return "Cancelling".into();
        }
        let mut detail = self.state.stage.lock().unwrap().clone();
        let resource = self.state.resource.lock().unwrap().clone();
        if !resource.is_empty() {
            detail.push_str(&format!("\n{resource}"));
        }
        if self.overall().0 == YOSYS {
            let part = self.state.partition.lock().unwrap();
            if part.1 > 0 {
                detail = format!("{}\n{detail}", part.2);
            }
            let recovery = self.state.yosys_recovery.lock().unwrap();
            if !recovery.is_empty() {
                return format!("{recovery}\n{detail}");
            }
        }
        detail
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
            // Recovery can revisit an earlier stage. Keep the high-water
            // percentage, but show the stage actually running.
            if phase != current.0 {
                let area = match phase {
                    1..=4 => "SLANG",
                    YOSYS => "YOSYS",
                    _ => "RTL",
                };
                s.log.info(
                    area,
                    format!("{} · {:.2}s since start", PHASES[phase], s.log.elapsed()),
                );
            }
            let fraction = if phase == YOSYS {
                let part = s.partition.lock().unwrap();
                if part.1 > 0 {
                    (part.0 as f32 + fraction) / part.1 as f32
                } else {
                    fraction
                }
            } else {
                fraction
            };
            let pct = START[phase]
                + ((START[phase + 1] - START[phase]) as f32 * fraction.clamp(0., 1.)) as u8;
            *current = (phase, current.1.max(pct.min(99)));
        }
    });
}
pub fn partition(i: usize, n: usize, label: String) {
    ACTIVE.with(|a| {
        if let Some(s) = a.borrow().as_ref() {
            *s.partition.lock().unwrap() = (i, n, label);
        }
    });
}
pub fn info(area: &str, message: impl AsRef<str>) {
    ACTIVE.with(|a| {
        if let Some(s) = a.borrow().as_ref() {
            s.log.info(area, message.as_ref());
        }
    });
    if std::env::var_os("BEYONDRTL_PROFILE").is_some() {
        eprintln!("[{area}] {}", message.as_ref());
    }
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
pub fn yosys_recovery(attempt: usize, error: &str) {
    ACTIVE.with(|a| {
        if let Some(s) = a.borrow().as_ref() {
            let reason: String = error.chars().take(140).collect();
            let reason = reason.split_whitespace().collect::<Vec<_>>().join(" ");
            *s.yosys_recovery.lock().unwrap() = format!("Yosys recovery {attempt} · {reason}");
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
fn adapter_status(msg: &str) {
    let mut fields = msg.splitn(3, '|');
    let phase = match fields.next() {
        Some("discovery") => 0,
        Some("dependencies") => 1,
        Some("slang") => 2,
        Some("preparation") => 3,
        Some("connectivity") => 4,
        _ => return,
    };
    let percent = fields.next().and_then(|v| v.parse::<u8>().ok());
    if let (Some(k), Some(detail)) = (percent, fields.next()) {
        advance(phase, k as f32 / 100.);
        let _ = stage(detail);
    }
}
pub fn output(cmd: &mut Command) -> io::Result<Output> {
    if ACTIVE.with(|a| a.borrow().is_none()) && std::env::var_os("BEYONDRTL_PROFILE").is_none() {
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
    let mut memory = super::memory::Monitor::new(child.id());
    let mut active_phase = if is_yosys || cmd.get_args().any(|a| a == "partitions.py") {
        YOSYS
    } else {
        2
    };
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
                    if let Some((phase, _)) = msg.split_once('|') {
                        if let Some(i) = [
                            "discovery",
                            "dependencies",
                            "slang",
                            "preparation",
                            "connectivity",
                        ]
                        .iter()
                        .position(|p| *p == phase)
                        {
                            active_phase = i;
                        }
                    }
                    adapter_status(&msg);
                }
            } else if is_yosys
                && (dir.join("analyze.py").exists()
                    || dir
                        .parent()
                        .is_some_and(|p| p.join("partition.json").exists()))
            {
                let done = markers.iter().take_while(|f| dir.join(f).exists()).count();
                advance(YOSYS, done as f32 / 4.);
                let work = [
                    "Reading hierarchy",
                    "Capturing original logic",
                    "Optimizing and checking",
                    "Exporting netlist",
                ];
                let _ = stage(format!("Yosys step {} / 4 · {}", done + 1, work[done]));
            }
        }
        let phase = ACTIVE.with(|a| a.borrow().as_ref().map(|s| s.overall.lock().unwrap().0));
        if let Some(label) = memory.sample(phase.unwrap_or(active_phase)) {
            ACTIVE.with(|a| {
                if let Some(s) = a.borrow().as_ref() {
                    *s.resource.lock().unwrap() = label;
                }
            });
        }
        thread::sleep(Duration::from_millis(100));
    };
    memory.finish();
    ACTIVE.with(|a| {
        if let Some(s) = a.borrow().as_ref() {
            s.resource.lock().unwrap().clear();
        }
    });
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
fn recovery_shows_active_stage_and_keeps_overall_progress() {
    let j = Job::spawn(|| {
        adapter_status("dependencies|20|Loading dependencies");
        adapter_status("slang|40|Checking drivers");
        advance(YOSYS, 0.5);
        adapter_status("preparation|5|Recovery 2 · source | error");
        Ok(())
    });
    while !j.is_finished() {
        thread::yield_now()
    }
    assert_eq!(j.overall(), (3, 47));
    assert_eq!(j.status(), "Recovery 2 · source | error");
    j.join().unwrap().unwrap();
}

#[test]
fn yosys_recovery_survives_marker_updates() {
    let j = Job::spawn(|| {
        advance(YOSYS, 0.);
        yosys_recovery(3, "failed\ncheck");
        stage("Reading hierarchy")
    });
    while !j.is_finished() {
        thread::yield_now()
    }
    assert_eq!(
        j.status(),
        "Yosys recovery 3 · failed check\nReading hierarchy"
    );
    j.join().unwrap().unwrap();
}
