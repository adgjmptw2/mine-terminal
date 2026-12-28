//! `--smoke=<name> --smoke-out=<file> [--smoke-timeout=<s>]`: a scenario's result written the way mine's smokes write
//! theirs (`{ok, detail: {ok, problems, ...}, build, conpty_sideloaded, elapsed_ms, shell_pids}`), then quit, so
//! scripts/hidden-run.ps1 and the runner read both programs alike. A scenario checks things and calls `done()`; one
//! that never does (an idle run for measuring) runs until the timeout or forever without `--smoke-out`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use gpui::App;
use serde_json::{Map, Value, json};

#[derive(Default)]
struct Report {
    problems: Mutex<Vec<String>>,
    detail: Mutex<Map<String, Value>>,
    pids: Mutex<Vec<u32>>,
    done: AtomicBool,
}

static REPORT: OnceLock<Report> = OnceLock::new();
static STARTED: OnceLock<Instant> = OnceLock::new();

fn report() -> &'static Report {
    REPORT.get_or_init(Report::default)
}

/// Records a problem when `cond` is false.
pub fn check(cond: bool, what: impl Into<String>) {
    if !cond {
        report().problems.lock().unwrap().push(what.into());
    }
}

/// A measurement or fact kept in `detail`.
pub fn set(key: &str, value: impl Into<Value>) {
    report().detail.lock().unwrap().insert(key.to_string(), value.into());
}

pub fn shell_pid(pid: u32) {
    report().pids.lock().unwrap().push(pid);
}

/// The scenario is over: the result is written and mine-native quits.
pub fn done() {
    report().done.store(true, Ordering::Release);
}

/// Something was wrong already.
pub fn failed() -> bool {
    !report().problems.lock().unwrap().is_empty()
}

/// The window is closing by itself, and the program with it: the result is written here, not by the watcher.
pub fn done_now() {
    if let Some(out) = arg("smoke-out").map(PathBuf::from) {
        write(&out, false);
    }
}

fn arg(name: &str) -> Option<String> {
    std::env::args().find_map(|a| a.strip_prefix(&format!("--{name}=")).map(str::to_owned))
}

pub fn name() -> Option<&'static str> {
    static NAME: OnceLock<Option<String>> = OnceLock::new();
    NAME.get_or_init(|| arg("smoke")).as_deref()
}

fn write(out: &PathBuf, timed_out: bool) {
    let r = report();
    let mut problems = r.problems.lock().unwrap().clone();
    if timed_out {
        problems.push("timeout".into());
    }
    let ok = problems.is_empty();
    let mut detail = r.detail.lock().unwrap().clone();
    detail.insert("ok".into(), ok.into());
    detail.insert("problems".into(), json!(problems));
    let body = json!({
        "ok": ok,
        "detail": detail,
        "build": nook::app::windows_build(),
        "conpty_sideloaded": nook::pty::conpty::api().sideloaded,
        "elapsed_ms": STARTED.get().map_or(0, |t| t.elapsed().as_millis() as u64),
        "shell_pids": *r.pids.lock().unwrap(),
    });
    if let Some(dir) = out.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(out, serde_json::to_vec_pretty(&body).unwrap_or_default());
}

/// Watches for the end of a smoke run (when `--smoke-out` is given): writes the result and quits.
pub fn start(cx: &mut App) {
    STARTED.get_or_init(Instant::now);
    let Some(out) = arg("smoke-out").map(PathBuf::from) else { return };
    let limit = Duration::from_secs(arg("smoke-timeout").and_then(|s| s.parse().ok()).unwrap_or(90));
    cx.spawn(async move |cx| {
        let started = Instant::now();
        loop {
            cx.background_executor().timer(Duration::from_millis(50)).await;
            let done = report().done.load(Ordering::Acquire);
            if done || started.elapsed() > limit {
                write(&out, !done);
                crate::close_and_quit(cx).await;
                return;
            }
        }
    })
    .detach();
}
