// A window program: no console window of its own (every program it starts is started hidden by the lib).
#![cfg_attr(not(test), windows_subsystem = "windows")]
// The company build leaves smokes out (resets, shots, pipeline) whose test hooks then go unused; the default build
// still reports any code nothing uses.
#![cfg_attr(feature = "company", allow(dead_code, unused_imports))]

//! mine-native (plan/native): gpui window + mine's ConPTY + alacritty_terminal. Phase 1: its own window chrome and
//! data folder (mine's `data` next to the exe, or NOOK_HOME), one instance per data folder, the window's place kept
//! between runs (step 1); tabs, splits and mine's pane cards with live branch and CPU/memory chips (step 2); tab
//! rename and drag, the find bar, menus, question boxes and notices, with text boxes the Korean IME types into (step 3);
//! settings.toml applied live with its [keys], links, pastes and dropped files (step 4).
//!
//! `--smoke=<name> --smoke-out=<file> [--smoke-timeout=<s>]`: a test run (src/scenarios.rs, src/smoke.rs).
//! `--log=<file>`: start-time marks (ms since start). `--exit-after=<ms>`: quit by itself.
//! `--data=<folder>`: the data folder (a name next to the exe or a full path; default `data`, mine's own).

mod agent_state;
mod assets;
mod box_glyphs;
mod chrome;
mod color;
mod chat_proto;
mod colors;
mod commands;
mod frames;
mod keymap;
mod keys;
mod layout;
mod links;
mod markdown;
mod pipeline_model;
mod resets_model;
mod scenarios;
mod search;
mod smoke;
mod talk;
mod talk_model;
mod term_engine;
mod terminal_view;
mod text;
mod text_area;
mod text_input;
mod theme;
mod titlebar;
mod tracks;
mod wallpaper_seed;
mod workspace;
mod workspace_model;

use std::io::{IsTerminal, Read, Write};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use gpui::{App, TitlebarOptions, Window, WindowOptions, prelude::*};
use gpui_platform::application;
use workspace::Workspace;

/// The company build (`--features company`): reset credits, the pipeline panel and its settings
/// and OpenCode's usage are cut where they start; nothing reaches their code, so the release build leaves it out.
pub const COMPANY: bool = cfg!(feature = "company");

static STARTED: OnceLock<Instant> = OnceLock::new();
static LOG: OnceLock<Option<String>> = OnceLock::new();

fn arg(name: &str) -> Option<String> {
    std::env::args().find_map(|a| a.strip_prefix(&format!("--{name}=")).map(str::to_owned))
}

pub fn log(line: &str) {
    if let Some(Some(path)) = LOG.get()
        && let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path)
    {
        let ms = STARTED.get().map_or(0, |t| t.elapsed().as_millis());
        let _ = writeln!(f, "{ms} {line}");
    }
}

/// `--data`: a plain folder name next to the exe, or a whole local path ("D:\\..."). A network path (its lock would
/// not match the local spelling of the same folder), a drive-relative "D:x", or a stray quote is refused.
fn data_arg_ok(d: &str) -> bool {
    let name = !d.is_empty() && d != "." && d != ".." && d.chars().all(|c| c.is_alphanumeric() || "-_. ".contains(c)) && !d.starts_with(' ') && !d.ends_with(' ');
    let b = d.as_bytes();
    let whole = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/') && !d.contains('"');
    name || whole
}

/// What Claude Code says to a hook on stdin ("" when someone typed the command).
fn hook_input() -> String {
    let mut said = Vec::new();
    let stdin = std::io::stdin();
    if !stdin.is_terminal() {
        let _ = stdin.lock().take(64 << 20).read_to_end(&mut said);
    }
    String::from_utf8(said).unwrap_or_default()
}

fn main() {
    // Asked by Claude Code for the rules of the settings (nook::orchestration): printed, and that is all.
    if let Some(event) = std::env::args_os().nth(1).and_then(|a| [nook::orchestration::ARG, nook::orchestration::ARG_CHANGED].into_iter().find(|x| a == *x)) {
        if !COMPANY && let Some(rules) = nook::orchestration::hook_output(event, hook_input) {
            let mut out = std::io::stdout();
            if out.write_all(rules.text.as_bytes()).and_then(|_| out.flush()).is_ok() {
                rules.handed();
            }
        }
        return;
    }
    STARTED.get_or_init(Instant::now);
    LOG.get_or_init(|| arg("log"));
    // A panic (a smoke step that went wrong) is in nook.log, not lost with the hidden console.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        nook::app::log(&format!("panic: {info}"));
        log(&format!("panic: {info}"));
        default_hook(info);
    }));
    // mine's own data folder next to the exe (the user, 12/14: "mine 데이터 그대로"; one of the two runs at a time, the
    // instance lock is per folder). `--data=<folder>` picks another (a name next to the exe, or a full path); NOOK_HOME
    // still wins.
    // A --data that cannot be used goes to the test folder data-native, never to mine's own.
    let data: &'static str = match arg("data") {
        None => "data",
        Some(d) if data_arg_ok(&d) => Box::leak(d.into_boxed_str()),
        Some(_) => "data-native",
    };
    nook::paths::set_default_dir_name(data);
    // The company build's settings.toml, wherever one is written new (first start, deleted while running).
    if COMPANY {
        nook::config::set_default_text(workspace::company_default_file);
    }
    // One mine-native per data folder: a second start brings the first to the front and ends.
    if let nook::instance::Start::Handed = nook::instance::claim() {
        return;
    }
    let exit_after = arg("exit-after").and_then(|v| v.parse::<u64>().ok());
    application().with_assets(assets::Assets).run(move |cx: &mut App| {
        smoke::start(cx);
        assets::load_ui_font(cx);
        let options = WindowOptions {
            window_bounds: Some(chrome::initial_bounds(cx)),
            titlebar: Some(TitlebarOptions { title: Some("mine".into()), appears_transparent: true, traffic_light_position: None }),
            window_min_size: Some(chrome::min_size()),
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            let ws = cx.new(|cx| Workspace::new(window, cx));
            scenarios::start(ws.downgrade(), window, cx);
            if let Some(hwnd) = hwnd_of(window) {
                nook::instance::mark(hwnd);
            }
            let asked = ws.downgrade();
            window.on_window_should_close(cx, move |window, cx| {
                // With several panes open the workspace asks first, and closes the window itself on yes.
                let close = asked.update(cx, |ws, cx| ws.should_close(window, cx)).unwrap_or(true);
                if close {
                    before_close(window);
                }
                close
            });
            ws
        })
        .detach_and_log_err(cx);
        // The last window closed: the program ends once the consoles of its panes are closed (shells end with them).
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.spawn(async move |cx| quit_when_closed(cx).await).detach();
            }
        })
        .detach();
        cx.activate(true);
        if let Some(ms) = exit_after {
            cx.spawn(async move |cx| {
                cx.background_executor().timer(Duration::from_millis(ms)).await;
                log("quit");
                close_and_quit(cx).await;
            })
            .detach();
        }
    });
}

/// Ends the program from inside (a smoke's end, --exit-after): the windows go first, so their panes are dropped and
/// close their consoles (a plain quit leaves the shells running), then the program quits.
pub async fn close_and_quit(cx: &mut gpui::AsyncApp) {
    cx.update(|cx| {
        for w in cx.windows() {
            let _ = w.update(cx, |_, window, _| window.remove_window());
        }
    });
    quit_when_closed(cx).await;
}

/// Quits once the consoles being closed are closed (their own threads, 3 s at most): quitting before that leaves the
/// programs in them running.
async fn quit_when_closed(cx: &mut gpui::AsyncApp) {
    // The panes of a window just removed are dropped when its effects run: a moment for that first.
    cx.background_executor().timer(Duration::from_millis(30)).await;
    let until = Instant::now() + Duration::from_secs(3);
    while nook::pty::live_threads()[3] > 0 && Instant::now() < until {
        cx.background_executor().timer(Duration::from_millis(20)).await;
    }
    cx.update(|cx| cx.quit());
}

/// The window is about to close: its place is kept for the next start and the single-instance mark goes.
pub fn before_close(window: &Window) {
    chrome::save_placement(window);
    if let Some(hwnd) = hwnd_of(window) {
        nook::instance::unmark(hwnd);
    }
}

/// The Win32 window handle (mine's single-instance mark and the like).
pub fn hwnd_of(window: &Window) -> Option<*mut std::ffi::c_void> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get() as *mut std::ffi::c_void),
        _ => None,
    }
}

/// build.rs's resource writer, for its unit tests.
#[cfg(test)]
#[path = "../build/rsrc.rs"]
mod rsrc;

#[cfg(test)]
mod data_arg_tests {
    #[test]
    fn plain_names_and_whole_local_paths_only() {
        for ok in ["data", "data-native", "my data", r"D:\nook\app\data", r"D:\Mine Data\"] {
            assert!(super::data_arg_ok(ok), "{ok}");
        }
        for bad in ["", " ", "..", r"\\localhost\Mine\data", "D:data", "D:\\Mine Data\"", "..\\up", "a/b"] {
            assert!(!super::data_arg_ok(bad), "{bad}");
        }
    }
}
