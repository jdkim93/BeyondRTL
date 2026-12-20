//! Sample the worker tree, including Python children of the YoWASP launcher.
use super::progress;
use std::time::{Duration, Instant};
pub struct Monitor {
    pid: u32,
    last: Option<Instant>,
    peak: [(usize, usize); 9],
}
impl Monitor {
    pub fn new(pid: u32) -> Self {
        Self {
            pid,
            last: None,
            peak: Default::default(),
        }
    }
    pub fn sample(&mut self, phase: usize) -> Option<String> {
        if self
            .last
            .is_some_and(|t| t.elapsed() < Duration::from_millis(180))
        {
            return None;
        }
        let first = self.last.is_none();
        self.last = Some(Instant::now());
        let (app, worker, free, commit) = sample(self.pid)?;
        let p = &mut self.peak[phase];
        p.0 = p.0.max(app);
        p.1 = p.1.max(worker);
        if first {
            progress::info(
                "MEMORY",
                format!("Available RAM {free} MiB · commit headroom {commit} MiB"),
            );
        }
        let peak = self.peak.iter().map(|p| p.1).max().unwrap_or_default();
        Some(format!(
            "BeyondRTL {app} MiB · worker {worker} MiB · peak {peak} MiB"
        ))
    }
    pub fn finish(self) {
        for (i, (app, worker)) in self.peak.into_iter().enumerate() {
            if worker > 0 {
                progress::info(
                    "MEMORY",
                    format!(
                        "{} sampled peaks · BeyondRTL {app} MiB · worker tree {worker} MiB",
                        progress::PHASES[i]
                    ),
                );
            }
        }
    }
}
#[cfg(not(windows))]
fn sample(_: u32) -> Option<(usize, usize, usize, usize)> {
    None
}

#[cfg(windows)]
fn sample(pid: u32) -> Option<(usize, usize, usize, usize)> {
    use std::mem::{size_of, zeroed};
    use windows_sys::Win32::{
        Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
        System::{Diagnostics::ToolHelp::*, ProcessStatus::*, Threading::*},
    };
    // All snapshot/process handles are owned here. No handles outlive this sample.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut entry: PROCESSENTRY32W = zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut pairs = vec![];
        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                pairs.push((entry.th32ParentProcessID, entry.th32ProcessID));
                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
        let mut ids = vec![pid];
        let mut i = 0;
        while i < ids.len() {
            for &(parent, child) in &pairs {
                if parent == ids[i] && !ids.contains(&child) {
                    ids.push(child);
                }
            }
            i += 1;
        }
        let rss = |id| {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
            if handle.is_null() {
                return 0;
            }
            let mut counters: PROCESS_MEMORY_COUNTERS = zeroed();
            let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            GetProcessMemoryInfo(handle, &mut counters, size);
            CloseHandle(handle);
            counters.WorkingSetSize
        };
        let mut perf: PERFORMANCE_INFORMATION = zeroed();
        if GetPerformanceInfo(&mut perf, size_of::<PERFORMANCE_INFORMATION>() as u32) == 0 {
            return None;
        }
        Some((
            rss(std::process::id()) >> 20,
            ids.into_iter().map(rss).sum::<usize>() >> 20,
            (perf.PhysicalAvailable * perf.PageSize) >> 20,
            (perf.CommitLimit.saturating_sub(perf.CommitTotal) * perf.PageSize) >> 20,
        ))
    }
}
