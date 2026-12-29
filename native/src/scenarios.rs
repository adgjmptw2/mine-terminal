//! `--smoke=<name>`: the test runs (results in mine's format, src/smoke.rs). Each drives the workspace the way mine's
//! ui/smoke.js drives its page: through the workspace's own methods, with a real shell in every pane.
//!
//!   echo, ime, latency, flood, exit   one pane (step 1)
//!   tabs      splits, focus and resize keys, exit closes a pane, tab keys, home, every shell ending behind home
//!   procmon   the CPU/memory chip: idle under 1 %, busy shows, a second tab gets its own
//!   programs  the chip's list: the shell held, an open port, many of one name as one row, one that broke away from the
//!             pane's job, ending them after a question; the notice about what a closed pane left; the window's question
//!   branch    the branch chip follows .git/HEAD and goes away with .git (start_dir = a test folder)
//!   churn     10 × open a tab, wait for the prompt, close it: handles, GDI, USER, shells and PTY threads come back
//!   stream    4 panes printing nonstop: paint time per frame, frame gaps, echo in a 5th pane, one resize per
//!             shell while a divider is dragged
//!   mem       private memory per extra tab
//!   ui        mine's ui smoke: a tab renamed through the IME, a tab dragged, find, the shortcut list, the pane menu,
//!             a question box, notices (step 3); real mouse and key events through the window
//!   links     a marked (OSC 8) and a plain link: a click opens nothing, Ctrl+click opens each (noted, not opened)
//!   workspaces-a / workspaces-b   a second workspace from the folder picker (NOOK_SMOKE_PICK), its shells in that
//!             folder, its home screen, switching back, the wide sidebar, a rename; then a new start on the same data
//!             folder: the workspaces, names and sidebar back, no tab
//!   agents    fake agents (NOOK_AGENT_CMD_*): watched work ends idle, a question in the background is a notice
//!             whose 보기 shows it, work finished in the background is 끝남 until looked at, an exit is 종료됨, no
//!             timer left while all rest
//!   accounts  a fake home and Headroom folder: an account added through its name box is picked for the workspace,
//!             a new tab starts with its folder variable, the open PowerShell tab follows, a second workspace keeps
//!             its own pick, the account menu and status text
//!   chips     usage chips from fake readings (NOOK_SMOKE_USAGE): their numbers; the strip's stages climb as tabs
//!             fill it (rings only, one chip whose list opens and closes) and come back; the status bar with the
//!             wide sidebar takes terminal rows
//!   agent-fail an agent that cannot start: its pane says so, 종료됨, Enter closes it
//!   settings  settings.toml saved while running: font, keys, right click, warnings, a broken file; Ctrl+= / Ctrl+0,
//!             Alt+Shift+= (a shifted key), the multi-line paste question, files dropped on a pane

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    App, AsyncWindowContext, Bounds, Entity, EntityInputHandler, KeyDownEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point, WeakEntity, Window, point, px,
};

use crate::layout::{Dir, PaneId, Side};
use crate::log;
use crate::smoke;
use crate::term_engine::Engine;
use crate::text_input::TextInput;
use crate::workspace::{Action, Workspace};

type Cx = AsyncWindowContext;

async fn wait(cx: &Cx, ms: u64) {
    cx.background_executor().timer(Duration::from_millis(ms)).await;
}

/// Waits up to `ms` for `cond`.
async fn until(cx: &Cx, ms: u64, mut cond: impl FnMut() -> bool) -> bool {
    let t = Instant::now();
    while t.elapsed() < Duration::from_millis(ms) {
        if cond() {
            return true;
        }
        wait(cx, 50).await;
    }
    cond()
}

async fn prompt(cx: &Cx, e: &Engine) -> bool {
    let ok = until(cx, 15000, || e.at_prompt()).await;
    step(&format!("prompt pid {} {ok}", e.pid()));
    ok
}

/// A step of a smoke, in nook.log (where a stuck smoke stopped).
fn step(what: &str) {
    nook::app::log(&format!("smoke: {what}"));
}

fn has_row(e: &Engine, want: &str) -> bool {
    e.screen_text().iter().any(|r| r == want)
}

pub fn start(ws: WeakEntity<Workspace>, window: &mut Window, cx: &mut App) {
    let Some(name) = smoke::name() else { return };
    window
        .spawn(cx, async move |cx| {
            let first = ws.read_with(cx, |w, _| w.focused().and_then(|id| w.engine(id).map(|e| (id, e)))).ok().flatten();
            let Some((id, e)) = first else {
                smoke::check(false, "no first pane");
                return smoke::done();
            };
            // Screenshots and measuring runs aside, a smoke writes settings, workspaces and pictures: only in a folder
            // regress.ps1 made for it.
            let looks = name.starts_with("look") || name == "ime-mid" || name.starts_with("idle");
            if !looks && !isolated() {
                return smoke::done();
            }
            match name {
                "echo" => echo(cx, &e).await,
                "ime" => ime(cx, &ws, id, &e).await,
                "latency" => latency(cx, &e).await,
                "flood" => flood(cx, &e).await,
                "exit" => exit(cx, &e).await,
                "tabs" => tabs(cx, &ws, id).await,
                "procmon" => procmon(cx, &ws, id).await,
                "programs" => programs(cx, &ws, id).await,
                "branch" => branch(cx, &ws, id).await,
                "churn" => churn(cx, &ws, &e).await,
                "stream" => stream(cx, &ws, id).await,
                "mem" => mem(cx, &ws, &e).await,
                "ui" => ui(cx, &ws, &e).await,
                "links" => links(cx, &ws, id, &e).await,
                "settings" => settings(cx, &ws, id, &e).await,
                "workspaces-a" => workspaces_a(cx, &ws, &e).await,
                "agents" => agents(cx, &ws, &e).await,
                "agent-fail" => agent_fail(cx, &ws, &e).await,
                "accounts" => accounts_smoke(cx, &ws, id, &e).await,
                "chips" => chips_smoke(cx, &ws, &e).await,
                "switch" => switch_smoke(cx, &ws, id, &e).await,
                "shell-agent" => shell_agent_smoke(cx, &ws, id, &e).await,
                // Not in the company build (crate::COMPANY): resets, shots, pipeline; it has its own "company". Left
                // out by cfg, not by the constant: a smoke's code after an await stays in this future otherwise.
                #[cfg(not(feature = "company"))]
                "resets" => resets_smoke(cx, &ws, &e).await,
                "themes" => themes(cx, &ws, &e).await,
                "wallpaper" => wallpaper(cx, &ws, &e).await,
                "pane-look" => pane_look(cx, &ws, &e).await,
                "palette" => palette(cx, &ws, &e).await,
                "settings-win" => settings_win(cx, &ws, &e).await,
                #[cfg(not(feature = "company"))]
                "shots" => shots(cx, &ws, &e).await,
                "chat" => chat(cx, &ws, &e).await,
                #[cfg(not(feature = "company"))]
                "pipeline" => pipeline(cx, &ws, &e).await,
                #[cfg(not(feature = "company"))]
                "talk" => talk_smoke(cx, &ws, &e).await,
                #[cfg(not(feature = "company"))]
                "tracks" => tracks_smoke(cx, &ws, id, &e).await,
                #[cfg(not(feature = "company"))]
                "orchestration" => orchestration_smoke(cx, &ws, &e).await,
                // This PC's own sessions, for a picture (reads today's part of their logs).
                #[cfg(not(feature = "company"))]
                "look-tracks-settings" => {
                    act(cx, &ws, |w, win, cx| {
                        win.resize(gpui::size(gpui::px(1100.), gpui::px(1040.)));
                        w.open_settings(Some("orchestration"), win, cx)
                    });
                    return;
                }
                #[cfg(not(feature = "company"))]
                "look-tracks" | "look-tracks-one" => {
                    tracks_style(if smoke::name() == Some("look-tracks") { "today" } else { "one" });
                    wait(cx, 1000).await;
                    act(cx, &ws, |w, win, cx| {
                        win.resize(gpui::size(gpui::px(1500.), gpui::px(1000.)));
                        w.run(Action::ToggleTracks, win, cx)
                    });
                    return;
                }
                #[cfg(feature = "company")]
                "company" => company(cx, &ws, &e).await,
                #[cfg(not(feature = "company"))]
                "pipeline-idle-typing" | "pipeline-idle-still" => {
                    // Open on a room with someone typing (g) or without (a), then nothing: what the typing minutes
                    // and the panel cost while idle (scripts\measure.ps1).
                    prompt(cx, &e).await;
                    act(cx, &ws, |w, win, cx| w.toggle_pipeline(Some(true), win, cx));
                    until(cx, 5000, || read(cx, &ws, |w| w.pipe_state().rows.len()).unwrap_or(0) > 0).await;
                    let room = if name.ends_with("typing") { "g" } else { "a" };
                    act(cx, &ws, |w, win, cx| w.pipe_view(Some(room.into()), win, cx));
                    return;
                }
                "workspaces-b" => workspaces_b(cx, &ws, &e).await,
                // For a screenshot: a second tab, then three panes, left on screen until the timeout.
                "look" => return look(cx, &ws).await,
                // For a screenshot: 가나다라, the cursor back before 다, ㄱ being composed there (held).
                "ime-mid" => return ime_mid(cx, &ws, id, &e).await,
                // For screenshots of step 3, held: the find bar and a tab being renamed; the pane menu and notices;
                // the shortcut list.
                "look-find" | "look-menu" | "look-keys" => return look_ui(cx, &ws, &e, name).await,
                // For a screenshot: Ctrl held over a link (underlined).
                "look-link" => return look_link(cx, &ws, id, &e).await,
                // For screenshots: two workspaces, home; the wide sidebar with tabs.
                "look-home" | "look-wide" => return look_spaces(cx, &ws, &e, name).await,
                // For screenshots with fake agents: their tabs, chips and the wide sidebar; then home.
                "look-agents" | "look-agents-home" => return look_agents(cx, &ws, &e, name).await,
                // For screenshots: the palette searching "ㅂㅎ", the theme panel.
                // Output without end (measure.ps1-style soak: memory must level off at the scrollback's size).
                "idle-soak" => {
                    prompt(cx, &e).await;
                    e.write(b"while ($true) { Get-ChildItem C:\\Windows\\System32 -Name | Select-Object -First 400 }\r");
                    return;
                }
                "look-palette" => {
                    prompt(cx, &e).await;
                    act(cx, &ws, |w, win, cx| w.toggle_palette(true, win, cx));
                    act(cx, &ws, |w, _, cx| w.palette_type("ㅂㅎ", cx));
                    return;
                }
                "look-chat" => {
                    prompt(cx, &e).await;
                    act(cx, &ws, |w, win, cx| w.chat_demo(win, cx));
                    return;
                }
                "look-theme" => {
                    prompt(cx, &e).await;
                    act(cx, &ws, |w, win, cx| w.toggle_theme_panel(win, cx));
                    return;
                }
                // For screenshots of the settings window on the page NOOK_SMOKE_SECTION (settings.toml as found in the
                // data folder: a copy of someone's own, say; nothing is written).
                "look-settings" => {
                    prompt(cx, &e).await;
                    let section = nook::paths::env("NOOK_SMOKE_SECTION").map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                    let id = crate::workspace::settings_section_id(&section);
                    act(cx, &ws, |w, win, cx| w.open_settings(id, win, cx));
                    return;
                }
                // For screenshots of a pipeline log (NOOK_PIPELINE_EVENTS: a copy, e.g. of the real one): the list, or
                // the room at NOOK_SMOKE_ROOM (its place in the list, 0 = newest).
                #[cfg(not(feature = "company"))]
                "look-pipe" => {
                    prompt(cx, &e).await;
                    act(cx, &ws, |w, win, cx| w.toggle_pipeline(Some(true), win, cx));
                    until(cx, 5000, || read(cx, &ws, |w| w.pipe_state().rows.len()).unwrap_or(0) > 0).await;
                    let at = nook::paths::env("NOOK_SMOKE_ROOM").and_then(|v| v.to_string_lossy().parse::<usize>().ok());
                    if let Some(id) = at.and_then(|i| read(cx, &ws, |w| w.pipe_state().rows.get(i).map(|r| r.0.clone())).flatten()) {
                        act(cx, &ws, |w, win, cx| w.pipe_view(Some(id), win, cx));
                    }
                    return;
                }
                // idle and others: run until the timeout (measuring from outside).
                _ => return,
            }
            smoke::done();
        })
        .detach();
}

/// Type an ASCII and a Korean command once the prompt shows; both output rows appear.
async fn echo(cx: &Cx, e: &Arc<Engine>) {
    log(if prompt(cx, e).await { "prompt" } else { "no prompt" });
    e.write("Write-Output ('mine' + '-native ok')\r".as_bytes());
    e.write("Write-Output ('한글' + ' 출력 ok')\r".as_bytes());
    until(cx, 10000, || has_row(e, "mine-native ok") && has_row(e, "한글 출력 ok")).await;
    smoke::check(has_row(e, "mine-native ok"), "ASCII output row missing");
    smoke::check(has_row(e, "한글 출력 ok"), "Korean output row missing");
}

/// What the Windows IME does for 한글, through the view's input handler: 한 composed (ㅎ, 하, 한) and held on screen for
/// 4 s (for a screenshot), committed, then 글 the same way, inside `Write-Output '…'`: the row is exactly 한글.
async fn ime(cx: &mut Cx, ws: &WeakEntity<Workspace>, id: PaneId, e: &Arc<Engine>) {
    prompt(cx, e).await;
    let Some(view) = ws.read_with(cx, |w, _| w.view(id)).ok().flatten() else { return smoke::check(false, "no view") };
    e.write(b"Write-Output '");
    for (marks, done, hold) in [(["ㅎ", "하", "한"], "한", 4000), (["ㄱ", "그", "글"], "글", 0)] {
        for m in marks {
            let _ = view.update_in(cx, |v, window, cx| v.replace_and_mark_text_in_range(None, m, None, window, cx));
            wait(cx, 80).await;
        }
        wait(cx, hold).await;
        let _ = view.update_in(cx, |v, window, cx| v.replace_text_in_range(None, done, window, cx));
    }
    e.write(b"'\r");
    until(cx, 5000, || has_row(e, "한글")).await;
    let rows = e.screen_text();
    smoke::check(rows.iter().any(|r| r == "한글"), "committed 한글 row missing");
    smoke::check(!rows.iter().any(|r| r.contains('ㅎ') || r.contains('ㄱ')), "a composing jamo reached the shell");
    // The keyboard leaves mid-syllable: the syllable goes to this shell as typed, once.
    let _ = view.update_in(cx, |v, window, cx| window.focus(v.focus_handle(), cx));
    wait(cx, 100).await;
    e.write("Write-Output '안".as_bytes());
    for m in ["ㄴ", "녀", "녕"] {
        let _ = view.update_in(cx, |v, window, cx| v.replace_and_mark_text_in_range(None, m, None, window, cx));
        wait(cx, 80).await;
    }
    let _ = view.update_in(cx, |_, window, cx| window.blur(cx));
    wait(cx, 300).await;
    e.write(b"'\r");
    until(cx, 5000, || has_row(e, "안녕")).await;
    smoke::check(has_row(e, "안녕"), "a syllable left on blur did not reach the shell");
    // A shortcut mid-syllable (Ctrl+Shift+T, a new tab): the syllable goes to the shell first, then the tab opens.
    let _ = view.update_in(cx, |v, window, cx| window.focus(v.focus_handle(), cx));
    wait(cx, 100).await;
    prompt(cx, e).await;
    e.write("Write-Output '가".as_bytes());
    for m in ["ㄴ", "나"] {
        let _ = view.update_in(cx, |v, window, cx| v.replace_and_mark_text_in_range(None, m, None, window, cx));
        wait(cx, 80).await;
    }
    let tabs = read(cx, ws, |w| w.tab_titles().len()).unwrap_or(0);
    key_mods(cx, "t", true, false, true);
    wait(cx, 300).await;
    smoke::check(read(cx, ws, |w| w.tab_titles().len()).unwrap_or(0) == tabs + 1, "Ctrl+Shift+T mid-syllable opened no tab");
    let first = read(cx, ws, |w| w.tab_titles()[0].0).unwrap();
    act(cx, ws, |w, win, cx| w.activate_id(first, win, cx));
    e.write(b"'\r");
    until(cx, 5000, || has_row(e, "가나")).await;
    smoke::check(has_row(e, "가나"), "the syllable before a shortcut did not reach the shell");
}

/// Keys typed one by one, each timed until its echo moves the cursor (ConPTY round trip and parsing). (median, max)
async fn echo_times(cx: &Cx, e: &Arc<Engine>, n: usize) -> Option<(f64, f64)> {
    let e = Arc::clone(e);
    let (tx, rx) = futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let mut times = Vec::new();
        for i in 0..n {
            let ch = (b'a' + (i % 26) as u8) as char;
            let before = e.cursor_col();
            let t0 = Instant::now();
            e.write(ch.to_string().as_bytes());
            while e.cursor_col() == before && t0.elapsed() < Duration::from_secs(2) {
                std::thread::sleep(Duration::from_micros(100));
            }
            if e.cursor_col() == before {
                break;
            }
            times.push(t0.elapsed().as_secs_f64() * 1000.);
            std::thread::sleep(Duration::from_millis(30));
        }
        e.write(b"\x15");
        times.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let _ = tx.send((times.len() == n).then(|| (times[times.len() / 2], times[times.len() - 1])));
    });
    let _ = cx;
    rx.await.ok().flatten()
}

async fn latency(cx: &Cx, e: &Arc<Engine>) {
    prompt(cx, e).await;
    wait(cx, 500).await;
    match echo_times(cx, e, 30).await {
        Some((median, max)) => {
            log(&format!("latency median {median:.2} ms, max {max:.2} ms"));
            smoke::set("echo_median_ms", median);
            smoke::set("echo_max_ms", max);
            smoke::check(median <= 2.0, format!("echo median {median:.2} ms > 2 ms"));
        }
        None => smoke::check(false, "a key without echo"),
    }
}

/// The shell prints about 10 MB (10,240 lines of 1,023 characters), then a marker: Enter to marker on screen.
async fn flood(cx: &Cx, e: &Arc<Engine>) {
    if !prompt(cx, e).await {
        return smoke::check(false, "no prompt");
    }
    let t0 = Instant::now();
    e.write(b"$s = 'x' * 1023; 1..10240 | ForEach-Object { $s }; Write-Output ('flood' + '-done')\r");
    until(cx, 120000, || has_row(e, "flood-done")).await;
    let secs = t0.elapsed().as_secs_f64();
    if !has_row(e, "flood-done") {
        return smoke::check(false, format!("no end marker after {secs:.0} s"));
    }
    smoke::set("flood_10mb_s", secs);
    smoke::check(secs <= 1.2, format!("10 MB took {secs:.2} s (> 1.2 s)"));
}

/// `exit 7`: the pane stays (close_on_exit "success") with the ended banner; the PTY threads are all gone.
async fn exit(cx: &Cx, e: &Arc<Engine>) {
    prompt(cx, e).await;
    e.write(b"exit 7\r");
    until(cx, 10000, || e.exited()).await;
    let banner = "[종료됨 7 · Enter로 닫기]";
    until(cx, 3000, || has_row(e, banner)).await;
    wait(cx, 2000).await;
    smoke::check(e.exited(), "the shell is still running");
    smoke::check(e.exit_code.load(std::sync::atomic::Ordering::Acquire) == 7, "exit code is not 7");
    smoke::check(has_row(e, banner), "no ended banner");
    let threads = nook::pty::live_threads();
    smoke::check(threads == [0, 0, 0, 0], format!("PTY threads left: {threads:?}"));
}

/// Runs `f` on the workspace in its window.
fn act<R>(cx: &mut Cx, ws: &WeakEntity<Workspace>, f: impl FnOnce(&mut Workspace, &mut Window, &mut gpui::Context<Workspace>) -> R) -> Option<R> {
    // Through this window's handle (WeakEntity::update_in looks the window up by what was rendered last).
    let ws = ws.upgrade()?;
    cx.update(|window, app| ws.update(app, |w, cx| f(w, window, cx))).ok()
}

fn read<R>(cx: &Cx, ws: &WeakEntity<Workspace>, f: impl FnOnce(&Workspace) -> R) -> Option<R> {
    ws.read_with(cx, |w, _| f(w)).ok()
}

/// mine's tabs smoke.
async fn tabs(cx: &mut Cx, ws: &WeakEntity<Workspace>, first: PaneId) {
    let eng = |cx: &Cx, id: PaneId| read(cx, ws, |w| w.engine(id)).flatten();
    let first_e = eng(cx, first).unwrap();
    prompt(cx, &first_e).await;
    step("new tab");
    let Some(t2first) = act(cx, ws, |w, win, cx| w.new_tab(win, cx)).flatten() else { return smoke::check(false, "no second tab") };
    step("new tab done");
    prompt(cx, &eng(cx, t2first).unwrap()).await;
    let right = act(cx, ws, |w, win, cx| w.split_focused(Dir::Row, win, cx)).flatten().unwrap();
    prompt(cx, &eng(cx, right).unwrap()).await;
    let bottom = act(cx, ws, |w, win, cx| w.split_focused(Dir::Col, win, cx)).flatten().unwrap();
    prompt(cx, &eng(cx, bottom).unwrap()).await;
    // The new shells settle at their laid-out size.
    wait(cx, 300).await;
    let (panes, tabs) = read(cx, ws, |w| (w.panes.len(), w.tabs.len())).unwrap();
    smoke::check(panes == 4, format!("panes {panes} != 4"));
    smoke::check(tabs == 2, format!("tabs {tabs} != 2"));
    let cols = |cx: &Cx, id| eng(cx, id).map_or(0, |e| e.size().0);
    smoke::check(cols(cx, right) < cols(cx, first), format!("split pane is not narrower: {} vs {}", cols(cx, right), cols(cx, first)));
    for (i, p) in [first, t2first, right, bottom].into_iter().enumerate() {
        let e = eng(cx, p).unwrap();
        let word = format!("mine{i}ok");
        e.write(format!("echo {word}\r").as_bytes());
        let found = until(cx, 8000, || has_row(&e, &word)).await;
        smoke::check(found, format!("pane {p}: no \"{word}\" in output"));
    }
    act(cx, ws, |w, win, cx| w.run(Action::Focus(Side::Left), win, cx));
    smoke::check(read(cx, ws, |w| w.focused()).flatten() == Some(t2first), "focus-left from the bottom-right pane reaches the left pane");
    let ratio = |cx: &Cx| read(cx, ws, |w| w.active_tab().and_then(|t| t.root.ratio())).flatten().unwrap_or(0.);
    let before = ratio(cx);
    act(cx, ws, |w, win, cx| w.run(Action::Resize(Side::Right), win, cx));
    smoke::check(ratio(cx) > before, "resize-right grew the left pane");
    act(cx, ws, |w, win, cx| w.run(Action::Focus(Side::Right), win, cx));
    let f = read(cx, ws, |w| w.focused()).flatten();
    smoke::check(f == Some(right) || f == Some(bottom), "focus-right went back to the right column");

    eng(cx, bottom).unwrap().write(b"exit\r");
    let closed = until(cx, 8000, || read(cx, ws, |w| !w.panes.contains_key(&bottom)).unwrap_or(false)).await;
    smoke::check(closed, "exit closed its pane");
    let panes = read(cx, ws, |w| w.panes.len()).unwrap();
    smoke::check(panes == 3, format!("panes {panes} != 3 after exit"));

    let active = |cx: &Cx| read(cx, ws, |w| w.active).flatten();
    act(cx, ws, |w, win, cx| w.run(Action::NextTab, win, cx));
    smoke::check(active(cx) == Some(0), "next-tab wrapped to the first tab");
    act(cx, ws, |w, win, cx| w.run(Action::Tab(9), win, cx));
    smoke::check(active(cx) == Some(1), "tab-9 is the last tab");
    act(cx, ws, |w, win, cx| w.run(Action::Home, win, cx));
    act(cx, ws, |w, win, cx| w.run(Action::NextTab, win, cx));
    smoke::check(active(cx) == Some(0), "next-tab from home: the first tab");
    act(cx, ws, |w, win, cx| w.run(Action::Home, win, cx));
    act(cx, ws, |w, win, cx| w.run(Action::PrevTab, win, cx));
    smoke::check(active(cx) == Some(1), "prev-tab from home: the last tab");
    // Every shell ends while home is in front: the tabs go, home stays, no new shell.
    act(cx, ws, |w, win, cx| w.run(Action::Home, win, cx));
    let all: Vec<Arc<Engine>> = read(cx, ws, |w| w.panes.values().map(|p| Arc::clone(&p.engine)).collect()).unwrap();
    for e in &all {
        e.write(b"exit\r");
    }
    let gone = until(cx, 8000, || read(cx, ws, |w| w.tabs.is_empty() && w.panes.is_empty()).unwrap_or(false)).await;
    let (tabs, panes, home) = read(cx, ws, |w| (w.tabs.len(), w.panes.len(), w.active.is_none())).unwrap();
    smoke::check(gone && home, format!("all closed behind home: tabs {tabs}, panes {panes}, home {home}"));
    smoke::set("tabs", tabs as u64);
    smoke::set("panes", panes as u64);
}

fn stat_of(cx: &Cx, ws: &WeakEntity<Workspace>, id: PaneId) -> Option<(Option<f64>, String)> {
    read(cx, ws, |w| w.panes.get(&id).and_then(|p| p.stat.clone()))
        .flatten()
        .map(|(cpu, mem)| (cpu.and_then(|c| c.trim_end_matches('%').parse::<f64>().ok()), mem))
}

/// mine's procmon smoke.
async fn procmon(cx: &mut Cx, ws: &WeakEntity<Workspace>, first: PaneId) {
    let e = read(cx, ws, |w| w.engine(first)).flatten().unwrap();
    prompt(cx, &e).await;
    let idle_ok = until(cx, 12000, || stat_of(cx, ws, first).is_some_and(|(c, _)| c.is_some_and(|c| c < 1.))).await;
    let idle = stat_of(cx, ws, first);
    e.write(b"$e=[DateTime]::Now.AddSeconds(8); while([DateTime]::Now -lt $e){}\r");
    let t0 = Instant::now();
    let busy = until(cx, 9000, || stat_of(cx, ws, first).is_some_and(|(c, _)| c.is_some_and(|c| c >= 1.))).await;
    smoke::set("busy_after_ms", t0.elapsed().as_millis() as u64);
    let second = act(cx, ws, |w, win, cx| w.new_tab(win, cx)).flatten().unwrap();
    prompt(cx, &read(cx, ws, |w| w.engine(second)).flatten().unwrap()).await;
    let got2 = until(cx, 8000, || stat_of(cx, ws, second).is_some_and(|(c, _)| c.is_some())).await;
    let mem_ok = idle.as_ref().is_some_and(|(_, m)| {
        let num = m.trim_end_matches("MB").trim_end_matches("GB");
        (m.ends_with("MB") || m.ends_with("GB")) && num.parse::<f64>().is_ok()
    });
    smoke::set("idle", format!("{idle:?}"));
    smoke::set("second", format!("{:?}", stat_of(cx, ws, second)));
    smoke::check(idle_ok, "never idle under 1 %");
    smoke::check(busy, "a busy loop did not show");
    smoke::check(got2, "the second tab got no CPU figure");
    smoke::check(mem_ok, format!("memory text: {idle:?}"));
}

/// The window as a picture in NOOK_SMOKE_SHOTS, to look at after a run.
async fn snap(cx: &mut Cx, ws: &WeakEntity<Workspace>, name: &str) {
    let Some(dir) = nook::paths::env("NOOK_SMOKE_SHOTS").map(std::path::PathBuf::from) else { return };
    let Some(hwnd) = act(cx, ws, |_, win, _| crate::hwnd_of(win).map(|h| h as isize)).flatten() else { return };
    wait(cx, 400).await;
    let Some((w, h, mut px)) = cx.background_executor().spawn(async move { nook::instance::capture(hwnd) }).await else { return };
    for p in px.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
        p[3] = 255;
    }
    let _ = std::fs::create_dir_all(&dir);
    if let Some(img) = image::RgbaImage::from_raw(w, h, px) {
        let _ = img.save(dir.join(format!("{name}.png")));
    }
}

/// What the PowerShell in a pane types once: `run <command line> <outside>` starts a program with a hidden console of
/// its own, out of the pane's job when `outside` (as agy starts itself), and says its pid.
const RUN: &str = "Add-Type -Name K -Namespace W -MemberDefinition '[DllImport(\"kernel32.dll\",CharSet=CharSet.Unicode)] public static extern bool CreateProcessW(IntPtr a,System.Text.StringBuilder c,IntPtr p,IntPtr t,bool i,uint f,IntPtr e,IntPtr d,byte[] s,byte[] r); [DllImport(\"kernel32.dll\")] public static extern bool CloseHandle(IntPtr h);'; function run($c,[bool]$o){ $s=New-Object byte[] 104; $s[0]=104; $r=New-Object byte[] 24; $f=0x08000000; if($o){$f=0x09000000}; if([W.K]::CreateProcessW(0,[Text.StringBuilder]$c,0,0,$false,$f,0,0,$s,$r)){ [void][W.K]::CloseHandle([IntPtr][BitConverter]::ToInt64($r,0)); [void][W.K]::CloseHandle([IntPtr][BitConverter]::ToInt64($r,8)); [BitConverter]::ToInt32($r,16) } }\r";

/// A program with a window, and one it started that opens its own once the file `flag` is there (its pid in `flag`.pid).
const WINDOWS: &str = r#"param([switch]$child,$flag)
Add-Type -AssemblyName System.Windows.Forms
if($child){ while(!(Test-Path $flag)){ Start-Sleep -Milliseconds 50 } } else {
  $i=New-Object Diagnostics.ProcessStartInfo 'powershell.exe',"-NoProfile -ExecutionPolicy Bypass -File `"$PSCommandPath`" -child -flag `"$flag`""
  $i.UseShellExecute=$false; $i.CreateNoWindow=$true
  [IO.File]::WriteAllText("$flag.pid",[string][Diagnostics.Process]::Start($i).Id)
}
$f=New-Object Windows.Forms.Form; [void]$f.ShowDialog()
"#;

/// Starts a ping that lives on after its pane from the shell of `e` (`RUN` typed there before): its pid and start.
async fn stray(cx: &mut Cx, e: &Engine, word: &str) -> Option<(u32, u64)> {
    e.write(format!("'{word} '+(run 'ping -n 90 127.0.0.1' $true)\r").as_bytes());
    let pid = |e: &Engine| e.screen_text().iter().find_map(|r| r.strip_prefix(word).and_then(|p| p.trim().parse::<u32>().ok()));
    until(cx, 20000, || pid(e).is_some()).await;
    pid(e).and_then(|p| Some((p, nook::procmon::started_at(p)?)))
}

async fn programs(cx: &mut Cx, ws: &WeakEntity<Workspace>, first: PaneId) {
    type Rows = Vec<(String, usize, Vec<u16>, bool)>;
    let rows = |cx: &Cx| -> Rows { read(cx, ws, |w| w.programs_state()).flatten().unwrap_or_default() };
    let modal = |cx: &Cx| read(cx, ws, |w| w.overlay_state().1).flatten();
    let shut = |cx: &Cx| read(cx, ws, |w| w.programs_state().is_none()).unwrap_or(false);
    let e = read(cx, ws, |w| w.engine(first)).flatten().unwrap();
    prompt(cx, &e).await;
    smoke::check(until(cx, 12000, || stat_of(cx, ws, first).is_some()).await, "no CPU and memory chip");
    wait(cx, 200).await;

    // The chip opens it: the shell alone, held. Esc closes it, and the chip does again.
    let Some(chip) = read(cx, ws, |w| w.stat_box(first)).flatten() else { return smoke::check(false, "the chip was not drawn") };
    click(cx, chip.center(), MouseButton::Left, 1, false);
    smoke::check(until(cx, 3000, || !rows(cx).is_empty()).await, "the chip opened no list");
    let got = rows(cx);
    smoke::check(got.len() == 1 && got[0].3, format!("an idle shell's list {got:?}"));
    wait(cx, 100).await;
    key(cx, "escape", false);
    smoke::check(shut(cx), "Esc did not close the list");
    click(cx, chip.center(), MouseButton::Left, 1, false);
    until(cx, 3000, || !rows(cx).is_empty()).await;
    wait(cx, 100).await;
    click(cx, chip.center(), MouseButton::Left, 1, false);
    smoke::check(shut(cx), "the chip did not close its list");
    // The sidebar moves the chip: the list does not stay behind.
    click(cx, chip.center(), MouseButton::Left, 1, false);
    smoke::check(until(cx, 3000, || !rows(cx).is_empty()).await, "the chip opened no list again");
    act(cx, ws, |w, win, cx| w.toggle_sidebar(win, cx));
    smoke::check(shut(cx), "the sidebar left the list where the chip was");
    act(cx, ws, |w, win, cx| w.toggle_sidebar(win, cx));

    // An open port, five of one name in the job and one outside it.
    e.write(RUN.as_bytes());
    e.write(b"$l=[Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback,0);$l.Start();1..5|%{run 'ping -n 90 127.0.0.1' $false}|Out-Null;run 'ping -n 90 127.0.0.1' $true;run 'waitfor MineSmokeNever /t 90' $false;'port '+$l.LocalEndpoint.Port\r");
    let port = |e: &Engine| e.screen_text().iter().find_map(|r| r.strip_prefix("port ").and_then(|p| p.trim().parse::<u16>().ok()));
    smoke::check(until(cx, 20000, || port(&e).is_some()).await, "the test programs did not start");
    let port = port(&e).unwrap_or_default();
    act(cx, ws, |w, win, cx| w.run_command("programs", win, cx));
    until(cx, 3000, || !rows(cx).is_empty()).await;
    let got = rows(cx);
    smoke::set("rows", format!("{got:?}"));
    smoke::check(got.first().is_some_and(|r| r.3 && r.2 == [port]), format!("the shell's open port {port}: {got:?}"));
    let find = |rows: &Rows, name: &str| rows.iter().find(|r| r.0.eq_ignore_ascii_case(name)).map(|r| r.1);
    smoke::check(find(&got, "ping.exe") == Some(6), format!("six pings are not one row: {got:?}"));
    snap(cx, ws, "programs-list").await;

    // Ending asks first; no keeps it, yes ends that one and the list says so.
    act(cx, ws, |w, win, cx| w.end_named("waitfor.exe", win, cx));
    smoke::check(modal(cx).is_some_and(|t| t.contains("waitfor.exe")), format!("ending asked {:?}", modal(cx)));
    snap(cx, ws, "programs-ask").await;
    key(cx, "escape", false);
    wait(cx, 300).await;
    smoke::check(modal(cx).is_none() && find(&rows(cx), "waitfor.exe") == Some(1), "no ended it, or closed the list");
    act(cx, ws, |w, win, cx| w.end_named("waitfor.exe", win, cx));
    key(cx, "enter", false);
    smoke::check(until(cx, 5000, || !rows(cx).is_empty() && find(&rows(cx), "waitfor.exe").is_none()).await, format!("still there: {:?}", rows(cx)));
    smoke::check(find(&rows(cx), "ping.exe") == Some(6), "more than the one picked ended");
    act(cx, ws, |w, win, cx| w.end_named("ping.exe", win, cx));
    smoke::check(modal(cx).is_some_and(|t| t.contains("6개")), format!("ending a pile asked {:?}", modal(cx)));
    key(cx, "enter", false);
    smoke::check(until(cx, 5000, || rows(cx).len() == 1).await, format!("the pile is still there: {:?}", rows(cx)));
    // The shell cannot be ended from it.
    act(cx, ws, |w, win, cx| w.end_named(&got[0].0, win, cx));
    smoke::check(modal(cx).is_none(), "the shell was offered to be ended");
    act(cx, ws, |w, win, cx| w.run_command("programs", win, cx));

    // A pane closed over a program that lives on: it closes at once, then a notice; its button ends it. (Nothing here
    // looks at its programs before it closes.)
    let runs = |p: Option<(u32, u64)>| p.is_some_and(|(pid, at)| nook::procmon::started_at(pid) == Some(at));
    let Some(second) = act(cx, ws, |w, win, cx| w.new_tab(win, cx)).flatten() else { return smoke::check(false, "no second tab") };
    let e2 = read(cx, ws, |w| w.engine(second)).flatten().unwrap();
    prompt(cx, &e2).await;
    e2.write(RUN.as_bytes());
    let left = stray(cx, &e2, "left").await;
    act(cx, ws, |w, win, cx| w.close_pane(second, win, cx));
    smoke::check(runs(left), format!("the test program did not start: {left:?}"));
    smoke::check(read(cx, ws, |w| w.engine(second).is_none()).unwrap_or(false) && modal(cx).is_none(), "the pane did not close at once");

    // The window's question names it already, with a third button; Tab goes round the three.
    let t = Instant::now();
    let closes = act(cx, ws, |w, win, cx| w.should_close(win, cx)).unwrap_or(true);
    smoke::set("close_question_ms", t.elapsed().as_millis() as u64);
    use crate::workspace::Choice;
    let (also, at) = read(cx, ws, |w| w.modal_choice()).unwrap();
    smoke::check(!closes && also.is_some() && at == Choice::Yes, format!("the window's question: closes {closes}, {also:?}, {at:?}"));
    snap(cx, ws, "programs-window").await;
    let mut round = Vec::new();
    for (k, shift) in [("tab", false), ("tab", false), ("tab", false), ("left", false), ("tab", true), ("right", false)] {
        key(cx, k, shift);
        round.push(read(cx, ws, |w| w.modal_choice().1).unwrap());
    }
    smoke::check(round == [Choice::No, Choice::Also, Choice::Yes, Choice::Also, Choice::No, Choice::Also], format!("the buttons went {round:?}"));
    key(cx, "escape", false);
    smoke::check(modal(cx).is_none() && runs(left), "Esc on the window's question");

    let notes = |cx: &Cx| read(cx, ws, |w| w.overlay_state().2).unwrap_or_default();
    smoke::check(until(cx, 9000, || !notes(cx).is_empty()).await, "no notice about what the closed pane left");
    smoke::set("notice", format!("{:?}", notes(cx)));
    smoke::check(notes(cx).len() == 1 && notes(cx)[0].eq_ignore_ascii_case("ping.exe"), format!("the notice says {:?}", notes(cx)));
    snap(cx, ws, "programs-left").await;
    // While the notice is up the window still asks about it.
    act(cx, ws, |w, win, cx| w.should_close(win, cx));
    smoke::check(read(cx, ws, |w| w.modal_choice().0.is_some()).unwrap_or(false), "the window's question forgot the notice");
    key(cx, "escape", false);
    smoke::check(act(cx, ws, |w, _, cx| w.answer_left_behind(true, cx)).unwrap_or(false), "the notice has no button");
    smoke::check(until(cx, 5000, || !runs(left)).await, "the notice's button ended nothing");
    // A pane that leaves nothing says nothing.
    let Some(third) = act(cx, ws, |w, win, cx| w.new_tab(win, cx)).flatten() else { return smoke::check(false, "no third tab") };
    prompt(cx, &read(cx, ws, |w| w.engine(third)).flatten().unwrap()).await;
    act(cx, ws, |w, win, cx| w.close_pane(third, win, cx));
    wait(cx, 5000).await;
    smoke::check(notes(cx).is_empty(), format!("a notice about nothing: {:?}", notes(cx)));

    // 그대로 두기: the window does not ask about it again.
    let Some(leaves) = act(cx, ws, |w, win, cx| w.new_tab(win, cx)).flatten() else { return smoke::check(false, "no tab to leave one") };
    let e5 = read(cx, ws, |w| w.engine(leaves)).flatten().unwrap();
    prompt(cx, &e5).await;
    e5.write(RUN.as_bytes());
    let kept = stray(cx, &e5, "kept").await;
    act(cx, ws, |w, win, cx| w.close_pane(leaves, win, cx));
    smoke::check(until(cx, 9000, || !notes(cx).is_empty()).await && runs(kept), format!("no notice about {kept:?}"));
    act(cx, ws, |w, _, cx| w.answer_left_behind(false, cx));
    let closes = act(cx, ws, |w, win, cx| w.should_close(win, cx)).unwrap_or(false);
    smoke::check(closes && modal(cx).is_none() && runs(kept), format!("asked again about what is to be left: {:?}", modal(cx)));
    if let Some((pid, _)) = kept.filter(|_| runs(kept)) {
        let _ = std::process::Command::new("taskkill.exe").args(["/F", "/PID", &pid.to_string()]).stdout(std::process::Stdio::null()).status();
    }

    // Asked to end a program that has a window, what it started opens one of its own: that one stays, and it is said.
    let dir = nook::paths::data_dir();
    let (script, flag) = (dir.join("windows.ps1"), dir.join("windows.flag"));
    let told = dir.join("windows.flag.pid");
    let _ = (std::fs::remove_file(&flag), std::fs::remove_file(&told));
    std::fs::write(&script, WINDOWS).unwrap();
    e.write(format!("'editor '+(run 'powershell -NoProfile -ExecutionPolicy Bypass -File \"{}\" -flag \"{}\"' $false)\r", script.display(), flag.display()).as_bytes());
    let editor = |e: &Engine| e.screen_text().iter().find_map(|r| r.strip_prefix("editor ").and_then(|p| p.trim().parse::<u32>().ok()));
    until(cx, 5000, || editor(&e).is_some() && told.is_file()).await;
    let child = std::fs::read_to_string(&told).ok().and_then(|p| p.trim().parse::<u32>().ok());
    let (Some(editor), Some(child)) = (editor(&e), child) else { return smoke::check(false, "the program with a window did not start") };
    let of = nook::procs::Of { job: e.job().unwrap(), root: e.pid(), agent_pane: false, agent: None };
    let window = |pid: u32| nook::procs::list(&nook::procs::Look::now(), &of).into_iter().find(|p| p.pid == pid).map(|p| (p.window(), p.windowed()));
    smoke::check(until(cx, 20000, || window(editor) == Some((true, true)) && window(child) == Some((false, true))).await, format!("no window: {:?} {:?}", window(editor), window(child)));
    act(cx, ws, |w, win, cx| w.run_command("programs", win, cx));
    until(cx, 3000, || rows(cx).len() > 1).await;
    act(cx, ws, |w, win, cx| w.end_pid(editor, win, cx));
    smoke::check(modal(cx).is_some(), "no question about the program with a window");
    std::fs::write(&flag, "").unwrap();
    smoke::check(until(cx, 20000, || window(child) == Some((true, true))).await, "the second window did not open");
    act(cx, ws, |w, win, cx| w.choose(Choice::Yes, win, cx));
    smoke::check(until(cx, 5000, || window(editor).is_none()).await, "the program with a window was not ended");
    smoke::check(until(cx, 3000, || notes(cx).iter().any(|n| n.contains("끝내지 않았어요"))).await, format!("not said to stay: {:?}", notes(cx)));
    smoke::check(window(child).is_some_and(|w| w.0), "the window that opened meanwhile was closed");
    snap(cx, ws, "programs-spared").await;
    // Asked about it with its window up, it ends.
    act(cx, ws, |w, win, cx| w.end_pid(child, win, cx));
    act(cx, ws, |w, win, cx| w.choose(Choice::Yes, win, cx));
    smoke::check(until(cx, 5000, || window(child).is_none()).await, "asked again, it was not ended");
    act(cx, ws, |w, win, cx| w.run_command("programs", win, cx));
    until(cx, 12000, || notes(cx).is_empty()).await;

    // A question about a pane's program goes with the pane.
    let Some(fourth) = act(cx, ws, |w, win, cx| w.new_tab(win, cx)).flatten() else { return smoke::check(false, "no fourth tab") };
    let e4 = read(cx, ws, |w| w.engine(fourth)).flatten().unwrap();
    prompt(cx, &e4).await;
    e4.write(RUN.as_bytes());
    let asked = stray(cx, &e4, "asked").await;
    act(cx, ws, |w, win, cx| w.run_command("programs", win, cx));
    until(cx, 3000, || rows(cx).len() == 2).await;
    act(cx, ws, |w, win, cx| w.end_named("ping.exe", win, cx));
    smoke::check(modal(cx).is_some(), "no question about the fourth tab's program");
    e4.write(b"exit 0\r");
    smoke::check(until(cx, 5000, || read(cx, ws, |w| w.engine(fourth).is_none()).unwrap_or(false)).await, "the fourth tab's shell did not end");
    smoke::check(until(cx, 1000, || modal(cx).is_none()).await && runs(asked), "the question outlived its pane");
    smoke::check(pane_focused(cx, ws, first), "the keyboard is not in the pane left");
    // Other notices push its own out, unanswered: the window still knows of it.
    smoke::check(until(cx, 9000, || !notes(cx).is_empty()).await, "no notice about the fourth tab's program");
    act(cx, ws, |w, _, cx| (0..3).for_each(|i| w.notice(format!("알림 {i}"), cx)));
    smoke::check(!notes(cx).iter().any(|n| n.eq_ignore_ascii_case("ping.exe")), format!("still up: {:?}", notes(cx)));
    let closes = act(cx, ws, |w, win, cx| w.should_close(win, cx)).unwrap_or(true);
    smoke::check(!closes && read(cx, ws, |w| w.modal_choice().0.is_some()).unwrap_or(false), "the window forgot what nobody answered for");
    key(cx, "escape", false);

    // Last: one pane, a program that lives on. The window asks though it has one pane; the third button ends the
    // program, then the window goes, and this run with it (its result is written first).
    let last = stray(cx, &e, "last").await;
    let closes = act(cx, ws, |w, win, cx| w.should_close(win, cx)).unwrap_or(true);
    smoke::check(!closes && runs(last) && runs(asked), format!("one pane with a program left: closes {closes}"));
    // (What is wrong already is told before the window takes this run with it.)
    if smoke::failed() {
        return;
    }
    // Watched from a thread of its own: once the window is gone nothing of this runs any more.
    std::thread::spawn(move || {
        let t = Instant::now();
        while (runs(last) || runs(asked)) && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(1));
        }
        smoke::check(!runs(last) && !runs(asked), format!("the third button left running: {} {}", runs(last), runs(asked)));
        smoke::done_now();
    });
    act(cx, ws, |w, win, cx| w.choose(Choice::Also, win, cx));
    // Asked again meanwhile, it does not ask twice.
    let twice = act(cx, ws, |w, win, cx| w.should_close(win, cx));
    smoke::check(twice == Some(false) && modal(cx).is_none(), "asked twice while closing");
    wait(cx, 10000).await;
}

/// mine's branch smoke. The repository is made here, fresh, under NOOK_SMOKE_BRANCH_ROOT (a folder outside any
/// repository, so nothing above answers once .git is gone): `<root>\branch-<pid>\.git\HEAD`. Only what this made
/// is changed or removed, file by file (no recursive delete), so no real repository can be touched (Astra 12/13).
async fn branch(cx: &mut Cx, ws: &WeakEntity<Workspace>, _first: PaneId) {
    let Some(root) = nook::paths::env("NOOK_SMOKE_BRANCH_ROOT").map(std::path::PathBuf::from) else {
        return smoke::check(false, "NOOK_SMOKE_BRANCH_ROOT is not set");
    };
    let dir = root.join(format!("branch-{}", std::process::id()));
    let git = dir.join(".git");
    let head_file = git.join("HEAD");
    // create_dir (not _all) for the two new folders: they must not exist yet.
    let made = std::fs::create_dir_all(&root)
        .and_then(|_| std::fs::create_dir(&dir))
        .and_then(|_| std::fs::create_dir(&git))
        .and_then(|_| std::fs::OpenOptions::new().write(true).create_new(true).open(&head_file))
        .and_then(|mut f| std::io::Write::write_all(&mut f, b"ref: refs/heads/main"));
    if let Err(err) = made {
        return smoke::check(false, format!("could not make the test repository {dir:?}: {err}"));
    }
    act(cx, ws, |w, _, _| w.set_start_dir(dir.clone()));
    let Some(id) = act(cx, ws, |w, win, cx| w.new_tab(win, cx)).flatten() else { return smoke::check(false, "no tab") };
    let e = read(cx, ws, |w| w.engine(id)).flatten().unwrap();
    prompt(cx, &e).await;
    let br = |cx: &Cx| read(cx, ws, |w| w.panes.get(&id).and_then(|p| p.branch.clone())).flatten();
    smoke::check(until(cx, 5000, || br(cx).as_deref() == Some("main")).await, format!("start branch: {:?}", br(cx)));
    let head = |r: &str| {
        if let Err(err) = std::fs::write(&head_file, format!("ref: refs/heads/{r}")) {
            smoke::check(false, format!("write HEAD: {err}"));
        }
    };
    let t0 = Instant::now();
    head("live-test");
    smoke::check(until(cx, 6000, || br(cx).as_deref() == Some("live-test")).await, format!("after HEAD changed: {:?}", br(cx)));
    smoke::set("took_ms", t0.elapsed().as_millis() as u64);
    head("feat/<b>x</b>");
    smoke::check(until(cx, 6000, || br(cx).as_deref() == Some("feat/<b>x</b>")).await, format!("odd name: {:?}", br(cx)));
    // Not a repository any more: HEAD, then the (now empty) .git; remove_dir fails rather than delete anything else.
    if let Err(err) = std::fs::remove_file(&head_file).and_then(|_| std::fs::remove_dir(&git)) {
        smoke::check(false, format!("remove .git: {err}"));
    }
    smoke::check(until(cx, 6000, || br(cx).is_none()).await, format!("after removing .git: {:?}", br(cx)));
    // The shell sits in the folder: close its tab first, then the folder goes (empty, or it stays).
    act(cx, ws, |w, win, cx| {
        if let Some(i) = w.active {
            w.close_tab(i, win, cx);
        }
    });
    wait(cx, 500).await;
    let _ = std::fs::remove_dir(&dir);
}

#[derive(Debug)]
struct Counts {
    handles: i64,
    gdi: i64,
    user: i64,
    shells: i64,
    threads: [usize; 4],
}

fn counts() -> Counts {
    let (h, g, u) = nook::app::own_counts();
    Counts {
        handles: h as i64,
        gdi: g as i64,
        user: u as i64,
        shells: crate::term_engine::live_engines() as i64,
        threads: nook::pty::live_threads(),
    }
}

/// mine's churn smoke: 10 × open a tab, wait for its prompt, close it.
async fn churn(cx: &mut Cx, ws: &WeakEntity<Workspace>, first: &Arc<Engine>) {
    prompt(cx, first).await;
    // One round before counting: what the first new tab makes once (USER objects +1..3, 12/14) is not a leak. 30 rounds
    // showed USER -1 against +3 for 10 without this.
    let mut a = counts();
    // NOOK_CHURN_ROUNDS: more rounds, to tell a leak (grows with them) from a one-time cost.
    let rounds = nook::paths::env("NOOK_CHURN_ROUNDS").and_then(|v| v.to_str()?.parse().ok()).unwrap_or(10);
    for round in 0..=rounds {
        if round == 1 {
            wait(cx, 500).await;
            a = counts();
        }
        let Some(id) = act(cx, ws, |w, win, cx| w.new_tab(win, cx)).flatten() else { return smoke::check(false, "tab refused") };
        let e = read(cx, ws, |w| w.engine(id)).flatten().unwrap();
        prompt(cx, &e).await;
        drop(e);
        act(cx, ws, |w, win, cx| {
            if let Some(i) = w.active {
                w.close_tab(i, win, cx);
            }
        });
        wait(cx, 300).await;
    }
    wait(cx, 1500).await;
    let b = counts();
    let d = (b.handles - a.handles, b.gdi - a.gdi, b.user - a.user, b.shells - a.shells);
    // Windows 10's own ConPTY keeps one handle per pseudoconsole (mine's tests/pty_handles.rs).
    let allowance = if nook::pty::conpty::api().sideloaded { 0 } else { rounds } + 20;
    smoke::set("before", format!("{a:?}"));
    smoke::set("after", format!("{b:?}"));
    smoke::set("delta", format!("handles {} gdi {} user {} shells {}", d.0, d.1, d.2, d.3));
    smoke::check(d.0 < allowance, format!("handles +{} (allowance {allowance})", d.0));
    smoke::check(d.1 <= 2 && d.2 <= 2, format!("GDI +{} USER +{}", d.1, d.2));
    smoke::check(d.3 == 0, format!("shells +{}", d.3));
    smoke::check(a.threads == b.threads, format!("PTY threads {:?} -> {:?}", a.threads, b.threads));
}

/// 4 panes printing nonstop for 4 s: paint per frame (p95) and the longest frame gap, a 5th pane's echo; then a
/// divider dragged in 20 steps resizes each shell about once.
async fn stream(cx: &mut Cx, ws: &WeakEntity<Workspace>, a: PaneId) {
    let eng = |cx: &Cx, id: PaneId| read(cx, ws, |w| w.engine(id)).flatten().unwrap();
    prompt(cx, &eng(cx, a)).await;
    let b = act(cx, ws, |w, win, cx| w.split_focused(Dir::Row, win, cx)).flatten().unwrap();
    act(cx, ws, |w, win, cx| w.focus_pane(a, win, cx));
    let c = act(cx, ws, |w, win, cx| w.split_focused(Dir::Col, win, cx)).flatten().unwrap();
    act(cx, ws, |w, win, cx| w.focus_pane(b, win, cx));
    let d = act(cx, ws, |w, win, cx| w.split_focused(Dir::Col, win, cx)).flatten().unwrap();
    let e5 = act(cx, ws, |w, win, cx| w.split_focused(Dir::Row, win, cx)).flatten().unwrap();
    let streams = [a, b, c, d].map(|id| eng(cx, id));
    let typer = eng(cx, e5);
    for e in streams.iter().chain([&typer]) {
        prompt(cx, e).await;
    }
    wait(cx, 500).await;
    for e in &streams {
        e.write(b"$i=0; while($true){ $i++; 'stream ' + $i + ' ' + ('x' * 100) }\r");
    }
    wait(cx, 500).await;
    let _ = cx.update(|window, _| crate::frames::start(window));
    let echo = echo_times(cx, &typer, 10).await;
    wait(cx, 3000).await;
    let (p95, max_gap, frames) = crate::frames::stop();
    for e in &streams {
        e.write(b"\x03");
    }
    smoke::set("paint_p95_ms", p95);
    smoke::set("max_frame_gap_ms", max_gap);
    smoke::set("frames", frames as u64);
    smoke::check(frames > 30, format!("only {frames} frames"));
    smoke::check(p95 <= 8., format!("paint p95 {p95:.2} ms > 8 ms"));
    smoke::check(max_gap <= 33., format!("frame gap {max_gap:.1} ms > 33 ms"));
    match echo {
        Some((median, max)) => {
            smoke::set("echo5_median_ms", median);
            smoke::set("echo5_max_ms", max);
            smoke::check(median <= 16., format!("5th pane echo median {median:.1} ms > 16 ms"));
        }
        None => smoke::check(false, "5th pane: a key without echo"),
    }
    // Quiet again, then the root divider dragged from 0.5 to 0.3 in 20 moves 8 ms apart.
    for e in &streams {
        until(cx, 5000, || e.at_prompt()).await;
    }
    wait(cx, 300).await;
    let all: Vec<Arc<Engine>> = streams.iter().cloned().chain([Arc::clone(&typer)]).collect();
    let before: Vec<u32> = all.iter().map(|e| e.resizes.load(std::sync::atomic::Ordering::Acquire)).collect();
    for k in 1..=20 {
        let r = 0.5 - 0.01 * k as f32;
        act(cx, ws, |w, _, cx| w.set_ratio(&[], r, cx));
        wait(cx, 8).await;
    }
    wait(cx, 300).await;
    let delta: Vec<u32> = all.iter().zip(&before).map(|(e, b)| e.resizes.load(std::sync::atomic::Ordering::Acquire) - b).collect();
    smoke::set("drag_resizes", format!("{delta:?}"));
    smoke::check(delta.iter().all(|&n| n <= 2), format!("resizes per shell during a drag: {delta:?}"));
    smoke::check(delta.iter().take(3).any(|&n| n >= 1), format!("the drag resized nothing: {delta:?}"));
}

/// Private memory added per tab (4 tabs past the first, each at its prompt, settled).
async fn mem(cx: &mut Cx, ws: &WeakEntity<Workspace>, first: &Arc<Engine>) {
    prompt(cx, first).await;
    wait(cx, 2000).await;
    let me = std::process::id();
    let a = nook::procmon::private_ws(me).unwrap_or(0);
    for _ in 0..4 {
        let id = act(cx, ws, |w, win, cx| w.new_tab(win, cx)).flatten().unwrap();
        let e = read(cx, ws, |w| w.engine(id)).flatten().unwrap();
        prompt(cx, &e).await;
    }
    wait(cx, 2000).await;
    let b = nook::procmon::private_ws(me).unwrap_or(0);
    let per = (b as f64 - a as f64) / 4. / 1048576.;
    smoke::set("first_tab_mb", a as f64 / 1048576.);
    smoke::set("per_tab_mb", per);
    smoke::check(per <= 4., format!("{per:.2} MB per extra tab (> 4 MB)"));
}

/// The look of the orchestration tracks as the settings window saves it (read again as any change of the file).
#[cfg(not(feature = "company"))]
fn tracks_style(style: &str) {
    tracks_setting(serde_json::json!({ "tracks_style": style }));
}

#[cfg(not(feature = "company"))]
fn tracks_setting(v: serde_json::Value) {
    smoke::check(nook::config::patch_section(&nook::config::path(), "orchestration", v.as_object().unwrap()).is_ok(), format!("not saved: {v}"));
}

/// The orchestration settings: Claude Code is handed them only once a click says so (two lines in its settings.json, in
/// a made-up home), what it is handed, a session already open too, and the sidebar's rows follow each choice, and a hook
/// of the user's own is neither doubled nor touched. How long each takes is kept with the results.
#[cfg(not(feature = "company"))]
async fn orchestration_smoke(cx: &mut Cx, ws: &WeakEntity<Workspace>, e: &Arc<Engine>) {
    use nook::orchestration::{ARG, ARG_CHANGED, Link};
    use serde_json::json;
    if nook::paths::env("FAKE_CLAUDE_SESSIONS").is_none() {
        return smoke::check(false, "the orchestration smoke needs its fake home (regress.ps1)");
    }
    prompt(cx, e).await;
    let file = nook::accounts::Vendor::Claude.default_dir().join("settings.json");
    let text = || std::fs::read_to_string(&file).unwrap_or_default();
    let before = "{\n  \"model\": \"opus\"\n}\n";
    std::fs::write(&file, before).unwrap();
    act(cx, ws, |w, win, cx| w.run(Action::ToggleTracks, win, cx));
    act(cx, ws, |w, win, cx| w.open_settings(Some("orchestration"), win, cx));
    let link = |cx: &Cx| read(cx, ws, |w| w.orch_state()).flatten();
    let rows = |cx: &Cx| read(cx, ws, |w| w.tracks_state().1).flatten().map_or(vec![], |v| v.rows.iter().map(|r| format!("{} {}", r.name, r.say).trim().to_string()).chain(v.jev.then(|| "Jev".to_string())).collect::<Vec<_>>());
    // What Claude Code would be told, asked as it asks.
    let asked = |arg: &str| {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.arg(arg).env("MINE_SETTINGS", nook::config::path()).env_remove("CLAUDE_CONFIG_DIR").stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut c = c.spawn().unwrap();
        let _ = c.stdin.take().unwrap().write_all(br#"{"session_id":"smoke-1","prompt":"x"}"#);
        let out = c.wait_with_output().unwrap();
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
        v["hookSpecificOutput"]["additionalContext"].as_str().unwrap_or("").to_string()
    };
    let told = || asked(ARG);
    smoke::check(until(cx, 5000, || link(cx) == Some(Link::No) && rows(cx) == ["Claude"]).await, format!("before it is connected: {:?} {:?}", link(cx), rows(cx)));
    smoke::check(text() == before, "Claude Code's settings were touched before the click");
    act(cx, ws, |w, _, cx| w.orch_connect(true, false, cx));
    smoke::check(until(cx, 5000, || link(cx) == Some(Link::Yes) && rows(cx) == ["Gemini 4 Neon 기획 자동", "Claude 코딩 자동", "GPT-6.3 Astra 검수 high", "Jev"]).await, format!("connected: {:?} {:?}", link(cx), rows(cx)));
    smoke::check(text().contains(ARG) && text().contains(ARG_CHANGED) && text().contains("\"model\": \"opus\""), format!("the lines: {}", text()));
    smoke::check(told().contains("gemini-4-neon"), format!("told: {:?}", told()));
    smoke::check(asked(ARG_CHANGED).is_empty(), "a session that has them was told again");
    if nook::paths::env("NOOK_SMOKE_SHOTS").is_some() {
        // To look at: the whole page, a windowful at a time, with a stage that has everything open.
        act(cx, ws, |w, win, cx| {
            win.resize(gpui::size(gpui::px(1100.), gpui::px(1000.)));
            w.orch_show_models("plan_model", "agy", &["gemini-4-neon", "gemini-4-neon-high", "gemini-helium", "claude-opus-5-6"], cx)
        });
        for i in 0..4 {
            snap(cx, ws, &format!("orchestration-{i}")).await;
            act(cx, ws, |_, win, cx| {
                let ev = gpui::ScrollEvent { position: gpui::point(gpui::px(650.), gpui::px(500.)), delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-640.))), ..Default::default() };
                win.dispatch_event(gpui::PlatformInput::Scroll(ev), cx);
            });
        }
        // The page's end on a PC without the key, then without headroom.
        for (name, there) in [("key", "codex,headroom"), ("headroom", "codex")] {
            act(cx, ws, |w, _, cx| w.orch_show_tools(there, cx));
            snap(cx, ws, &format!("orchestration-no-{name}")).await;
        }
        act(cx, ws, |w, _, cx| w.orch_show_tools("codex,agy,opencode,headroom,jev", cx));
    }
    // Chosen otherwise: the rows and what is told follow.
    tracks_setting(json!({ "plan_tool": "opencode", "plan_model": "x/kimi-k3", "plan_depth": "low", "review_mode": "never", "use_jev": false }));
    smoke::check(until(cx, 5000, || rows(cx) == ["Claude 코딩 자동", "Kimi K3 기획 low"]).await, format!("chosen otherwise: {:?}", rows(cx)));
    let now = told();
    smoke::check(now.contains("x/kimi-k3#low") && !now.contains("codex exec") && !now.contains("--use-jev"), format!("told: {now}"));
    // The session open meanwhile: with its next prompt, once.
    tracks_setting(json!({ "plan_depth": "medium" }));
    let (first, second) = (asked(ARG_CHANGED), asked(ARG_CHANGED));
    smoke::check(first.contains("x/kimi-k3#medium") && second.is_empty(), format!("told of a change: {first:?}, then {second:?}"));
    // A click on a choice, until the sidebar says so; and opening the window on this page.
    let mut took = Vec::new();
    for (i, d) in ["high", "low", "xhigh", "medium", "high"].into_iter().enumerate() {
        let t = Instant::now();
        act(cx, ws, |w, win, cx| w.orch_save(&[("plan_depth", d.into())], win, cx));
        let want = format!("Kimi K3 기획 {d}");
        smoke::check(until(cx, 3000, || rows(cx).contains(&want)).await, format!("{i}: {:?}", rows(cx)));
        took.push(t.elapsed().as_millis() as u64);
    }
    smoke::set("choice_ms", json!(took));
    let mut took = Vec::new();
    for _ in 0..5 {
        act(cx, ws, |w, win, cx| w.close_settings(win, cx));
        wait(cx, 100).await;
        let t = Instant::now();
        act(cx, ws, |w, win, cx| w.open_settings(Some("orchestration"), win, cx));
        let _ = cx.update(|win, app| {
            let _ = win.draw(app);
        });
        took.push(t.elapsed().as_millis() as u64);
    }
    smoke::set("open_ms", json!(took));
    // Taken out again: the file is what it was.
    act(cx, ws, |w, _, cx| w.orch_connect(false, false, cx));
    smoke::check(until(cx, 5000, || link(cx) == Some(Link::No) && rows(cx) == ["Claude"]).await && text() == before, format!("taken out: {:?} {}", link(cx), text()));
    // A hook of the user's own: seen, told nothing twice.
    std::fs::write(&file, r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"x mine-orchestration.ps1"}]}]}}"#).unwrap();
    act(cx, ws, |w, win, cx| {
        w.close_settings(win, cx);
        w.open_settings(Some("orchestration"), win, cx)
    });
    smoke::check(until(cx, 5000, || link(cx) == Some(Link::Own) && rows(cx).len() == 5).await && told().is_empty() && asked(ARG_CHANGED).is_empty(), format!("the user's own hook: {:?} {:?} {:?}", link(cx), rows(cx), told()));
    snap(cx, ws, "orchestration-own").await;
    // What it reads, by the earlier names, is what is saved.
    act(cx, ws, |w, win, cx| w.orch_save(&[("review", "neon".into())], win, cx));
    smoke::check(until(cx, 5000, || !rows(cx).iter().any(|r| r.starts_with("GPT-")) && rows(cx).iter().any(|r| r.starts_with("Gemini") && r.contains("검수"))).await && nook::config::load(&nook::config::path(), None).config.orchestration.review == "neon", format!("agy reviews: {:?}", rows(cx)));
}

/// The orchestration tracks: two Claude Code sessions side by side in one tab, each pane's own shown as the focus
/// moves (Alt+arrows, a click's focus), every session's together at home, and the switch.
#[cfg(not(feature = "company"))]
async fn tracks_smoke(cx: &mut Cx, ws: &WeakEntity<Workspace>, shell: PaneId, e: &Arc<Engine>) {
    use crate::tracks::{Span, View, Who};
    use serde_json::{Value, json};
    if nook::paths::env("FAKE_CLAUDE_SESSIONS").is_none() {
        return smoke::check(false, "the tracks smoke needs its fake home (regress.ps1)");
    }
    prompt(cx, e).await;
    let saved = || std::fs::read_to_string(nook::config::path()).unwrap_or_default();
    act(cx, ws, |w, win, cx| w.toggle_sidebar(win, cx));
    smoke::check(!read(cx, ws, |w| w.tracks_shown()).unwrap_or(true), "the tracks show before they were chosen");
    act(cx, ws, |w, win, cx| w.toggle_sidebar(win, cx));
    act(cx, ws, |w, win, cx| w.run(Action::ToggleTracks, win, cx));
    smoke::check(read(cx, ws, |w| w.tracks_shown()).unwrap_or(false), "the switch did not widen the sidebar");
    smoke::check(saved().contains("show_tracks = true"), "the switch was not kept");
    let Some((a, _)) = agent_tab(cx, ws, Kind::Claude, "? for shortcuts").await else { return smoke::check(false, "no Claude tab") };
    act(cx, ws, |w, win, cx| w.launch(Kind::Claude, true, win, cx));
    let Some(b) = read(cx, ws, |w| w.focused()).flatten().filter(|b| *b != a) else { return smoke::check(false, "no second Claude beside it") };
    let root = nook::accounts::Vendor::Claude.default_dir().join("projects");
    let logs = || -> Vec<std::path::PathBuf> {
        let dirs = std::fs::read_dir(&root).into_iter().flatten().flatten();
        dirs.flat_map(|d| std::fs::read_dir(d.path()).into_iter().flatten().flatten()).map(|f| f.path()).filter(|f| f.extension().is_some_and(|x| x == "jsonl")).collect()
    };
    smoke::check(until(cx, 10000, || logs().len() == 2).await, format!("two session logs: {:?}", logs().len()));
    let state = |cx: &Cx| read(cx, ws, |w| w.tracks_state()).unwrap_or_default();
    let of = |cx: &Cx, id: &str| state(cx).0.as_deref() == Some(id);
    // Only who worked has a row here (Claude Code is not handed the settings in this home).
    let bars = |v: &Option<View>| -> Vec<usize> {
        v.as_ref().map_or(vec![], |v| [Who::Gemini, Who::Claude, Who::Gpt, Who::Open].iter().map(|w| v.rows.iter().find(|r| r.who == *w).map_or(0, |r| r.bars.len())).collect())
    };
    let ids: Vec<String> = logs().iter().map(|l| l.file_stem().unwrap().to_string_lossy().into_owned()).collect();
    // Which log is whose: said by the focused pane's session.
    let known = until(cx, 10000, || state(cx).0.is_some_and(|s| ids.contains(&s))).await;
    let Some(of_b) = state(cx).0.filter(|_| known) else { return smoke::check(false, format!("the second pane's session: {:?} of {ids:?}", state(cx).0)) };
    let Some(of_a) = ids.iter().find(|i| **i != of_b).cloned() else { return smoke::check(false, "one session in both") };
    let add = |id: &str, ago: i64, mut v: Value| {
        let s = crate::tracks::now_utc() / 1000 - ago;
        let (y, m, d) = crate::resets_model::civil(s.div_euclid(86400));
        let t = s.rem_euclid(86400);
        v["timestamp"] = json!(format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.000Z", t / 3600, t / 60 % 60, t % 60));
        let log = logs().into_iter().find(|l| l.file_stem().is_some_and(|x| x.to_string_lossy() == id)).unwrap();
        use std::io::Write;
        writeln!(std::fs::OpenOptions::new().append(true).open(log).unwrap(), "{v}").unwrap();
    };
    let run = |id: &str, command: &str| json!({"type": "assistant", "effort": "xhigh", "message": {"model": "claude-opus-5-6", "stop_reason": "tool_use", "content": [{"type": "tool_use", "id": id, "name": "Bash", "input": {"command": command}}]}});
    let back = |id: &str, s: &str| json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": id, "content": s}]}});
    // The first: decided, planned, over. The second: under review.
    add(&of_a, 3000, json!({"type": "user", "message": {"content": "x"}}));
    add(&of_a, 2900, run("r", "headroom route --task x --json"));
    add(&of_a, 2899, back("r", r#"{"source":"jev","answers":{"need_plan":true,"plan_depth":"xhigh","code_depth":"high","review":"astra"}}"#));
    add(&of_a, 2800, run("p", "agy --model gemini-4-neon-xhigh -p x"));
    add(&of_a, 2500, back("p", "ok"));
    add(&of_a, 2400, json!({"type": "assistant", "message": {"stop_reason": "end_turn", "content": [{"type": "text", "text": "끝"}]}}));
    add(&of_b, 400, run("v", "codex exec -m gpt-6.3-astra -c model_reasoning_effort=high x"));
    smoke::check(until(cx, 12000, || of(cx, &of_b) && bars(&state(cx).1) == [0, 0, 1, 0]).await, format!("the second pane's: {:?}", state(cx)));
    let v = state(cx).1.unwrap();
    let gpt = v.rows.iter().find(|r| r.who == Who::Gpt).unwrap();
    smoke::check((gpt.name.as_str(), gpt.on) == ("GPT-6.3 Astra", true) && gpt.say.starts_with("도움 high"), format!("at work: {gpt:?}"));
    // Alt+Left: the pane on the left, and its session at once (drawn, not waited for).
    act(cx, ws, |w, win, cx| w.run(Action::Focus(Side::Left), win, cx));
    wait(cx, 200).await;
    smoke::check(of(cx, &of_a) && bars(&state(cx).1) == [1, 2, 0, 0], format!("Alt+Left: {:?}", state(cx)));
    smoke::check(state(cx).1.is_some_and(|v| v.decided == Some((true, "기획 xhigh · 코딩 high".into())) && v.marks.len() == 1), format!("who decided: {:?}", state(cx).1));
    // A click focuses the pane it is on.
    act(cx, ws, |w, win, cx| w.focus_pane(b, win, cx));
    wait(cx, 200).await;
    smoke::check(of(cx, &of_b), format!("the other pane: {:?}", state(cx).0));
    // A hook of the user's own speaks as a session begins: one that began before a choice is told from one after it.
    let claude = nook::accounts::Vendor::Claude.default_dir().join("settings.json");
    std::fs::write(&claude, r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"x mine-orchestration.ps1"}]}]}}"#).unwrap();
    let begin = |id: &str| add(id, 0, json!({"type": "attachment", "attachment": {"type": "hook_success", "hookName": "SessionStart:clear"}}));
    let behind = |cx: &Cx| read(cx, ws, |w| w.tracks_behind()).unwrap_or(false);
    act(cx, ws, |w, win, cx| w.open_settings(Some("orchestration"), win, cx));
    smoke::check(until(cx, 5000, || read(cx, ws, |w| w.orch_state()).flatten() == Some(nook::orchestration::Link::Own)).await && !behind(cx), "before a choice: said to be behind");
    tracks_setting(json!({ "show_tracks": true, "tracks_style": "today", "progress_chat": false }));
    wait(cx, 1500).await;
    smoke::check(!behind(cx), "what no rule is made of: said to be behind");
    // Not seen to begin, it is not said; seen, it is.
    tracks_setting(json!({ "plan_depth": "medium" }));
    wait(cx, 1500).await;
    smoke::check(!behind(cx), "not seen to begin: said to be behind");
    begin(&of_b);
    wait(cx, 1100).await;
    tracks_setting(json!({ "plan_depth": "low" }));
    smoke::check(until(cx, 12000, || behind(cx)).await, "a choice after it began: not said");
    act(cx, ws, |w, win, cx| w.close_settings(win, cx));
    snap(cx, ws, "tracks-behind").await;
    wait(cx, 1100).await;
    begin(&of_b);
    smoke::check(until(cx, 12000, || !behind(cx)).await, "begun anew: still said to be behind");
    std::fs::remove_file(&claude).unwrap();
    act(cx, ws, |w, win, cx| w.open_settings(Some("orchestration"), win, cx));
    smoke::check(until(cx, 5000, || read(cx, ws, |w| w.orch_state()).flatten() == Some(nook::orchestration::Link::No)).await, "the hook is gone, but not to be seen");
    act(cx, ws, |w, win, cx| w.close_settings(win, cx));
    // A shell's tab, and home: every session's.
    act(cx, ws, |w, win, cx| w.go_to_pane(shell, win, cx));
    wait(cx, 200).await;
    smoke::check(state(cx).0.is_none() && bars(&state(cx).1) == [1, 2, 1, 0], format!("a shell: {:?}", state(cx)));
    act(cx, ws, |w, win, cx| w.run(Action::Home, win, cx));
    wait(cx, 200).await;
    smoke::check(state(cx).0.is_none(), format!("home: {:?}", state(cx).0));
    // The other look: all in one lane, a click between the last 90 minutes and today.
    let span = |cx: &Cx| state(cx).1.map(|v| v.span);
    smoke::check(span(cx) == Some(Span::Split), format!("the first look: {:?}", span(cx)));
    tracks_style("one");
    smoke::check(until(cx, 5000, || span(cx) == Some(Span::Recent)).await, format!("the other look: {:?}", span(cx)));
    act(cx, ws, |w, _, cx| w.tracks_day(cx));
    wait(cx, 200).await;
    smoke::check(span(cx) == Some(Span::Day) && bars(&state(cx).1) == [1, 2, 1, 0], format!("a click: {:?}", state(cx).1));
    // Off: nothing is left of it, and the sidebar stays as it is.
    act(cx, ws, |w, win, cx| w.run(Action::ToggleTracks, win, cx));
    wait(cx, 200).await;
    let off = (read(cx, ws, |w| w.tracks_shown()), state(cx).1);
    smoke::check(off == (Some(false), None) && saved().contains("show_tracks = false"), format!("off: {off:?}"));
    // Turned on in the settings while the sidebar is narrow: it widens.
    act(cx, ws, |w, win, cx| w.toggle_sidebar(win, cx));
    tracks_setting(json!({ "show_tracks": true }));
    smoke::check(until(cx, 5000, || read(cx, ws, |w| w.tracks_shown()).unwrap_or(false)).await, "on in the settings, but not to be seen");
}

async fn look(cx: &mut Cx, ws: &WeakEntity<Workspace>) {
    act(cx, ws, |w, win, cx| w.new_tab(win, cx));
    act(cx, ws, |w, win, cx| w.split_focused(Dir::Row, win, cx));
    act(cx, ws, |w, win, cx| w.split_focused(Dir::Col, win, cx));
    act(cx, ws, |w, win, cx| w.run(Action::Focus(Side::Left), win, cx));
}

async fn ime_mid(cx: &mut Cx, ws: &WeakEntity<Workspace>, id: PaneId, e: &Arc<Engine>) {
    prompt(cx, e).await;
    let Some(view) = ws.read_with(cx, |w, _| w.view(id)).ok().flatten() else { return };
    let _ = view.update_in(cx, |v, window, cx| v.replace_text_in_range(None, "가나다라", window, cx));
    wait(cx, 300).await;
    e.write(b"\x1b[D\x1b[D");
    wait(cx, 300).await;
    let _ = view.update_in(cx, |v, window, cx| v.replace_and_mark_text_in_range(None, "ㄱ", None, window, cx));
}

// ---- step 3: real input through the window ----------------------------------------------------------------------

/// Bytes as lowercase hex (what the mouse echo prints).
fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Sends `ev` through the window as the platform would (hit testing, capture and bubble, focus).
fn input(cx: &mut Cx, ev: PlatformInput) {
    let _ = cx.update(|window, app| {
        window.dispatch_event(ev, app);
    });
}

fn mods(shift: bool) -> Modifiers {
    Modifiers { shift, ..Modifiers::default() }
}

fn click(cx: &mut Cx, at: Point<Pixels>, button: MouseButton, count: usize, shift: bool) {
    input(cx, PlatformInput::MouseDown(MouseDownEvent { button, position: at, modifiers: mods(shift), click_count: count, first_mouse: false }));
    input(cx, PlatformInput::MouseUp(MouseUpEvent { button, position: at, modifiers: mods(shift), click_count: count }));
}

fn key(cx: &mut Cx, name: &str, shift: bool) {
    let keystroke = Keystroke { modifiers: mods(shift), key: name.into(), key_char: None };
    input(cx, PlatformInput::KeyDown(KeyDownEvent { keystroke, is_held: false, prefer_character_input: false }));
}

/// Runs `f` on a view in its window (the IME's calls).
fn on<T: 'static, R>(cx: &mut Cx, e: &Entity<T>, f: impl FnOnce(&mut T, &mut Window, &mut gpui::Context<T>) -> R) -> Option<R> {
    cx.update(|window, app| e.update(app, |t, cx| f(t, window, cx))).ok()
}

fn mark(cx: &mut Cx, e: &Entity<TextInput>, text: &str) {
    on(cx, e, |i, w, cx| i.replace_and_mark_text_in_range(None, text, None, w, cx));
}

fn commit(cx: &mut Cx, e: &Entity<TextInput>, text: &str) {
    on(cx, e, |i, w, cx| i.replace_text_in_range(None, text, w, cx));
}

fn focused_in(cx: &mut Cx, e: &Entity<TextInput>) -> bool {
    cx.update(|window, app| e.read(app).focus_handle().is_focused(window)).unwrap_or(false)
}

/// The keyboard is in pane `id`'s terminal.
fn pane_focused(cx: &mut Cx, ws: &WeakEntity<Workspace>, id: PaneId) -> bool {
    let Some(v) = read(cx, ws, |w| w.view(id)).flatten() else { return false };
    cx.update(|window, app| v.read(app).focus_handle().is_focused(window)).unwrap_or(false)
}

fn middle(b: Bounds<Pixels>, dx: f32) -> Point<Pixels> {
    point(b.left() + px(dx), b.top() + b.size.height / 2.)
}

/// 작업 as the Korean IME types it: 작 composed and committed, 업 composed (still composing at the end).
async fn type_jakeop(cx: &mut Cx, e: &Entity<TextInput>) {
    for t in ["ㅈ", "자", "작"] {
        mark(cx, e, t);
        wait(cx, 30).await;
    }
    commit(cx, e, "작");
    for t in ["ㅇ", "어", "업"] {
        mark(cx, e, t);
        wait(cx, 30).await;
    }
}

async fn ui(cx: &mut Cx, ws: &WeakEntity<Workspace>, first: &Arc<Engine>) {
    prompt(cx, first).await;
    let Some(second) = act(cx, ws, |w, win, cx| w.new_tab(win, cx)).flatten() else { return smoke::check(false, "no second tab") };
    let e2 = read(cx, ws, |w| w.engine(second)).flatten().unwrap();
    prompt(cx, &e2).await;
    wait(cx, 200).await;
    let ids: Vec<u32> = read(cx, ws, |w| w.tab_titles().into_iter().map(|t| t.0).collect()).unwrap_or_default();
    let (t1, t2) = (ids[0], ids[1]);
    let tab_box = |cx: &Cx, t: u32| read(cx, ws, |w| w.tab_box(t)).flatten();

    // Double-click tab 1's title: the name box, typed into through the IME. Enter while 업 is composed waits.
    let Some(b1) = tab_box(cx, t1) else { return smoke::check(false, "tab 1 not drawn") };
    click(cx, middle(b1, 24.), MouseButton::Left, 1, false);
    click(cx, middle(b1, 24.), MouseButton::Left, 2, false);
    wait(cx, 100).await;
    let Some(name) = read(cx, ws, |w| w.rename_input()).flatten() else { return smoke::check(false, "double-click opens no name box") };
    smoke::check(focused_in(cx, &name), "the name box does not have the keyboard");
    type_jakeop(cx, &name).await;
    key(cx, "enter", false);
    let waiting = read(cx, ws, |w| w.rename_input().is_some()).unwrap_or(false) && name.read_with(cx, |i, _| i.is_composing());
    smoke::check(waiting, "Enter while composing ended the rename");
    commit(cx, &name, "업");
    key(cx, "enter", false);
    wait(cx, 100).await;
    let titles = read(cx, ws, |w| w.tab_titles()).unwrap_or_default();
    smoke::set("renamed", titles[0].1.clone());
    smoke::check(titles[0].1 == "작업", format!("tab 1 is called {:?}", titles[0].1));
    smoke::check(read(cx, ws, |w| w.rename_input().is_none()).unwrap_or(false), "the name box stayed open");
    let p1 = read(cx, ws, |w| w.focused()).flatten().unwrap();
    smoke::check(pane_focused(cx, ws, p1), "after the rename the keyboard is not in the pane");

    // Drag tab 2 left of tab 1: it goes first and is shown.
    let (Some(b1), Some(b2)) = (tab_box(cx, t1), tab_box(cx, t2)) else { return smoke::check(false, "tabs not drawn") };
    let (from, to) = (middle(b2, 10.), middle(b1, 4.));
    input(cx, PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Left, position: from, modifiers: mods(false), click_count: 1, first_mouse: false }));
    let step = point(from.x - px(4.), from.y);
    for at in [step, to] {
        input(cx, PlatformInput::MouseMove(MouseMoveEvent { position: at, pressed_button: Some(MouseButton::Left), modifiers: mods(false) }));
        wait(cx, 30).await;
    }
    input(cx, PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position: to, modifiers: mods(false), click_count: 1 }));
    wait(cx, 100).await;
    let order: Vec<u32> = read(cx, ws, |w| w.tab_titles().into_iter().map(|t| t.0).collect()).unwrap_or_default();
    smoke::check(order == [t2, t1], format!("after dragging tab 2 left the order is {order:?}"));
    smoke::check(read(cx, ws, |w| w.focused()).flatten() == Some(second), "the dragged tab is not the one shown");

    // Find a word that was printed.
    e2.write(b"echo findme123\r");
    until(cx, 5000, || has_row(&e2, "findme123")).await;
    wait(cx, 200).await;
    let recent = e2.recent_text(200);
    smoke::check(recent.ends_with("findme123") || recent.contains("\r\nfindme123"), "recent output has no findme123 line");
    act(cx, ws, |w, win, cx| w.run(Action::Find, win, cx));
    let Some(fi) = read(cx, ws, |w| w.find_input()).flatten() else { return smoke::check(false, "the find bar did not open") };
    smoke::check(focused_in(cx, &fi), "the find bar does not have the keyboard");
    commit(cx, &fi, "findme123");
    wait(cx, 100).await;
    let state = |cx: &mut Cx| act(cx, ws, |w, _, cx| w.find_state(cx)).flatten();
    let count = state(cx).map(|s| s.2).unwrap_or_default();
    smoke::set("find_count", count.clone());
    let n = count.split_once('/').and_then(|(i, n)| Some((i.parse::<usize>().ok()?, n.parse::<usize>().ok()?)));
    smoke::check(n.is_some_and(|(i, n)| i >= 1 && i <= n && n >= 2), format!("find count {count:?}"));
    smoke::check(e2.term.lock().unwrap().selection.is_some(), "the match is not selected");
    key(cx, "enter", false);
    let next = state(cx).map(|s| s.2).unwrap_or_default();
    smoke::check(next != count && next.contains('/'), format!("Enter did not go on: {count:?} then {next:?}"));
    // New output with two more matches: the count follows without moving the selected match.
    e2.write(b"echo findme123\r");
    until(cx, 3000, || e2.screen_text().iter().filter(|r| r.contains("findme123")).count() >= 4).await;
    wait(cx, 400).await;
    let after = state(cx).map(|s| s.2).unwrap_or_default();
    smoke::set("find_count_after_output", after.clone());
    smoke::check(after.ends_with("/4") && after.split('/').next() == next.split('/').next(), format!("after more output the count is {after:?} (was {next:?})"));
    // A syllable being composed: Enter is the IME's, the bar stays.
    mark(cx, &fi, "ㅎ");
    key(cx, "enter", false);
    smoke::check(state(cx).is_some_and(|s| s.1 == "findme123ㅎ"), "Enter while composing closed or changed the find bar");
    commit(cx, &fi, "");
    key(cx, "escape", false);
    wait(cx, 50).await;
    smoke::check(state(cx).is_none(), "Esc did not close the find bar");
    smoke::check(pane_focused(cx, ws, second), "after Esc the keyboard is not back in the pane");
    smoke::check(e2.term.lock().unwrap().selection.is_none(), "the match stayed selected after closing");
    // Opened again without a selection: the last text is back.
    act(cx, ws, |w, win, cx| w.run(Action::Find, win, cx));
    smoke::check(state(cx).is_some_and(|s| s.1 == "findme123"), format!("the find bar forgot its text: {:?}", state(cx).map(|s| s.1)));
    key(cx, "escape", false);

    // The shortcut list (mine: the settings window's 단축키); a shell ending behind it does not take the keyboard.
    let Some(third) = act(cx, ws, |w, win, cx| w.split_focused(Dir::Row, win, cx)).flatten() else { return smoke::check(false, "no split") };
    let e3 = read(cx, ws, |w| w.engine(third)).flatten().unwrap();
    prompt(cx, &e3).await;
    act(cx, ws, |w, win, cx| w.run(Action::Shortcuts, win, cx));
    smoke::check(read(cx, ws, |w| w.settings_state()).is_some_and(|s| s.0 && s.1 == "keys"), "the shortcut list did not open on 단축키");
    e3.write(b"exit 0\r");
    until(cx, 5000, || read(cx, ws, |w| w.engine(third).is_none()).unwrap_or(false)).await;
    wait(cx, 100).await;
    smoke::check(read(cx, ws, |w| w.engine(third).is_none()).unwrap_or(false), "the split's shell did not close");
    let kept = act(cx, ws, |w, win, cx| w.settings_focus(cx).is_some_and(|h| h.is_focused(win))).unwrap_or(false);
    smoke::check(kept, "a shell ending took the keyboard from the settings window");
    key(cx, "escape", false);
    smoke::check(!read(cx, ws, |w| w.settings_state().0).unwrap_or(true), "Esc did not close the shortcut list");
    smoke::check(pane_focused(cx, ws, second), "after the shortcut list the keyboard is not in the pane");
    let modal = |cx: &Cx| read(cx, ws, |w| w.overlay_state().1).flatten();

    // Shift+right click on the pane: its menu (복사 off with nothing selected); Esc closes it. After a frame: clicks
    // hit what was drawn last (the shortcut list until then).
    wait(cx, 100).await;
    let size = cx.update(|window, _| window.viewport_size()).unwrap();
    let center = point(size.width / 2., size.height / 2.);
    click(cx, center, MouseButton::Right, 1, true);
    wait(cx, 50).await;
    let menu = read(cx, ws, |w| w.overlay_state().0).flatten().unwrap_or_default();
    smoke::set("menu_rows", menu.len());
    smoke::check(menu.len() == 8 && menu[0] == ("복사".to_string(), false), format!("pane menu {menu:?}"));
    key(cx, "escape", false);
    smoke::check(read(cx, ws, |w| w.overlay_state().0.is_none()).unwrap_or(false), "Esc did not close the menu");

    // Closing a tab of two panes asks first: Esc keeps it, Enter closes it.
    act(cx, ws, |w, win, cx| w.split_focused(Dir::Row, win, cx));
    act(cx, ws, |w, win, cx| w.ask_close_tab(t2, win, cx));
    smoke::check(modal(cx).is_some_and(|t| t.contains("칸 2개")), format!("no question on closing a tab of two panes: {:?}", modal(cx)));
    key(cx, "escape", false);
    smoke::check(modal(cx).is_none() && read(cx, ws, |w| w.tab_titles().len()).unwrap_or(0) == 2, "Esc closed the tab or kept the question");
    // Tab moves to 취소: Enter then keeps the tab.
    act(cx, ws, |w, win, cx| w.ask_close_tab(t2, win, cx));
    key(cx, "tab", false);
    key(cx, "enter", false);
    smoke::check(modal(cx).is_none() && read(cx, ws, |w| w.tab_titles().len()).unwrap_or(0) == 2, "Tab then Enter closed the tab");
    act(cx, ws, |w, win, cx| w.ask_close_tab(t2, win, cx));
    key(cx, "enter", false);
    wait(cx, 100).await;
    smoke::check(read(cx, ws, |w| w.tab_titles().len()).unwrap_or(0) == 1, "Enter on the question did not close the tab");

    // Notices: three at most, the oldest goes.
    act(cx, ws, |w, _, cx| (0..4).for_each(|i| w.notice(format!("n{i}"), cx)));
    let toasts = read(cx, ws, |w| w.overlay_state().2).unwrap_or_default();
    smoke::check(toasts == ["n1", "n2", "n3"], format!("notices {toasts:?}"));
}

async fn look_ui(cx: &mut Cx, ws: &WeakEntity<Workspace>, first: &Arc<Engine>, name: &str) {
    prompt(cx, first).await;
    first.write(b"Write-Output 'findme one'; Get-ChildItem -Name | Select-Object -First 4; Write-Output 'two findme'\r");
    let Some(right) = act(cx, ws, |w, win, cx| w.split_focused(Dir::Row, win, cx)).flatten() else { return };
    let Some(e) = read(cx, ws, |w| w.engine(right)).flatten() else { return };
    prompt(cx, &e).await;
    act(cx, ws, |w, win, cx| w.new_tab(win, cx));
    act(cx, ws, |w, win, cx| w.run(Action::Tab(1), win, cx));
    act(cx, ws, |w, win, cx| w.run(Action::Focus(Side::Left), win, cx));
    wait(cx, 600).await;
    match name {
        "look-find" => {
            act(cx, ws, |w, win, cx| w.run(Action::Find, win, cx));
            if let Some(fi) = read(cx, ws, |w| w.find_input()).flatten() {
                commit(cx, &fi, "findme");
            }
            let ids: Vec<u32> = read(cx, ws, |w| w.tab_titles().into_iter().map(|t| t.0).collect()).unwrap_or_default();
            act(cx, ws, |w, win, cx| w.start_rename(ids[1], win, cx));
            if let Some(input) = read(cx, ws, |w| w.rename_input()).flatten() {
                type_jakeop(cx, &input).await;
            }
        }
        "look-menu" => {
            act(cx, ws, |w, _, cx| {
                w.notice("한 탭의 칸은 8개까지입니다", cx);
                w.notice("한 번에 32개까지 열 수 있습니다", cx);
            });
            let size = cx.update(|window, _| window.viewport_size()).unwrap();
            click(cx, point(size.width / 4., size.height / 3.), MouseButton::Right, 1, true);
        }
        _ => {
            act(cx, ws, |w, win, cx| w.run(Action::Shortcuts, win, cx));
        }
    }
}

// ---- step 4 ----------------------------------------------------------------------------------------------------

fn key_mods(cx: &mut Cx, name: &str, ctrl: bool, alt: bool, shift: bool) {
    let keystroke = Keystroke { modifiers: Modifiers { control: ctrl, alt, shift, ..Modifiers::default() }, key: name.into(), key_char: None };
    input(cx, PlatformInput::KeyDown(KeyDownEvent { keystroke, is_held: false, prefer_character_input: false }));
}

/// The screen row holding `text`, and the column it starts at (one cell per character: ASCII only).
fn find_on_screen(e: &Engine, text: &str) -> Option<(usize, usize)> {
    e.screen_text().iter().enumerate().find_map(|(r, row)| row.find(text).map(|c| (r, c)))
}

async fn links(cx: &mut Cx, ws: &WeakEntity<Workspace>, id: PaneId, e: &Arc<Engine>) {
    prompt(cx, e).await;
    e.write(b"Write-Output (\"`e]8;;https://docs.example/x`e\\the docs`e]8;;`e\\ after\"); Write-Output 'see https://example.com/a?b=1. ok'\r");
    until(cx, 5000, || has_row(e, "the docs after") && has_row(e, "see https://example.com/a?b=1. ok")).await;
    wait(cx, 200).await;
    // Whether the marked link reached the grid. Now and then (12/16 evening, mostly in full runs) the bytes from
    // ConPTY carried "the docs after" without its OSC 8 (a raw capture showed it; mine gets the same bytes): then
    // there is no link to Ctrl+click and only the plain address is checked.
    let marked_cells = {
        use alacritty_terminal::grid::Dimensions;
        use alacritty_terminal::index::{Column, Line, Point as P};
        let t = e.term.lock().unwrap();
        let cells = (0..t.screen_lines() as i32).flat_map(|l| (0..t.columns()).map(move |c| P::new(Line(l), Column(c))));
        cells.filter(|&p| t.grid()[p].hyperlink().is_some()).count()
    };
    smoke::set("osc8_cells", marked_cells);
    let Some(view) = read(cx, ws, |w| w.view(id)).flatten() else { return smoke::check(false, "no view") };
    let at = |cx: &mut Cx, text: &str, dx: usize| {
        let (r, c) = find_on_screen(e, text)?;
        view.read_with(cx, |v, _| v.cell_center(r, c + dx))
    };
    let (Some(marked), Some(plain)) = (at(cx, "the docs after", 5), at(cx, "see https://example.com", 8)) else {
        return smoke::check(false, format!("link rows not found: {:?}", e.screen_text()));
    };
    let opened = |cx: &Cx| read(cx, ws, |w| w.opened_links.clone()).unwrap_or_default();
    for p in [marked, plain] {
        click(cx, p, MouseButton::Left, 1, false);
        wait(cx, 50).await;
    }
    smoke::check(opened(cx).is_empty(), format!("a plain click opened {:?}", opened(cx)));
    let ctrl = Modifiers { control: true, ..Modifiers::default() };
    for p in [marked, plain] {
        input(cx, PlatformInput::MouseMove(MouseMoveEvent { position: p, pressed_button: None, modifiers: ctrl }));
        input(cx, PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Left, position: p, modifiers: ctrl, click_count: 1, first_mouse: false }));
        input(cx, PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position: p, modifiers: ctrl, click_count: 1 }));
        wait(cx, 50).await;
    }
    let got = opened(cx);
    smoke::set("opened", format!("{got:?}"));
    let want: &[&str] = if marked_cells > 0 { &["https://docs.example/x", "https://example.com/a?b=1"] } else { &["https://example.com/a?b=1"] };
    smoke::check(got == want, format!("Ctrl+click opened {got:?}"));
    smoke::check(e.term.lock().unwrap().selection.is_none(), "Ctrl+click on a link selected text");
    // Alt+click on the line being typed moves PowerShell's cursor there (arrows): X typed then lands before c.
    e.write(b"\x03");
    prompt(cx, e).await;
    e.write(b"Write-Output abcdef");
    until(cx, 3000, || find_on_screen(e, "Write-Output abcdef").is_some()).await;
    wait(cx, 300).await;
    if let Some(p) = at(cx, "Write-Output abcdef", 15) {
        let alt = Modifiers { alt: true, ..Modifiers::default() };
        input(cx, PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Left, position: p, modifiers: alt, click_count: 1, first_mouse: false }));
        input(cx, PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position: p, modifiers: alt, click_count: 1 }));
        wait(cx, 400).await;
        e.write(b"X\r");
        let moved = until(cx, 5000, || has_row(e, "abXcdef")).await;
        smoke::check(moved, format!("Alt+click did not move the cursor: {:?}", e.tail_lines(3)));
        smoke::check(e.term.lock().unwrap().selection.is_none(), "Alt+click selected text");
    } else {
        smoke::check(false, "the typed line was not found");
    }
    // The wheel scrolls back a notch's lines; with Alt five times as many (xterm.js's fast scroll).
    e.write(b"1..300 | % { \"line $_\" }\r");
    until(cx, 5000, || has_row(e, "line 300")).await;
    wait(cx, 300).await;
    if let Some(mid) = view.read_with(cx, |v, _| v.cell_center(5, 10)) {
        let offset = || e.term.lock().unwrap().grid().display_offset();
        let wheel = |cx: &mut Cx, alt: bool| {
            let modifiers = Modifiers { alt, ..Modifiers::default() };
            input(cx, PlatformInput::Scroll(gpui::ScrollEvent { position: mid, delta: gpui::ScrollDelta::Lines(point(0., 1.)), modifiers, ..Default::default() }));
        };
        wheel(cx, false);
        wait(cx, 100).await;
        let plain = offset();
        e.term.lock().unwrap().scroll_display(alacritty_terminal::grid::Scroll::Bottom);
        wheel(cx, true);
        wait(cx, 100).await;
        let fast = offset();
        smoke::set("wheel", format!("{plain} / alt {fast}"));
        smoke::check(plain > 0 && fast == plain * 5, format!("wheel {plain}, Alt+wheel {fast}"));
        e.term.lock().unwrap().scroll_display(alacritty_terminal::grid::Scroll::Bottom);
    }
    // Alt+drag takes a block of columns (xterm.js's column selection); Shift+click grows a selection to the click.
    wait(cx, 200).await;
    let side = |cx: &mut Cx, text: &str, col: usize, right: bool| {
        let (c, next) = (at(cx, text, col)?, at(cx, text, col + 1)?);
        let q = (next.x - c.x) / 4.;
        Some(point(if right { c.x + q } else { c.x - q }, c.y))
    };
    let ends = (side(cx, "line 297", 2, false), side(cx, "line 299", 6, true), side(cx, "line 297", 0, false), side(cx, "line 297", 3, true));
    let grow = side(cx, "line 298", 7, true);
    let (Some(a), Some(b), Some(c), Some(d), Some(g)) = (ends.0, ends.1, ends.2, ends.3, grow) else {
        return smoke::check(false, format!("line rows not found: {:?}", e.screen_text()));
    };
    let drag = |cx: &mut Cx, from: Point<Pixels>, to: Point<Pixels>, modifiers: Modifiers| {
        let left = MouseButton::Left;
        input(cx, PlatformInput::MouseDown(MouseDownEvent { button: left, position: from, modifiers, click_count: 1, first_mouse: false }));
        input(cx, PlatformInput::MouseMove(MouseMoveEvent { position: to, pressed_button: Some(left), modifiers }));
        input(cx, PlatformInput::MouseUp(MouseUpEvent { button: left, position: to, modifiers, click_count: 1 }));
    };
    let taken = || e.term.lock().unwrap().selection_to_string().unwrap_or_default();
    drag(cx, a, b, Modifiers { alt: true, ..Modifiers::default() });
    wait(cx, 100).await;
    let block = taken();
    drag(cx, c, d, Modifiers::default());
    wait(cx, 100).await;
    let word = taken();
    drag(cx, g, g, Modifiers { shift: true, ..Modifiers::default() });
    wait(cx, 100).await;
    let grown = taken();
    smoke::set("select", format!("block {block:?}, drag {word:?}, shift {grown:?}"));
    smoke::check(block == "ne 29\nne 29\nne 29", format!("Alt+drag took {block:?}"));
    smoke::check(word == "line" && grown == "line 297\nline 298", format!("drag {word:?}, then Shift+click {grown:?}"));
    e.term.lock().unwrap().selection = None;
    // A selection dragged above the pane scrolls back while the pointer stays out there (xterm.js's drag scroll), and
    // takes the rows it passes.
    let left = MouseButton::Left;
    let above = point(c.x, c.y - px(1000.));
    input(cx, PlatformInput::MouseDown(MouseDownEvent { button: left, position: c, modifiers: Modifiers::default(), click_count: 1, first_mouse: false }));
    input(cx, PlatformInput::MouseMove(MouseMoveEvent { position: above, pressed_button: Some(left), modifiers: Modifiers::default() }));
    wait(cx, 400).await;
    let scrolled = e.term.lock().unwrap().grid().display_offset();
    input(cx, PlatformInput::MouseUp(MouseUpEvent { button: left, position: above, modifiers: Modifiers::default(), click_count: 1 }));
    wait(cx, 150).await;
    let after_up = e.term.lock().unwrap().grid().display_offset();
    wait(cx, 200).await;
    let still = e.term.lock().unwrap().grid().display_offset();
    let rows = taken().lines().count();
    smoke::set("drag_scroll", format!("offset {scrolled}, rows {rows}, after up {after_up}/{still}"));
    smoke::check(scrolled >= 30 && rows > scrolled && after_up == still, format!("drag above the pane: offset {scrolled}, {rows} rows taken, {after_up} -> {still} after the button came up"));
    e.term.lock().unwrap().selection = None;
    e.term.lock().unwrap().scroll_display(alacritty_terminal::grid::Scroll::Bottom);
    scrollbar(cx, &view, e, c).await;
    // Output while another tab is in front: back on this tab the bar does not flash (mine's hidden xterm showed
    // and hid it unseen). The pointer was over the pane when the tab changed and is elsewhere on coming back: the
    // bar does not stay up either (the pane heard no leave).
    let none = Modifiers::default();
    input(cx, PlatformInput::MouseMove(MouseMoveEvent { position: c, pressed_button: None, modifiers: none }));
    wait(cx, 200).await;
    let before = view.read_with(cx, |v, _| v.bar_state()).map_or(0., |b| b.3);
    if act(cx, ws, |w, win, cx| w.new_tab(win, cx)).flatten().is_some() {
        wait(cx, 300).await;
        e.write(b"1..5 | % { \"hidden $_\" }\r");
        until(cx, 5000, || has_row(e, "hidden 5")).await;
        input(cx, PlatformInput::MouseMove(MouseMoveEvent { position: point(c.x, px(-20.)), pressed_button: None, modifiers: none }));
        wait(cx, 300).await;
        act(cx, ws, |w, win, cx| w.activate(Some(0), win, cx));
        wait(cx, 150).await;
        let back = view.read_with(cx, |v, _| v.bar_state()).map_or(0., |b| b.3);
        smoke::set("bar_after_tab", format!("{before} -> {back}"));
        smoke::check(before == 1. && back == 0., format!("over the pane {before}; back on the tab the bar shows ({back})"));
        act(cx, ws, |w, win, cx| w.close_tab(1, win, cx));
    } else {
        smoke::check(false, "no second tab");
    }
}

/// The scrollbar (xterm.js 6's, as in mine), with 300 lines scrolled off: the text stops short of it; it shows with
/// the pointer over the pane; its slider dragged scrolls back (and goes back with the pointer far beside it); a press
/// on the track jumps there; nothing is selected; it fades once the pointer leaves, and output shows it for a moment.
async fn scrollbar(cx: &mut Cx, view: &gpui::Entity<crate::terminal_view::TerminalView>, e: &Arc<Engine>, inside: Point<Pixels>) {
    let left = MouseButton::Left;
    let none = Modifiers::default();
    let to = |cx: &mut Cx, p: Point<Pixels>, held: bool| {
        input(cx, PlatformInput::MouseMove(MouseMoveEvent { position: p, pressed_button: held.then_some(MouseButton::Left), modifiers: Modifiers::default() }));
    };
    let bar = |cx: &mut Cx| view.read_with(cx, |v, _| v.bar_state());
    let offset = || e.term.lock().unwrap().grid().display_offset();
    to(cx, inside, false);
    wait(cx, 250).await;
    let Some((track, top, len, shown)) = bar(cx) else { return smoke::check(false, "no scrollbar with lines scrolled off") };
    let cols = e.size().0;
    let (last, before) = (view.read_with(cx, |v, _| v.cell_center(0, cols - 1)), view.read_with(cx, |v, _| v.cell_center(0, cols - 2)));
    let (Some(last), Some(before)) = (last, before) else { return smoke::check(false, "no cells") };
    let cw = last.x - before.x;
    let gap = f32::from(track.origin.x - (last.x + cw / 2.));
    smoke::check(gap >= -0.5 && gap < f32::from(cw), format!("text ends {gap} px before the bar (cell {})", f32::from(cw)));
    smoke::check(shown == 1. && (top + len - f32::from(track.size.height)).abs() < 1.5, format!("over the pane: opacity {shown}, slider {top}+{len} of {}", f32::from(track.size.height)));
    // The slider held and moved up half the track: the view scrolls back; far beside the bar it goes back down.
    let grab = point(track.center().x, track.origin.y + px(top + len / 2.));
    let up = point(grab.x, grab.y - track.size.height / 2.);
    input(cx, PlatformInput::MouseDown(MouseDownEvent { button: left, position: grab, modifiers: none, click_count: 1, first_mouse: false }));
    to(cx, up, true);
    wait(cx, 50).await;
    let dragged = (offset(), bar(cx).map(|b| b.1));
    to(cx, point(up.x - px(200.), up.y), true);
    wait(cx, 50).await;
    let beside = offset();
    to(cx, up, true);
    input(cx, PlatformInput::MouseUp(MouseUpEvent { button: left, position: up, modifiers: none, click_count: 1 }));
    wait(cx, 50).await;
    let held_after = offset();
    // A press at the top of the track: the slider's middle goes there (the oldest lines).
    let history = {
        use alacritty_terminal::grid::Dimensions;
        e.term.lock().unwrap().grid().history_size()
    };
    let near_top = point(track.center().x, track.origin.y + px(2.));
    input(cx, PlatformInput::MouseDown(MouseDownEvent { button: left, position: near_top, modifiers: none, click_count: 1, first_mouse: false }));
    input(cx, PlatformInput::MouseUp(MouseUpEvent { button: left, position: near_top, modifiers: none, click_count: 1 }));
    wait(cx, 50).await;
    let jumped = offset();
    let selected = e.term.lock().unwrap().selection.is_some();
    smoke::set("scrollbar", format!("gap {gap:.1}, slider {top}+{len}, drag {dragged:?}, beside {beside}, after up {held_after}, track top {jumped}/{history}"));
    let half = f32::from(track.size.height) / 2.;
    smoke::check(dragged.0 > 0 && dragged.1.is_some_and(|t| (t - (top - half)).abs() < 1.5), format!("slider dragged up {half} px: offset {}, slider at {:?}", dragged.0, dragged.1));
    smoke::check(beside == 0 && held_after == dragged.0, format!("far beside the bar: offset {beside} (want 0); back and let go: {held_after}"));
    smoke::check(jumped == history && !selected, format!("press at the track's top: offset {jumped} of {history}, selected {selected}"));
    // The pointer leaves the pane: it fades out (not at once).
    let out = point(track.center().x, track.origin.y - px(20.));
    to(cx, out, false);
    wait(cx, 60).await;
    let fading = bar(cx).map_or(0., |b| b.3);
    wait(cx, 1000).await;
    let after = bar(cx).map_or(-1., |b| b.3);
    smoke::check(fading > 0. && fading < 1. && after == 0., format!("left the pane: opacity {fading} then {after}"));
    // Output scrolls: shown for a moment, then gone again.
    e.term.lock().unwrap().scroll_display(alacritty_terminal::grid::Scroll::Bottom);
    e.write(b"1..3 | % { \"more $_\" }\r");
    let (mut seen, mut later) = (0f32, -1f32);
    for _ in 0..80 {
        wait(cx, 50).await;
        let o = bar(cx).map_or(0., |b| b.3);
        seen = seen.max(o);
        if seen > 0.5 && o == 0. {
            later = o;
            break;
        }
    }
    smoke::set("scrollbar_fade", format!("leaving {fading:.2} then {after}; output {seen:.2} then {later}"));
    smoke::check(seen > 0.5 && later == 0., format!("output: opacity up to {seen}, then {later} (want 0 within 4 s)"));
}

/// Writes the smoke's settings.toml (its own data folder) and waits until the window has applied it.
async fn save_settings(cx: &mut Cx, text: &str) {
    let _ = std::fs::write(nook::config::path(), text);
    // The watcher waits 150 ms for editors that write twice.
    wait(cx, 700).await;
}

async fn settings(cx: &mut Cx, ws: &WeakEntity<Workspace>, id: PaneId, e: &Arc<Engine>) {
    prompt(cx, e).await;
    let font = |cx: &Cx| read(cx, ws, |w| w.font_px()).unwrap_or(0.);
    let tabs = |cx: &Cx| read(cx, ws, |w| w.tab_titles().len()).unwrap_or(0);
    let notices = |cx: &Cx| read(cx, ws, |w| w.overlay_state().2.join(" | ")).unwrap_or_default();
    smoke::check(font(cx) == 14., format!("font {} at start", font(cx)));
    let cols_before = e.size().0;
    save_settings(
        cx,
        "[terminal]\nfont_size = 18\nright_click = \"menu\"\nconfirm_multiline_paste = true\nbogus = 1\n\n[keys]\nnew-tab = \"Ctrl+Shift+Y\"\ncopy = \"Ctrl+Hyper\"\n",
    )
    .await;
    smoke::check(font(cx) == 18., format!("font {} after saving 18", font(cx)));
    let n = notices(cx);
    smoke::check(n.contains("모르는 설정: terminal.bogus") && n.contains("읽을 수 없는 키: copy = Ctrl+Hyper"), format!("notices: {n}"));
    until(cx, 2000, || e.size().0 < cols_before).await;
    smoke::set("cols", format!("{cols_before} -> {}", e.size().0));
    smoke::check(e.size().0 < cols_before, "the shell kept its width after a bigger font");
    // The new key opens a tab; the old one is the shell's now.
    key_mods(cx, "y", true, false, true);
    smoke::check(tabs(cx) == 2, format!("Ctrl+Shift+Y: {} tabs", tabs(cx)));
    key_mods(cx, "t", true, false, true);
    smoke::check(tabs(cx) == 2, "Ctrl+Shift+T still opened a tab");
    act(cx, ws, |w, win, cx| w.run(Action::Tab(1), win, cx));
    // Ctrl+= and Ctrl+0 on top of it.
    key_mods(cx, "=", true, false, false);
    smoke::check(font(cx) == 19., format!("Ctrl+= gave {}", font(cx)));
    key_mods(cx, "0", true, false, false);
    smoke::check(font(cx) == 18., format!("Ctrl+0 gave {}", font(cx)));
    // Alt+Shift+= arrives as "+" without Shift: still a split.
    key_mods(cx, "+", false, true, false);
    let panes = read(cx, ws, |w| w.active_tab().map(|t| t.root.pane_ids().len())).flatten().unwrap_or(0);
    smoke::check(panes == 2, format!("Alt+Shift+=: {panes} panes"));
    act(cx, ws, |w, win, cx| w.focus_pane(id, win, cx));
    // right_click = "menu": a plain right click opens it.
    wait(cx, 200).await;
    let Some(view) = read(cx, ws, |w| w.view(id)).flatten() else { return smoke::check(false, "no view") };
    let Some(mid) = view.read_with(cx, |v, _| v.cell_center(2, 10)) else { return smoke::check(false, "not drawn") };
    click(cx, mid, MouseButton::Right, 1, false);
    wait(cx, 50).await;
    smoke::check(read(cx, ws, |w| w.overlay_state().0.is_some()).unwrap_or(false), "right click did not open the menu");
    key(cx, "escape", false);
    // A paste with line breaks asks first; yes pastes it.
    act(cx, ws, |w, win, cx| w.ask_paste(id, "Write-Output ('pasted' + '-one')\r\nWrite-Output ('pasted' + '-two')\r\n".into(), win, cx));
    let q = read(cx, ws, |w| w.overlay_state().1).flatten().unwrap_or_default();
    smoke::check(q == "2줄 붙여넣을까요?", format!("paste question {q:?}"));
    key(cx, "enter", false);
    until(cx, 5000, || has_row(e, "pasted-one") && has_row(e, "pasted-two")).await;
    smoke::check(has_row(e, "pasted-one") && has_row(e, "pasted-two"), "the confirmed paste did not run");
    // Files dropped on the pane: their paths typed in, quoted for PowerShell.
    prompt(cx, e).await;
    let paths = gpui::ExternalPaths(vec![std::path::PathBuf::from("C:\\My Files\\a b.txt"), std::path::PathBuf::from("D:\\x.txt")].into());
    input(cx, PlatformInput::FileDrop(gpui::FileDropEvent::Entered { position: mid, paths }));
    input(cx, PlatformInput::FileDrop(gpui::FileDropEvent::Submit { position: mid }));
    let typed = "'C:\\My Files\\a b.txt' D:\\x.txt";
    // The line may wrap in a narrow pane: read it unwrapped.
    until(cx, 3000, || e.recent_text(5).ends_with(typed)).await;
    smoke::check(e.recent_text(5).ends_with(typed), format!("dropped paths not typed: {:?}", e.recent_text(2)));
    e.write(b"\x1b");
    // A program that wants the mouse (SGR reports): a left click there is its press and release at that cell, not
    // a selection here.
    if let Some(echo) = nook::paths::env("NOOK_SMOKE_MOUSE_ECHO") {
        prompt(cx, e).await;
        e.write(format!("cls; node '{}'\r", echo.to_string_lossy()).as_bytes());
        if until(cx, 8000, || has_row(e, "mouse-ready")).await {
            let Some(at) = view.read_with(cx, |v, _| v.cell_center(3, 7)) else { return smoke::check(false, "not drawn") };
            click(cx, at, MouseButton::Left, 1, false);
            until(cx, 5000, || e.screen_text().iter().any(|r| r.starts_with("got:"))).await;
            let got = e.screen_text().into_iter().find(|r| r.starts_with("got:")).unwrap_or_default();
            // ESC [ < 0 ; 8 ; 4 M, then the same with m.
            let want = format!("got:{}{}", hex(b"\x1b[<0;8;4M"), hex(b"\x1b[<0;8;4m"));
            smoke::set("mouse", got.clone());
            smoke::check(got == want, format!("mouse reports: {got}"));
            smoke::check(e.term.lock().unwrap().selection.is_none(), "the click also selected");
        } else {
            smoke::check(false, "the mouse echo did not start");
        }
        // A program that asked to hear of focus (xterm 1004): the keyboard going to another pane and back is told
        // (ESC [ O, then ESC [ I), through the console.
        let focus_echo = echo.to_string_lossy().replace("mouse-echo.mjs", "focus-echo.mjs");
        prompt(cx, e).await;
        e.write(format!("cls; node '{focus_echo}'\r").as_bytes());
        if until(cx, 8000, || has_row(e, "focus-ready")).await {
            wait(cx, 200).await;
            let other = act(cx, ws, |w, win, cx| w.split_focused(Dir::Row, win, cx)).flatten();
            wait(cx, 400).await;
            act(cx, ws, |w, win, cx| w.focus_pane(id, win, cx));
            until(cx, 5000, || e.screen_text().iter().any(|r| r.starts_with("got:"))).await;
            let got = e.screen_text().into_iter().find(|r| r.starts_with("got:")).unwrap_or_default();
            smoke::set("focus", got.clone());
            smoke::check(got.contains(&hex(b"\x1b[O")) && got.contains(&hex(b"\x1b[I")), format!("focus reports: {got}"));
            if let Some(o) = other {
                act(cx, ws, |w, win, cx| w.close_pane(o, win, cx));
                wait(cx, 300).await;
            }
        } else {
            smoke::check(false, "the focus echo did not start");
        }
    }
    // A file that does not parse: a notice, and the settings in force stay.
    save_settings(cx, "[terminal\nfont_size = 30\n").await;
    smoke::check(font(cx) == 18., format!("a broken file changed the font to {}", font(cx)));
    smoke::check(notices(cx).contains("설정 파일을 읽지 못해"), format!("no notice for a broken file: {}", notices(cx)));
    // A file that is not text (not UTF-8) the same: not the defaults (they would drop the paste question).
    let _ = std::fs::write(nook::config::path(), b"[terminal]\nfont_size = 30\n\xff");
    wait(cx, 700).await;
    smoke::check(font(cx) == 18., format!("an unreadable file changed the font to {}", font(cx)));
    let still = read(cx, ws, |w| w.view(id).map(|_| ())).flatten().is_some();
    smoke::check(still, "the pane went away");
}

async fn look_link(cx: &mut Cx, ws: &WeakEntity<Workspace>, id: PaneId, e: &Arc<Engine>) {
    prompt(cx, e).await;
    e.write(b"Write-Output 'see https://example.com/a?b=1. ok'\r");
    until(cx, 5000, || has_row(e, "see https://example.com/a?b=1. ok")).await;
    wait(cx, 300).await;
    let Some(view) = read(cx, ws, |w| w.view(id)).flatten() else { return };
    let Some((r, c)) = find_on_screen(e, "see https://example.com/a?b=1. ok") else { return };
    let Some(p) = view.read_with(cx, |v, _| v.cell_center(r, c + 10)) else { return };
    let ctrl = Modifiers { control: true, ..Modifiers::default() };
    input(cx, PlatformInput::MouseMove(MouseMoveEvent { position: p, pressed_button: None, modifiers: ctrl }));
}

// ---- phase 2 step 1: workspaces ---------------------------------------------------------------------------------

/// The shell's folder, asked of the shell itself (`(Get-Location).Path`, printed with a marker).
async fn shell_dir(cx: &mut Cx, e: &Arc<Engine>, tag: &str) -> String {
    let marker = format!("dir-{tag}:");
    e.write(format!("Write-Output ('{marker}' + (Get-Location).Path)\r").as_bytes());
    until(cx, 5000, || e.screen_text().iter().any(|r| r.starts_with(&marker))).await;
    e.screen_text().iter().find_map(|r| r.strip_prefix(&marker).map(str::to_string)).unwrap_or_default()
}

fn pick() -> String {
    nook::paths::env("NOOK_SMOKE_PICK").map(|p| p.to_string_lossy().to_lowercase()).unwrap_or_default()
}

async fn workspaces_a(cx: &mut Cx, ws: &WeakEntity<Workspace>, first: &Arc<Engine>) {
    prompt(cx, first).await;
    let spaces = |cx: &Cx| read(cx, ws, |w| w.spaces_state()).unwrap();
    smoke::check(spaces(cx).0.len() == 1, format!("first run: {} workspaces", spaces(cx).0.len()));
    act(cx, ws, |w, win, cx| w.split_focused(Dir::Row, win, cx));
    act(cx, ws, |w, win, cx| w.new_tab(win, cx));
    // A second workspace from the folder picker: its tab's shell starts in that folder.
    act(cx, ws, |w, win, cx| w.add_ws(win, cx));
    let (list, active, _) = spaces(cx);
    smoke::check(list.len() == 2 && active == list[1].id, format!("after adding: {} workspaces, {active} in front", list.len()));
    let Some(third) = read(cx, ws, |w| w.focused()).flatten() else { return smoke::check(false, "no tab in the new workspace") };
    let e3 = read(cx, ws, |w| w.engine(third)).flatten().unwrap();
    prompt(cx, &e3).await;
    let dir = shell_dir(cx, &e3, "a").await.to_lowercase();
    smoke::check(dir == pick(), format!("new workspace's shell in {dir:?}, wanted {:?}", pick()));
    // Its last tab closed: its home screen, the window open, no other workspace's tab in the strip.
    let tab3 = read(cx, ws, |w| w.active_tab().map(|t| t.id)).flatten().unwrap();
    act(cx, ws, |w, win, cx| w.ask_close_tab(tab3, win, cx));
    let home = read(cx, ws, |w| w.active_tab().is_none() && w.strip_tabs() == 0).unwrap_or(false);
    smoke::check(home, "after closing the workspace's last tab: not its home screen, or other tabs in the strip");
    wait(cx, 100).await;
    smoke::check(read(cx, ws, |w| w.clock_pending()).unwrap_or(false), "no clock timer on the home screen");
    // A new tab from there opens in that workspace's folder.
    act(cx, ws, |w, win, cx| w.new_tab(win, cx));
    let Some(again) = read(cx, ws, |w| w.focused()).flatten() else { return smoke::check(false, "no new tab from home") };
    let ea = read(cx, ws, |w| w.engine(again)).flatten().unwrap();
    prompt(cx, &ea).await;
    let dir = shell_dir(cx, &ea, "b").await.to_lowercase();
    smoke::check(dir == pick(), format!("new tab from home in {dir:?}"));
    // Back to the first workspace: its two tabs; the other workspace's shell keeps running.
    let first_ws = spaces(cx).0[0].id.clone();
    act(cx, ws, |w, win, cx| w.switch_ws(&first_ws, win, cx));
    wait(cx, 600).await;
    smoke::check(read(cx, ws, |w| w.strip_tabs()).unwrap_or(0) == 2, "the first workspace does not show its two tabs");
    smoke::check(!ea.exited(), "the other workspace's shell ended");
    smoke::check(!read(cx, ws, |w| w.clock_pending()).unwrap_or(true), "the clock timer still runs with a tab in front");
    // The tab shown there is remembered across a visit home and another workspace.
    let ids: Vec<u32> = read(cx, ws, |w| w.tab_titles().into_iter().map(|t| t.0).collect()).unwrap_or_default();
    let second_tab = ids[1];
    act(cx, ws, |w, win, cx| w.activate_id(second_tab, win, cx));
    act(cx, ws, |w, win, cx| w.run(Action::Home, win, cx));
    let other_ws = spaces(cx).0[1].id.clone();
    act(cx, ws, |w, win, cx| w.switch_ws(&other_ws, win, cx));
    act(cx, ws, |w, win, cx| w.switch_ws(&first_ws, win, cx));
    let back = read(cx, ws, |w| w.active_tab().map(|t| t.id)).flatten();
    smoke::check(back == Some(second_tab), format!("back in the workspace: tab {back:?}, wanted {second_tab}"));
    act(cx, ws, |w, win, cx| w.toggle_sidebar(win, cx));
    smoke::check(spaces(cx).2, "the sidebar did not widen");
    // The name box: Enter while composing is the IME's; Tab to 취소 then Enter keeps the name.
    let second = spaces(cx).0[1].id.clone();
    act(cx, ws, |w, win, cx| w.ask_rename_ws(&second, win, cx));
    if let Some(input) = read(cx, ws, |w| w.modal_input()).flatten() {
        mark(cx, &input, "작");
        key(cx, "enter", false);
        smoke::check(read(cx, ws, |w| w.modal_input().is_some()).unwrap_or(false), "Enter while composing answered the name box");
        commit(cx, &input, "x");
        key(cx, "tab", false);
        key(cx, "enter", false);
        smoke::check(spaces(cx).0[1].name == "pick", format!("Tab, Enter renamed to {:?}", spaces(cx).0[1].name));
    }
    // Renamed through the name box (typed in, Enter).
    act(cx, ws, |w, win, cx| w.ask_rename_ws(&second, win, cx));
    let Some(input) = read(cx, ws, |w| w.modal_input()).flatten() else { return smoke::check(false, "no name box") };
    commit(cx, &input, "smoke-둘째");
    key(cx, "enter", false);
    smoke::check(spaces(cx).0[1].name == "smoke-둘째", format!("renamed to {:?}", spaces(cx).0[1].name));
    smoke::check(read(cx, ws, |w| w.overlay_state().1.is_none()).unwrap_or(false), "the name box stayed open");
    act(cx, ws, |w, _, _| w.save_now());
}

async fn workspaces_b(cx: &mut Cx, ws: &WeakEntity<Workspace>, first: &Arc<Engine>) {
    prompt(cx, first).await;
    let (list, _, wide) = read(cx, ws, |w| w.spaces_state()).unwrap();
    smoke::check(list.len() == 2, format!("restored {} workspaces", list.len()));
    smoke::check(wide, "the wide sidebar was not restored");
    smoke::check(list.get(1).is_some_and(|s| s.name == "smoke-둘째"), format!("names: {:?}", list.iter().map(|s| &s.name).collect::<Vec<_>>()));
    let file = nook::workspaces::load(&nook::workspaces::path()).unwrap_or_default();
    let no_tabs = file["workspaces"].as_array().is_some_and(|a| a.iter().all(|w| w["tabs"].as_array().is_some_and(|t| t.is_empty()) && w["active_tab_id"].is_null()));
    smoke::check(no_tabs, "the saved file holds tabs");
    smoke::check(read(cx, ws, |w| w.tab_titles().len()).unwrap_or(0) == 1, "tabs after the restart: not only the test's own");
    smoke::check(crate::term_engine::live_engines() == 1, format!("{} shells running after the restart", crate::term_engine::live_engines()));
    // The second workspace opens on its home screen; a new tab there starts in its folder.
    let second = list[1].id.clone();
    act(cx, ws, |w, win, cx| w.switch_ws(&second, win, cx));
    smoke::check(read(cx, ws, |w| w.active_tab().is_none()).unwrap_or(false), "workspace 2 did not open on its home screen");
    act(cx, ws, |w, win, cx| w.new_tab(win, cx));
    let Some(other) = read(cx, ws, |w| w.focused()).flatten() else { return smoke::check(false, "no tab in workspace 2") };
    let eo = read(cx, ws, |w| w.engine(other)).flatten().unwrap();
    prompt(cx, &eo).await;
    let dir = shell_dir(cx, &eo, "c").await.to_lowercase();
    smoke::check(dir == pick(), format!("workspace 2's shell in {dir:?}"));
}

async fn look_spaces(cx: &mut Cx, ws: &WeakEntity<Workspace>, e: &Arc<Engine>, name: &str) {
    prompt(cx, e).await;
    act(cx, ws, |w, win, cx| w.new_tab(win, cx));
    act(cx, ws, |w, win, cx| w.add_folder(&std::env::temp_dir().join("mine-native-smoke").join("pick").to_string_lossy(), win, cx));
    wait(cx, 1500).await;
    if name == "look-home" {
        act(cx, ws, |w, win, cx| w.run(Action::Home, win, cx));
    } else {
        let first = read(cx, ws, |w| w.spaces_state().0[0].id.clone()).unwrap();
        act(cx, ws, |w, win, cx| w.switch_ws(&first, win, cx));
        act(cx, ws, |w, win, cx| w.split_focused(Dir::Row, win, cx));
        act(cx, ws, |w, win, cx| w.toggle_sidebar(win, cx));
    }
}

// ---- phase 2 step 2: agents ------------------------------------------------------------------------------------

use crate::agent_state::State as AgentSt;
use nook::agents::Kind;

/// A line typed into pane `id` the way the user types it (text through the input handler, then Enter as a key): the
/// pane must be in front with the keyboard.
async fn type_line(cx: &mut Cx, ws: &WeakEntity<Workspace>, id: PaneId, text: &str) {
    act(cx, ws, |w, win, cx| w.focus_pane(id, win, cx));
    let Some(view) = read(cx, ws, |w| w.view(id)).flatten() else { return };
    let _ = view.update_in(cx, |v, window, cx| v.replace_text_in_range(None, text, window, cx));
    wait(cx, 30).await;
    key(cx, "enter", false);
}

fn agent_of(cx: &Cx, ws: &WeakEntity<Workspace>, id: PaneId) -> Option<(AgentSt, String)> {
    read(cx, ws, |w| w.agent_shown(id)).flatten()
}

async fn agent_tab(cx: &mut Cx, ws: &WeakEntity<Workspace>, kind: Kind, ready: &str) -> Option<(PaneId, Arc<Engine>)> {
    let id = act(cx, ws, |w, win, cx| w.new_tab_kind(kind, win, cx)).flatten()?;
    let e = read(cx, ws, |w| w.engine(id)).flatten()?;
    until(cx, 10000, || e.screen_text().iter().any(|r| r.contains(ready))).await;
    // Its first check settles it (starting shows as idle anyway).
    wait(cx, 1500).await;
    Some((id, e))
}

async fn agents(cx: &mut Cx, ws: &WeakEntity<Workspace>, first: &Arc<Engine>) {
    prompt(cx, first).await;
    let Some((claude, ce)) = agent_tab(cx, ws, Kind::Claude, "? for shortcuts").await else { return smoke::check(false, "no Claude tab") };
    smoke::check(ce.screen_text().iter().any(|r| r.contains("[fake:claude")), "the fake Claude did not start");
    // Watched work: running, then idle (not 끝남: the user saw it), no notice.
    type_line(cx, ws, claude, "work-finish").await;
    wait(cx, 300).await;
    smoke::check(agent_of(cx, ws, claude).is_some_and(|s| s.0 == AgentSt::Running), format!("after Enter: {:?}", agent_of(cx, ws, claude)));
    until(cx, 8000, || agent_of(cx, ws, claude).is_some_and(|s| s.0 == AgentSt::Idle)).await;
    smoke::check(agent_of(cx, ws, claude).is_some_and(|s| s.0 == AgentSt::Idle), format!("watched work ended as {:?}", agent_of(cx, ws, claude)));
    smoke::check(read(cx, ws, |w| w.overlay_state().2.is_empty()).unwrap_or(false), "a notice for watched work");
    // A question in the background: 확인 대기 and a notice; 보기 shows that pane.
    let Some((codex, _)) = agent_tab(cx, ws, Kind::Codex, "Ask Codex").await else { return smoke::check(false, "no Codex tab") };
    type_line(cx, ws, codex, "work-wait").await;
    wait(cx, 200).await;
    let claude_tab = read(cx, ws, |w| w.tab_titles()[1].0).unwrap();
    act(cx, ws, |w, win, cx| w.activate_id(claude_tab, win, cx));
    until(cx, 8000, || agent_of(cx, ws, codex).is_some_and(|s| s.0 == AgentSt::Waiting)).await;
    smoke::check(agent_of(cx, ws, codex).is_some_and(|s| s.0 == AgentSt::Waiting), format!("background question: {:?}", agent_of(cx, ws, codex)));
    let notices = read(cx, ws, |w| w.overlay_state().2).unwrap_or_default();
    smoke::check(notices.iter().any(|n| n == "확인 대기"), format!("notices: {notices:?}"));
    act(cx, ws, |w, win, cx| w.go_to_pane(codex, win, cx));
    smoke::check(read(cx, ws, |w| w.focused()).flatten() == Some(codex), "보기 did not show the asking pane");
    smoke::check(read(cx, ws, |w| w.overlay_state().2.is_empty()).unwrap_or(false), "the notice stayed after 보기");
    // Answered (Enter) while watched: running, then idle.
    type_line(cx, ws, codex, "").await;
    until(cx, 8000, || agent_of(cx, ws, codex).is_some_and(|s| s.0 == AgentSt::Idle)).await;
    smoke::check(agent_of(cx, ws, codex).is_some_and(|s| s.0 == AgentSt::Idle), format!("answered: {:?}", agent_of(cx, ws, codex)));
    // Work finished in the background: 끝남 until looked at.
    let Some((agy, _)) = agent_tab(cx, ws, Kind::Agy, "agy (fake)").await else { return smoke::check(false, "no agy tab") };
    type_line(cx, ws, agy, "work-finish").await;
    wait(cx, 200).await;
    act(cx, ws, |w, win, cx| w.activate_id(claude_tab, win, cx));
    until(cx, 12000, || agent_of(cx, ws, agy).is_some_and(|s| s.0 == AgentSt::Finished)).await;
    let fin = agent_of(cx, ws, agy);
    smoke::check(fin.as_ref().is_some_and(|s| s.0 == AgentSt::Finished), format!("background work: {fin:?}"));
    smoke::set("finished_label", fin.map(|s| s.1).unwrap_or_default());
    act(cx, ws, |w, win, cx| w.go_to_pane(agy, win, cx));
    smoke::check(agent_of(cx, ws, agy).is_some_and(|s| s.0 == AgentSt::Idle), "끝남 stayed after looking at it");
    // An exit with a code: 종료됨, the pane stays.
    act(cx, ws, |w, win, cx| w.go_to_pane(codex, win, cx));
    type_line(cx, ws, codex, "exit 1").await;
    until(cx, 8000, || agent_of(cx, ws, codex).is_some_and(|s| s.0 == AgentSt::Ended)).await;
    smoke::check(agent_of(cx, ws, codex).is_some_and(|s| s.0 == AgentSt::Ended && s.1 == "종료됨"), format!("after exit 1: {:?}", agent_of(cx, ws, codex)));
    // All resting: no check timer, no minutes timer.
    until(cx, 10000, || !read(cx, ws, |w| w.agent_check_pending()).unwrap_or(true)).await;
    smoke::check(!read(cx, ws, |w| w.agent_check_pending()).unwrap_or(true), "a check timer is left while every agent rests");
    smoke::check(!read(cx, ws, |w| w.elapsed_pending()).unwrap_or(true), "a minutes timer is left with no agent counting");
}

async fn agent_fail(cx: &mut Cx, ws: &WeakEntity<Workspace>, first: &Arc<Engine>) {
    prompt(cx, first).await;
    let Some(id) = act(cx, ws, |w, win, cx| w.new_tab_kind(Kind::Codex, win, cx)).flatten() else { return smoke::check(false, "no pane for the agent that failed") };
    let e = read(cx, ws, |w| w.engine(id)).flatten().unwrap();
    smoke::check(e.screen_text().iter().any(|r| r.contains("못 열었습니다")), format!("screen: {:?}", e.tail_lines(3)));
    smoke::check(agent_of(cx, ws, id).is_some_and(|s| s.0 == AgentSt::Ended), "not 종료됨");
    wait(cx, 200).await;
    act(cx, ws, |w, win, cx| w.focus_pane(id, win, cx));
    key(cx, "enter", false);
    wait(cx, 200).await;
    smoke::check(read(cx, ws, |w| w.engine(id).is_none()).unwrap_or(false), "Enter did not close the pane");
}

async fn look_agents(cx: &mut Cx, ws: &WeakEntity<Workspace>, e: &Arc<Engine>, name: &str) {
    prompt(cx, e).await;
    let Some((claude, _)) = agent_tab(cx, ws, Kind::Claude, "? for shortcuts").await else { return };
    let Some((codex, _)) = agent_tab(cx, ws, Kind::Codex, "Ask Codex").await else { return };
    type_line(cx, ws, codex, "work-wait").await;
    let claude_tab = read(cx, ws, |w| w.tab_titles()[1].0).unwrap();
    act(cx, ws, |w, win, cx| w.activate_id(claude_tab, win, cx));
    act(cx, ws, |w, win, cx| w.split_pane_kind(claude_tab, claude, Dir::Row, Kind::Agy, win, cx));
    type_line(cx, ws, claude, "work-finish").await;
    act(cx, ws, |w, win, cx| w.toggle_sidebar(win, cx));
    if name == "look-agents-home" {
        wait(cx, 2500).await;
        act(cx, ws, |w, win, cx| w.run(Action::Home, win, cx));
    }
}

// ---- phase 2 step 3: accounts ----------------------------------------------------------------------------------

async fn shell_var(cx: &mut Cx, e: &Arc<Engine>, var: &str, tag: &str) -> String {
    let marker = format!("var-{tag}:");
    e.write(format!("Write-Output ('{marker}' + $env:{var})\r").as_bytes());
    until(cx, 5000, || e.screen_text().iter().any(|r| r.starts_with(&marker))).await;
    e.screen_text().iter().find_map(|r| r.strip_prefix(&marker).map(str::to_string)).unwrap_or_default()
}

async fn accounts_smoke(cx: &mut Cx, ws: &WeakEntity<Workspace>, first: PaneId, e: &Arc<Engine>) {
    use nook::accounts::Vendor;
    // Never the real Headroom file or home folder.
    if nook::paths::env("HEADROOM_HOME").is_none() || nook::paths::env("NOOK_SMOKE_ACCOUNTS").is_none() {
        return smoke::check(false, "the accounts smoke needs its fake folders (HEADROOM_HOME, NOOK_SMOKE_ACCOUNTS=1)");
    }
    prompt(cx, e).await;
    let follows = read(cx, ws, |w| w.pane_accounts(first)).flatten().is_some_and(|a| a.2);
    smoke::check(follows, "the PowerShell tab does not follow account picks");
    // Add "회사" through the name box: picked for this workspace.
    act(cx, ws, |w, win, cx| w.ask_add_account(Vendor::Claude, win, cx));
    let Some(input) = read(cx, ws, |w| w.modal_input()).flatten() else { return smoke::check(false, "no name box") };
    commit(cx, &input, "회사");
    key(cx, "enter", false);
    wait(cx, 200).await;
    let (list, sel) = read(cx, ws, |w| w.accounts_state()).unwrap();
    smoke::set("accounts", format!("{list:?}"));
    smoke::check(list.iter().any(|a| a == "claude:회사") && sel.claude.as_deref() == Some("회사"), format!("after adding: {list:?} {:?}", sel.claude));
    let here = read(cx, ws, |w| w.active_space().map(|s| s.id.clone())).flatten().unwrap();
    smoke::check(read(cx, ws, |w| w.selected_name(Vendor::Claude, &here)).flatten().as_deref() == Some("회사"), "the workspace did not take the new account");
    // The open PowerShell tab shows it (and its next claude would use it); a new tab starts with its folder.
    smoke::check(read(cx, ws, |w| w.pane_accounts(first)).flatten().is_some_and(|a| a.0.as_deref() == Some("회사")), "the open tab did not follow");
    let Some(second) = act(cx, ws, |w, win, cx| w.new_tab(win, cx)).flatten() else { return smoke::check(false, "no new tab") };
    let e2 = read(cx, ws, |w| w.engine(second)).flatten().unwrap();
    prompt(cx, &e2).await;
    let dir = shell_var(cx, &e2, "CLAUDE_CONFIG_DIR", "a").await;
    smoke::set("claude_dir", dir.clone());
    let want = nook::accounts::list().unwrap_or_default().into_iter().find(|a| a.vendor == Vendor::Claude && a.name == "회사").map(|a| a.dir.display().to_string());
    smoke::check(want.as_deref() == Some(dir.as_str()), format!("new tab's CLAUDE_CONFIG_DIR {dir:?}, account folder {want:?}"));
    let pane = shell_var(cx, &e2, "MINE_PANE", "b").await;
    smoke::check(pane == second.to_string(), format!("MINE_PANE {pane:?}, pane {second}"));
    // The account menu: the pick marked, add, a new tab with them.
    act(cx, ws, |w, _, cx| w.account_menu(None, point(px(200.), px(200.)), cx));
    let rows = read(cx, ws, |w| w.overlay_state().0).flatten().unwrap_or_default();
    let labels: Vec<String> = rows.iter().map(|r| r.0.clone()).collect();
    smoke::check(labels.iter().any(|l| l == "✓ 회사") && labels.iter().any(|l| l == "+ Claude 계정 추가") && labels.iter().any(|l| l == "이 계정으로 새 탭"), format!("menu {labels:?}"));
    key(cx, "escape", false);
    let text = read(cx, ws, |w| w.account_text()).unwrap_or_default();
    smoke::check(text.starts_with("Claude 회사"), format!("status text {text:?}"));
    // A second workspace starts with the last pick; picking the default there leaves the first one's.
    act(cx, ws, |w, win, cx| w.add_ws(win, cx));
    let other = read(cx, ws, |w| w.active_space().map(|s| s.id.clone())).flatten().unwrap();
    smoke::check(other != here, "no second workspace");
    smoke::check(read(cx, ws, |w| w.selected_name(Vendor::Claude, &other)).flatten().as_deref() == Some("회사"), "the new workspace did not start with the last pick");
    act(cx, ws, |w, win, cx| w.select_account(Vendor::Claude, "default", win, cx));
    smoke::check(read(cx, ws, |w| w.selected_name(Vendor::Claude, &here)).flatten().as_deref() == Some("회사"), "a pick in the second workspace moved the first's");
    // A usage chip's tab uses that chip's account for itself; the workspace's pick stays.
    act(cx, ws, |w, win, cx| w.select_account(Vendor::Claude, "회사", win, cx));
    act(cx, ws, |w, win, cx| w.launch_as(Kind::Claude, false, Some((Vendor::Claude, "default".into())), win, cx));
    let chip_tab = read(cx, ws, |w| w.focused()).flatten();
    let started = chip_tab.and_then(|id| read(cx, ws, |w| w.pane_accounts(id)).flatten());
    smoke::check(started.as_ref().is_some_and(|a| a.0.as_deref() == Some("default")), format!("chip tab started with {started:?}"));
    smoke::check(read(cx, ws, |w| w.selected_name(Vendor::Claude, &other)).flatten().as_deref() == Some("회사"), "a chip's tab changed the workspace's pick");
}

/// Claude Code started from a PowerShell tab (the fake claude.cmd, keeping its session note in a fake home): the tab
/// gets Claude's state while it runs (at work, then 끝남 with a notice while another tab is in front) and its mark,
/// and is a plain shell again once it exits.
async fn shell_agent_smoke(cx: &mut Cx, ws: &WeakEntity<Workspace>, first: PaneId, e: &Arc<Engine>) {
    let (Some(_), Some(fake)) = (nook::paths::env("FAKE_CLAUDE_SESSIONS"), nook::paths::env("NOOK_SMOKE_CLAUDE_CMD")) else {
        return smoke::check(false, "the shell-agent smoke needs its fake folders (FAKE_CLAUDE_SESSIONS, NOOK_SMOKE_CLAUDE_CMD)");
    };
    prompt(cx, e).await;
    smoke::check(agent_of(cx, ws, first).is_none(), "a plain shell has an agent state");
    type_line(cx, ws, first, &format!("& '{}'", fake.to_string_lossy())).await;
    let on = |e: &Engine, s: &str| e.screen_text().iter().any(|r| r.contains(s));
    smoke::check(until(cx, 10000, || on(e, "? for shortcuts")).await, "claude did not start in the shell");
    let t = Instant::now();
    let found = until(cx, 6000, || agent_of(cx, ws, first).is_some()).await;
    smoke::set("found_ms", t.elapsed().as_millis() as u64);
    smoke::check(found, "Claude Code in the shell got no state");
    smoke::check(read(cx, ws, |w| w.pane_face(first)).flatten() == Some(Kind::Claude), "the shell does not show as Claude while it runs");
    // Work while another tab is in front: 끝남 and a notice.
    type_line(cx, ws, first, "work-finish").await;
    wait(cx, 300).await;
    smoke::check(agent_of(cx, ws, first).is_some_and(|s| s.0 == AgentSt::Running), format!("after Enter: {:?}", agent_of(cx, ws, first)));
    let other = act(cx, ws, |w, win, cx| w.new_tab(win, cx)).flatten();
    smoke::check(other.is_some(), "no second tab");
    let done = until(cx, 12000, || agent_of(cx, ws, first).is_some_and(|s| s.0 == AgentSt::Finished)).await;
    smoke::check(done, format!("background work ended as {:?}", agent_of(cx, ws, first)));
    let notices = read(cx, ws, |w| w.overlay_state().2).unwrap_or_default();
    smoke::check(notices.iter().any(|n| n == "작업 끝"), format!("notices: {notices:?}"));
    act(cx, ws, |w, win, cx| w.go_to_pane(first, win, cx));
    smoke::check(agent_of(cx, ws, first).is_some_and(|s| s.0 == AgentSt::Idle), "끝남 stayed after looking at it");
    // Claude Code 2.1.3xx at work (its input box on screen, no "esc to interrupt", silent): its note says busy, so not
    // 끝남 at the first check; 끝남 once it says idle.
    type_line(cx, ws, first, "work-quiet").await;
    let other = act(cx, ws, |w, win, cx| w.new_tab(win, cx)).flatten();
    smoke::check(other.is_some(), "no third tab");
    wait(cx, 2000).await;
    smoke::check(agent_of(cx, ws, first).is_some_and(|s| s.0 == AgentSt::Running), format!("quiet work at 2 s: {:?}", agent_of(cx, ws, first)));
    let done = until(cx, 8000, || agent_of(cx, ws, first).is_some_and(|s| s.0 == AgentSt::Finished)).await;
    smoke::check(done, format!("quiet work ended as {:?}", agent_of(cx, ws, first)));
    act(cx, ws, |w, win, cx| w.go_to_pane(first, win, cx));
    // Claude Code quits (Ctrl+C twice): a shell again.
    e.write(b"\x03");
    wait(cx, 150).await;
    e.write(b"\x03");
    let back = until(cx, 8000, || agent_of(cx, ws, first).is_none()).await;
    smoke::check(back, format!("still an agent after Claude quit: {:?}", agent_of(cx, ws, first)));
    smoke::check(read(cx, ws, |w| w.pane_face(first)).flatten() == Some(Kind::Shell), "still shows as Claude after it quit");
    // Codex from the same shell (its fake through a codex.cmd; NOOK_SMOKE_CODEX_IMAGE names the fake's program): Codex's
    // state and mark, a shell again after it exits.
    let Some(codex) = nook::paths::env("NOOK_SMOKE_CODEX_CMD") else { return smoke::check(false, "no NOOK_SMOKE_CODEX_CMD") };
    smoke::check(until(cx, 8000, || e.before_cursor().trim_end().ends_with('>')).await, "no prompt before Codex");
    type_line(cx, ws, first, &format!("& '{}'", codex.to_string_lossy())).await;
    smoke::check(until(cx, 10000, || on(e, "Ask Codex")).await, "codex did not start in the shell");
    let found = until(cx, 6000, || read(cx, ws, |w| w.pane_face(first)).flatten() == Some(Kind::Codex)).await;
    smoke::check(found, format!("Codex in the shell got no state: {:?}", read(cx, ws, |w| w.pane_face(first)).flatten()));
    type_line(cx, ws, first, "exit 0").await;
    let back = until(cx, 8000, || read(cx, ws, |w| w.pane_face(first)).flatten() == Some(Kind::Shell)).await;
    smoke::check(back, "still shows as Codex after it quit");
}

/// The session notes (id, status) fake Claude keeps in account folder `dir`.
fn notes_in(dir: &std::path::Path) -> Vec<(String, String)> {
    let Ok(rd) = std::fs::read_dir(dir.join("sessions")) else { return Vec::new() };
    rd.flatten()
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .filter_map(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .filter_map(|v| Some((v.get("sessionId")?.as_str()?.to_string(), v.get("status")?.as_str()?.to_string())))
        .collect()
}

/// A Claude account picked while Claude Code runs (fake Claude keeping its session notes in a fake home): the one in
/// a PowerShell tab waits while a prompt is typed and unsent, then moves (/exit, `claude --resume <id>` under the new
/// account); the one in a Claude tab waits while it works, then comes back in place resuming its session.
async fn switch_smoke(cx: &mut Cx, ws: &WeakEntity<Workspace>, first: PaneId, e: &Arc<Engine>) {
    use nook::accounts::Vendor;
    // Never the real Headroom file or home folder.
    let (Some(_), Some(_), Some(_)) = (nook::paths::env("HEADROOM_HOME"), nook::paths::env("NOOK_SMOKE_ACCOUNTS"), nook::paths::env("FAKE_CLAUDE_SESSIONS")) else {
        return smoke::check(false, "the switch smoke needs its fake folders (HEADROOM_HOME, NOOK_SMOKE_ACCOUNTS=1, FAKE_CLAUDE_SESSIONS)");
    };
    let home = Vendor::Claude.default_dir();
    let b = nook::accounts::list().unwrap_or_default().into_iter().find(|a| a.vendor == Vendor::Claude && a.name == "b").map(|a| a.dir);
    let Some(b) = b else { return smoke::check(false, "no account b in the fake accounts.toml") };
    // The fake claude.cmd by its path (a `claude` defined in a PowerShell profile must never run here).
    let Some(fake) = nook::paths::env("NOOK_SMOKE_CLAUDE_CMD") else { return smoke::check(false, "no NOOK_SMOKE_CLAUDE_CMD") };
    prompt(cx, e).await;
    // Claude in the PowerShell tab, a prompt typed but not sent.
    e.write(format!("& '{}'\r", fake.to_string_lossy()).as_bytes());
    let on = |e: &Engine, s: &str| e.screen_text().iter().any(|r| r.contains(s));
    smoke::check(until(cx, 10000, || on(e, "? for shortcuts") && on(e, "env=-")).await, "claude did not start in the PowerShell tab");
    act(cx, ws, |w, win, cx| w.focus_pane(first, win, cx));
    let Some(view) = read(cx, ws, |w| w.view(first)).flatten() else { return smoke::check(false, "no view") };
    let _ = view.update_in(cx, |v, window, cx| v.replace_text_in_range(None, "draft", window, cx));
    // A Claude tab at work.
    let Some((agent, ae)) = agent_tab(cx, ws, Kind::Claude, "? for shortcuts").await else { return smoke::check(false, "no Claude tab") };
    let agent_tab_id = read(cx, ws, |w| w.pane_tab(agent)).flatten();
    type_line(cx, ws, agent, "work-long").await;
    smoke::check(until(cx, 5000, || notes_in(&home).iter().any(|n| n.1 == "busy")).await, "the Claude tab did not get to work");
    let before = notes_in(&home);
    smoke::set("sessions_before", before.len());
    smoke::check(before.len() == 2, format!("notes in the default folder: {before:?}"));
    // Pick b: nothing can go yet.
    act(cx, ws, |w, win, cx| w.select_account(Vendor::Claude, "b", win, cx));
    wait(cx, 1500).await;
    let (waiting, moving) = read(cx, ws, |w| w.switch_state()).unwrap_or_default();
    smoke::check(waiting.contains(&first) && waiting.contains(&agent) && moving.is_empty(), format!("waiting {waiting:?} moving {moving:?}"));
    smoke::check(!on(e, "resumed=") && !on(&ae, "resumed="), "a session moved while busy or with a prompt unsent");
    // The prompt sent: the PowerShell tab's session moves.
    if let Some(t) = read(cx, ws, |w| w.pane_tab(first)).flatten() {
        act(cx, ws, |w, win, cx| w.activate_id(t, win, cx));
    }
    act(cx, ws, |w, win, cx| w.focus_pane(first, win, cx));
    key(cx, "enter", false);
    let t = Instant::now();
    // Claude Code in the shell gets its state after that Enter (before it moves: 2 s of quiet first).
    until(cx, 3000, || read(cx, ws, |w| w.pane_agent_pid(first)).flatten().is_some()).await;
    let old_shell_agent = read(cx, ws, |w| w.pane_agent_pid(first)).flatten();
    smoke::check(old_shell_agent.is_some(), "Claude in the shell got no state before the move");
    let bdir = b.display().to_string();
    let shell_moved = until(cx, 20000, || on(e, "resumed=") && on(e, &format!("env={bdir}"))).await;
    smoke::set("shell_move_ms", t.elapsed().as_millis() as u64);
    smoke::check(shell_moved, format!("the PowerShell tab's session did not move: {:?}", e.tail_lines(6)));
    // The resumed Claude Code in the shell has its state again (that process's, not the one before).
    let again = until(cx, 8000, || read(cx, ws, |w| w.pane_agent_pid(first)).flatten().is_some_and(|p| Some(p) != old_shell_agent)).await;
    smoke::check(again, format!("the resumed Claude in the shell got no state of its own (was {old_shell_agent:?})"));
    // The Claude tab's session moves when its work is done and its 끝남 was seen: a new pane in its place.
    until(cx, 15000, || agent_of(cx, ws, agent).is_some_and(|s| s.0 == AgentSt::Finished)).await;
    smoke::check(read(cx, ws, |w| w.switch_state().0.contains(&agent)).unwrap_or(false), "the Claude tab moved before its 끝남 was seen");
    act(cx, ws, |w, win, cx| w.go_to_pane(agent, win, cx));
    let t = Instant::now();
    let tab_panes = |cx: &Cx| agent_tab_id.map(|t| read(cx, ws, |w| w.tab_panes(t)).unwrap_or_default()).unwrap_or_default();
    let replaced = until(cx, 20000, || {
        let p = tab_panes(cx);
        p.len() == 1 && p[0] != agent && read(cx, ws, |w| w.engine(p[0])).flatten().is_some_and(|e| on(&e, "resumed=") && on(&e, &format!("env={bdir}")))
    })
    .await;
    smoke::set("agent_move_ms", t.elapsed().as_millis() as u64);
    smoke::check(replaced, format!("the Claude tab's session did not come back in place: panes {:?}", tab_panes(cx)));
    // Both sessions now run under b with the same ids; nothing left waiting.
    wait(cx, 500).await;
    let after = notes_in(&b);
    let mut ids_before: Vec<String> = before.iter().map(|n| n.0.clone()).collect();
    let mut ids_after: Vec<String> = after.iter().map(|n| n.0.clone()).collect();
    ids_before.sort();
    ids_after.sort();
    smoke::check(ids_before == ids_after, format!("sessions before {ids_before:?}, under b {ids_after:?}"));
    smoke::check(notes_in(&home).is_empty(), format!("still in the default folder: {:?}", notes_in(&home)));
    let (waiting, moving) = read(cx, ws, |w| w.switch_state()).unwrap_or_default();
    smoke::check(waiting.is_empty() && moving.is_empty(), format!("left over: waiting {waiting:?} moving {moving:?}"));
    // The palette lists both Claude accounts (Codex has one: none listed).
    key_mods(cx, "k", true, false, true);
    act(cx, ws, |w, _, cx| w.palette_type("계정", cx));
    wait(cx, 50).await;
    let rows = act(cx, ws, |w, _, cx| w.palette_state(cx).2).unwrap_or_default();
    smoke::check(rows.iter().any(|r| r == "Claude 계정 · b") && rows.iter().any(|r| r == "Claude 계정 · 기본") && !rows.iter().any(|r| r.starts_with("Codex 계정")), format!("palette rows {rows:?}"));
    key(cx, "escape", false);
    // Picking b again moves nothing (already there).
    act(cx, ws, |w, win, cx| w.select_account(Vendor::Claude, "b", win, cx));
    let (waiting, _) = read(cx, ws, |w| w.switch_state()).unwrap_or_default();
    smoke::check(waiting.is_empty(), format!("sessions already under b waiting again: {waiting:?}"));
    // A program started after Claude (`claude; cmd`): when Claude leaves, cmd has the keyboard and gets nothing typed.
    if let Some(t) = read(cx, ws, |w| w.pane_tab(first)).flatten() {
        act(cx, ws, |w, win, cx| w.activate_id(t, win, cx));
    }
    e.write(b"\x03");
    wait(cx, 150).await;
    e.write(b"\x03");
    smoke::check(until(cx, 8000, || e.before_cursor().trim_end().ends_with('>')).await, "the resumed Claude did not quit");
    wait(cx, 500).await;
    type_line(cx, ws, first, &format!("& '{}'; cmd /d /k echo cmd-ready", fake.to_string_lossy())).await;
    smoke::check(until(cx, 10000, || on(e, "? for shortcuts") && !on(e, "cmd-ready")).await, "claude before cmd did not start");
    wait(cx, 2500).await;
    act(cx, ws, |w, win, cx| w.select_account(Vendor::Claude, "default", win, cx));
    smoke::check(until(cx, 15000, || on(e, "cmd-ready")).await, "claude before cmd did not leave");
    wait(cx, 6500).await;
    let rows = e.screen_text();
    let after: Vec<&String> = rows.iter().skip_while(|r| !r.contains("cmd-ready")).collect();
    smoke::check(!after.iter().any(|r| r.contains("--resume")), format!("typed into cmd: {after:?}"));
    let notices = read(cx, ws, |w| w.overlay_state().2).unwrap_or_default();
    smoke::check(notices.iter().any(|n| n.starts_with("열린 탭에는 계정을 못 넘겼어요")), format!("no notice when it could not move: {notices:?}"));
    e.write(b"exit\r");
}

async fn chips_smoke(cx: &mut Cx, ws: &WeakEntity<Workspace>, e: &Arc<Engine>) {
    prompt(cx, e).await;
    let (chips, _) = read(cx, ws, |w| w.chips_state()).unwrap();
    smoke::set("chips", format!("{chips:?}"));
    let text = |label: &str| chips.iter().find(|(l, _)| l == label).map(|(_, t)| t.clone()).unwrap_or_default();
    smoke::check(text("Claude:default") == "64%" && text("Codex:default") == "주 30%" && text("agy:agy") == "90%" && text("OpenCode:opencode") == "–", format!("chip texts {chips:?}"));
    // Tabs fill the strip: the stage only climbs, reaches one chip, and its list opens and closes.
    let mut stages = vec![read(cx, ws, |w| w.strip_stage().0).unwrap()];
    for _ in 0..12 {
        if act(cx, ws, |w, win, cx| w.new_tab(win, cx)).flatten().is_none() {
            break;
        }
        wait(cx, 120).await;
        stages.push(read(cx, ws, |w| w.strip_stage().0).unwrap());
    }
    smoke::set("stages_up", format!("{stages:?}"));
    smoke::check(stages.windows(2).all(|p| p[0] <= p[1]) && stages.last().is_some_and(|s| *s >= 2), format!("stages going up {stages:?}"));
    if let Some(b) = read(cx, ws, |w| w.strip_stage().1).flatten() {
        click(cx, b.center(), MouseButton::Left, 1, false);
        wait(cx, 150).await;
        smoke::check(read(cx, ws, |w| w.chips_state().1).unwrap(), "the merged chip's list did not open");
        click(cx, b.center(), MouseButton::Left, 1, false);
        wait(cx, 150).await;
        smoke::check(!read(cx, ws, |w| w.chips_state().1).unwrap(), "a second press on the merged chip did not close its list");
        click(cx, b.center(), MouseButton::Left, 1, false);
        wait(cx, 150).await;
        key(cx, "escape", false);
        wait(cx, 100).await;
        smoke::check(!read(cx, ws, |w| w.chips_state().1).unwrap(), "Esc did not close the list");
    } else {
        smoke::check(false, "the merged chip was not drawn");
    }
    // Closing them: back to every chip in full.
    loop {
        let n = read(cx, ws, |w| w.tabs.len()).unwrap();
        if n <= 1 {
            break;
        }
        act(cx, ws, |w, win, cx| w.close_tab(n - 1, win, cx));
        wait(cx, 60).await;
    }
    wait(cx, 200).await;
    let back = read(cx, ws, |w| w.strip_stage().0).unwrap();
    smoke::check(back == 0, format!("stage after closing {back}"));
    // No status bar unless asked for, whatever the sidebar.
    let mut seen = Vec::new();
    for _ in 0..2 {
        act(cx, ws, |w, win, cx| w.toggle_sidebar(win, cx));
        wait(cx, 300).await;
        seen.push(read(cx, ws, |w| w.status_bar_shown()).unwrap());
    }
    smoke::check(seen == [false, false], format!("a status bar at the start {seen:?}"));
    // It comes with the wide sidebar (status_bar = "expanded") and takes terminal rows.
    let values = serde_json::Map::from_iter([("status_bar".to_string(), serde_json::Value::from("expanded"))]);
    let set = nook::config::patch_section(&nook::config::path(), "terminal", &values);
    smoke::check(set.is_ok(), format!("status_bar not set: {set:?}"));
    wait(cx, 700).await;
    let wide = read(cx, ws, |w| w.status_bar_shown()).unwrap();
    let rows = e.size().1;
    act(cx, ws, |w, win, cx| w.toggle_sidebar(win, cx));
    wait(cx, 300).await;
    let (shown, rows2) = (read(cx, ws, |w| w.status_bar_shown()).unwrap(), e.size().1);
    smoke::set("status_rows", format!("{rows} -> {rows2}"));
    smoke::check(shown != wide && (if shown { rows2 < rows } else { rows2 > rows }), format!("status bar {wide} -> {shown}, rows {rows} -> {rows2}"));
}

/// The company build (crate::COMPANY) leaves out what it should, and the rest works: Codex's numbers still come
/// from the (fake) app server, but no reset count shows on the chip or the status bar and no account menu has a reset
/// row; the pipeline panel does not open and no key, command or settings page leads to it; OpenCode's chip says nothing about a key. Same fakes as the resets smoke.
#[cfg(feature = "company")]
async fn company(cx: &mut Cx, ws: &WeakEntity<Workspace>, e: &Arc<Engine>) {
    use nook::accounts::Vendor;
    prompt(cx, e).await;
    // The fake server's own answer (2 resets held, never shown here), not a read that failed.
    let served = |r: &serde_json::Value| r.get("error").is_none() && r.get("count").and_then(|c| c.as_i64()) == Some(2);
    let read_back = until(cx, 20000, || read(cx, ws, |w| w.resets_state("default").0.as_ref().is_some_and(served)).unwrap_or(false)).await;
    let five = read(cx, ws, |w| w.resets_state("default").1).flatten().and_then(|u| u.pointer("/windows/five_hour/pct").and_then(|p| p.as_f64()));
    smoke::check(read_back && five == Some(88.), format!("codex usage from the read: {five:?}"));
    let chip = read(cx, ws, |w| w.chip_detail("Codex:default")).flatten();
    smoke::set("chip", format!("{chip:?}"));
    smoke::check(chip.as_ref().is_some_and(|(main, _, card)| main == "88%" && !card.contains("초기화")), format!("chip {chip:?}"));
    let status = read(cx, ws, |w| w.status_texts()).unwrap_or_default();
    smoke::check(!status.is_empty() && !status.iter().any(|t| t.contains("초기화")), format!("status bar {status:?}"));
    for v in [Vendor::Codex, Vendor::Claude] {
        act(cx, ws, |w, _, cx| w.account_menu(Some(v), point(px(300.), px(60.)), cx));
        let rows = read(cx, ws, |w| w.overlay_state().0).flatten().unwrap_or_default();
        smoke::check(!rows.is_empty() && !rows.iter().any(|(l, _)| l.contains("초기화")), format!("{v:?} menu {rows:?}"));
        key(cx, "escape", false);
        wait(cx, 100).await;
    }
    act(cx, ws, |w, win, cx| w.toggle_pipeline(Some(true), win, cx));
    smoke::check(!read(cx, ws, |w| w.pipe_open()).unwrap_or(true), "the pipeline panel opened");
    let listed = crate::commands::command_list().iter().any(|c| c.id == "toggle-pipeline");
    smoke::check(crate::keymap::action_of("toggle-pipeline").is_none() && !listed, format!("pipeline action: listed {listed}"));
    smoke::check(crate::workspace::settings_section_id("orchestration").is_none(), "the 오케스트레이션 page is there");
    let oc = read(cx, ws, |w| w.chip_detail("OpenCode:opencode")).flatten();
    smoke::check(oc.as_ref().is_some_and(|(_, _, card)| !card.contains("API")), format!("OpenCode chip {oc:?}"));
    // settings.toml as this build writes it new: at start (this run's own data folder), and again when a save finds
    // it deleted while running.
    if !isolated() {
        return;
    }
    let file = nook::config::path();
    let clean = |t: &str| t.contains("[keys]") && !t.contains("[orchestration]") && !t.contains("toggle-pipeline");
    let first = std::fs::read_to_string(&file).unwrap_or_default();
    smoke::check(clean(&first), format!("first settings.toml: {first}"));
    let removed = std::fs::remove_file(&file);
    smoke::check(removed.is_ok() && !file.exists(), format!("settings.toml not deleted: {removed:?}"));
    act(cx, ws, |w, win, cx| w.run_command("toggle-status-bar", win, cx));
    // Written by that save (the default is "never"; the toggle saves another value).
    let saved = |t: &str| t.contains("status_bar = ") && !t.contains("status_bar = \"never\"");
    let again = until(cx, 3000, || std::fs::read_to_string(&file).is_ok_and(|t| saved(&t))).await;
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    smoke::check(again && clean(&text), format!("settings.toml written again: {text}"));
}

/// GPT resets read through a fake Codex app server (NOOK_SMOKE_RESETS + NOOK_CODEX_APP_SERVER, mine's resets smoke):
/// the count on the card and status bar, the fresher numbers on the chip, using one from the account menu (asked
/// first), then Claude's /limit-reset typed into a new Claude tab (the fake agent).
#[cfg(not(feature = "company"))]
async fn resets_smoke(cx: &mut Cx, ws: &WeakEntity<Workspace>, e: &Arc<Engine>) {
    use nook::accounts::Vendor;
    prompt(cx, e).await;
    let count = |cx: &Cx| read(cx, ws, |w| w.resets_state("default").0).flatten().and_then(|r| r.get("count").and_then(|c| c.as_i64()));
    let five = |cx: &Cx| {
        read(cx, ws, |w| w.resets_state("default").1).flatten().and_then(|u| u.pointer("/windows/five_hour/pct").and_then(|p| p.as_f64()))
    };
    let first = until(cx, 20000, || count(cx) == Some(2)).await;
    smoke::check(first, format!("first read: {:?}", read(cx, ws, |w| w.resets_state("default").0)));
    // Without the fake server's read nothing more is done (no reset row is pressed).
    if !first {
        return;
    }
    smoke::check(five(cx) == Some(88.), format!("codex usage from the read: {:?}", read(cx, ws, |w| w.resets_state("default").1)));
    let chip = read(cx, ws, |w| w.chip_detail("Codex:default")).flatten();
    smoke::set("chip", format!("{chip:?}"));
    smoke::check(chip.as_ref().is_some_and(|(main, week, card)| main == "88%" && week.as_deref() == Some("주 95%") && card.contains("초기화권 2개 · ")), format!("chip {chip:?}"));
    let status = read(cx, ws, |w| w.status_texts()).unwrap_or_default();
    smoke::check(status.iter().any(|t| t.contains("초기화권 2")), format!("status bar {status:?}"));
    // Use one: menu → asked → used → count and numbers follow.
    act(cx, ws, |w, _, cx| w.account_menu(Some(Vendor::Codex), point(px(300.), px(60.)), cx));
    let rows = read(cx, ws, |w| w.overlay_state().0).flatten().unwrap_or_default();
    smoke::set("codex_menu", format!("{:?}", rows.iter().map(|r| r.0.clone()).collect::<Vec<_>>()));
    smoke::check(rows.iter().any(|(l, on)| *on && l.starts_with("초기화권 쓰기 · 2개")), format!("menu {rows:?}"));
    smoke::check(act(cx, ws, |w, win, cx| w.pick_menu("초기화권 쓰기", win, cx)).unwrap_or(false), "no reset row to pick");
    let asked = read(cx, ws, |w| w.overlay_state().1).flatten().unwrap_or_default();
    smoke::check(asked.contains("GPT 한도를 초기화할까요?"), format!("question {asked:?}"));
    act(cx, ws, |w, win, cx| w.answer(true, win, cx));
    let used = until(cx, 20000, || read(cx, ws, |w| !w.resetting() && w.overlay_state().2.iter().any(|t| t.contains("초기화"))).unwrap_or(false)).await;
    let toasts = read(cx, ws, |w| w.overlay_state().2).unwrap_or_default();
    smoke::check(used && toasts.iter().any(|t| t == "GPT 한도를 초기화했습니다"), format!("result {toasts:?}"));
    smoke::check(until(cx, 3000, || count(cx) == Some(1)).await, format!("count after: {:?}", count(cx)));
    smoke::check(five(cx) == Some(0.), format!("usage after: {:?}", five(cx)));
    // Claude: a new Claude tab, /limit-reset typed once it is ready.
    let before = read(cx, ws, |w| w.tabs.len()).unwrap_or(0);
    act(cx, ws, |w, _, cx| w.account_menu(Some(Vendor::Claude), point(px(300.), px(60.)), cx));
    smoke::check(act(cx, ws, |w, win, cx| w.pick_menu("/limit-reset", win, cx)).unwrap_or(false), "no Claude reset row");
    smoke::check(read(cx, ws, |w| w.tabs.len()).unwrap_or(0) > before, "no new tab");
    let claude = read(cx, ws, |w| w.focused().and_then(|id| w.engine(id))).flatten();
    let typed = match &claude {
        Some(c) => until(cx, 15000, || c.tail_lines(30).join("\n").contains("last=/limit-reset")).await,
        None => false,
    };
    smoke::check(typed, format!("typed into Claude: {:?}", claude.map(|c| c.tail_lines(6))));
}

/// The theme from settings.toml (theme.rs): light, a terminal darker than the window, a colour theme, logos instead
/// of characters; each change applied at once, the pane drawn again exactly once for new terminal colours and not at
/// all for a change that leaves them (logos).
async fn themes(cx: &mut Cx, ws: &WeakEntity<Workspace>, e: &Arc<Engine>) {
    use crate::terminal_view::PAINTS;
    use std::sync::atomic::Ordering as O;
    if !isolated() {
        return;
    }
    prompt(cx, e).await;
    let light = crate::theme::Pal::of(&crate::theme::resolve(&nook::config::Theme { mode: "light".into(), ..Default::default() }, true));
    smoke::check(crate::theme::c().dark && crate::colors::term().background == 0x0c141e, "not mine's dark at start");
    // No blinking cursor: it would draw the pane too. Then each settings change is counted on its own.
    save_settings(cx, "[terminal]\ncursor_blink = false\n").await;
    let mut counts = Vec::new();
    let step = async |cx: &mut Cx, theme: &str| {
        wait(cx, 300).await;
        let before = PAINTS.load(O::Relaxed);
        save_settings(cx, &format!("[terminal]\ncursor_blink = false\n\n[theme]\n{theme}")).await;
        PAINTS.load(O::Relaxed) - before
    };
    counts.push(step(cx, "mode = \"light\"\n").await);
    let p = crate::theme::c();
    smoke::check(!p.dark && p.bg == light.bg && p.fg == light.fg, format!("light chrome {p:?}"));
    smoke::check(crate::colors::term().background == light.term_bg, format!("light terminal {:06x}", crate::colors::term().background));
    // A dark terminal in a light window: pane heads in the terminal's tone.
    counts.push(step(cx, "mode = \"light\"\nterm_tone = \"dark\"\n").await);
    let p = crate::theme::c();
    smoke::check(!p.dark && p.tile_dark && p.term_bg == 0x0c141e && p.tile_fg == 0xe1e2e8, format!("light window, dark terminal {p:?}"));
    smoke::check(crate::colors::term().background == 0x0c141e, "the terminal is not dark");
    // A colour theme; then logos only (the terminal's colours stay: no pane drawn).
    counts.push(step(cx, "color = \"azure\"\n").await);
    let p = crate::theme::c();
    smoke::check(p.dark && p.bg == 0x111318 && p.accent == 0xaac7ff && p.characters, format!("azure {p:?}"));
    smoke::check(crate::colors::term().background == 0x0b111c, "azure's terminal");
    counts.push(step(cx, "color = \"azure\"\nicons = \"logo\"\n").await);
    smoke::check(!crate::theme::c().characters, "still characters");
    smoke::set("paints", format!("{counts:?}"));
    smoke::check(counts == [1, 1, 1, 0], format!("panes drawn per change {counts:?} (want [1, 1, 1, 0])"));
    // The slowest colour to work out (a custom one) on the UI thread.
    let t0 = std::time::Instant::now();
    let custom = nook::config::Theme { color: "#c05030".into(), mode: "light".into(), ..Default::default() };
    let _ = crate::theme::resolve(&custom, true);
    let ms = t0.elapsed().as_secs_f64() * 1000.;
    smoke::set("resolve_custom_ms", format!("{ms:.2}"));
    smoke::check(ms < 8., format!("a custom colour took {ms:.1} ms"));
    // Back to the default.
    save_settings(cx, "").await;
    smoke::check(crate::theme::c().dark && crate::theme::c().accent == 0x9fcafc && crate::colors::term().background == 0x0c141e, "not back to the default");
    let still = read(cx, ws, |w| w.tabs.len()).unwrap_or(0);
    smoke::check(still == 1, format!("{still} tabs"));
}

/// Writes a test picture at `path` (left part one colour, the rest another) if it is not there.
fn test_picture(path: &std::path::Path, w: u32, h: u32, a: [u8; 3], b: [u8; 3]) {
    if path.exists() {
        return;
    }
    let img = image::RgbImage::from_fn(w, h, |x, y| image::Rgb(if x < w * 4 / 5 { a } else if (x + y) % 7 == 0 { [0, 0, 0] } else { b }));
    if let Err(e) = img.save(path) {
        smoke::check(false, format!("test picture {}: {e}", path.display()));
    }
}

/// A smoke that writes settings.toml or the data folder only runs in a folder of its own (NOOK_HOME, as regress.ps1
/// gives every smoke): started by hand without one it would change the user's own settings and picture.
/// pipeline: the panel reads the fixture's events (NOOK_PIPELINE_EVENTS, made by regress.ps1 from
/// tests/fixtures/pipeline with {DIR} and {NOW} filled in; mine's pipeline smoke): the rooms with an unread dot, one
/// shown as a chat (names, @mentions, replies, summaries, Jev's notes, who is typing), a brief loaded when opened, the
/// chat taking its place, nothing read once closed; then a room started from this tab takes a pasted picture and a
/// message, both typed into the tab.
#[cfg(not(feature = "company"))]
async fn pipeline(cx: &mut Cx, ws: &WeakEntity<Workspace>, e: &Arc<Engine>) {
    use crate::pipeline_model::Pos;
    prompt(cx, e).await;
    // Never the pipeline's own log: this smoke writes to the file it reads.
    if !crate::workspace::test_events_ok() {
        return smoke::check(false, "NOOK_PIPELINE_EVENTS is not a test copy next to NOOK_HOME");
    }
    let st = |cx: &Cx| read(cx, ws, |w| w.pipe_state()).expect("workspace");
    let rows = |cx: &Cx| st(cx).rows.iter().map(|r| r.0.clone()).collect::<Vec<_>>();
    // Seen before: room a up to its plan (so its later steps are unread), the rest up to date.
    let seen = nook::paths::data_dir().join("pipeline-seen.json");
    let _ = std::fs::write(&seen, r#"{"g":"9999-12-31 00:00:00","other:d:/old":"2026-12-10 09:40:00","a":"2026-12-10 09:05:00","b":"2026-12-10 09:01:00"}"#);
    smoke::check(!st(cx).reading, "something reads the log before the panel opens");
    act(cx, ws, |w, win, cx| w.toggle_pipeline(None, win, cx));
    smoke::check(until(cx, 5000, || rows(cx).len() == 4).await, format!("four rooms: {:?}", rows(cx)));
    smoke::check(st(cx).reading && st(cx).open, "reading while open");
    // The list has the keyboard (no box there): Esc closes the panel; opened again for the rest.
    key(cx, "escape", false);
    wait(cx, 100).await;
    smoke::check(!st(cx).open, "Esc on the room list did not close the panel");
    act(cx, ws, |w, win, cx| w.toggle_pipeline(None, win, cx));
    smoke::check(until(cx, 5000, || rows(cx).len() == 4 && st(cx).open).await, "the panel did not open again");
    // Newest first: the room going on now, the old error (09:40), the nook task (last step 09:31), the other repo.
    smoke::check(rows(cx) == ["g", "other:d:/old", "a", "b"], format!("order: {:?}", rows(cx)));
    let s = st(cx);
    let row = |id: &str| s.rows.iter().find(|r| r.0 == id).cloned();
    smoke::check(row("a").is_some_and(|r| r.2 == "nook" && r.3 == "끝" && r.1.contains("상단 줄")), format!("nook task row: {:?}", row("a")));
    let unread: Vec<String> = s.rows.iter().filter(|r| r.5).map(|r| r.0.clone()).collect();
    smoke::check(unread == ["a"], format!("unread: {unread:?}"));
    smoke::check(row("g").is_some_and(|r| r.1 == "단톡방 시험" && r.4 == "Carbon 입력 중…"), format!("room row: {:?}", row("g")));
    // The room going on: Claude's opening line, Jev's pick (a note), Claude asking Neon (@), Neon's TLDR (a reply to
    // the ask), Claude's progress (a summary) and its ask to Carbon (one run), and Carbon typing.
    act(cx, ws, |w, win, cx| w.pipe_view(Some("g".into()), win, cx));
    wait(cx, 100).await;
    let room = read(cx, ws, |w| w.pipe_room()).unwrap_or_default();
    let gm: Vec<_> = room.iter().filter(|m| !m.note).collect();
    let heads: Vec<&str> = gm.iter().map(|m| if !m.own && matches!(m.pos, Pos::First | Pos::Single) { m.name } else { "·" }).collect();
    smoke::check(heads == ["Claude", "Claude", "Neon", "Claude", "·"], format!("speakers (· = same run): {heads:?}"));
    let note = room.iter().find(|m| m.note).map(|m| m.text.join(" · ")).unwrap_or_default();
    smoke::check(note.starts_with("이번 판은 계획 high"), format!("Jev's note: {note}"));
    smoke::check(gm.get(1).is_some_and(|m| m.to == Some("neon")), "Claude asks @Neon");
    smoke::check(gm.get(4).is_some_and(|m| m.to == Some("carbon") && m.pos == Pos::Last) && gm.get(3).is_some_and(|m| m.pos == Pos::First), "the ask to Carbon ends Claude's run, with the picture");
    smoke::check(
        gm.get(2).is_some_and(|m| m.text.join(" ").contains("3단계, 완료 기준 4개요") && m.meta.starts_with("계획 · 35만 토큰") && m.reply.as_ref().is_some_and(|r| r.name == "Claude" && r.text == "이 계획 봐줘")),
        format!("Neon's answer: {:?}", gm.get(2)),
    );
    smoke::check(gm.get(3).is_some_and(|m| m.tag == "요약"), "Claude's progress line is tagged as a summary");
    smoke::check(!room.iter().any(|m| m.own), "nothing of the user's yet");
    smoke::check(room.iter().filter(|m| !m.stamp.is_empty()).count() == 1, "one time line");
    smoke::check(st(cx).typing_timer, "the typing minutes tick while shown");
    act(cx, ws, |w, win, cx| w.pipe_view(None, win, cx));
    smoke::check(st(cx).typing_timer, "the list still ticks: its preview says who is typing");
    // Plan (Claude's ask + Neon), review without an id (Claude's ask + Astra); Jev's pick and call are notes.
    act(cx, ws, |w, win, cx| w.pipe_view(Some("a".into()), win, cx));
    wait(cx, 100).await;
    let room = read(cx, ws, |w| w.pipe_room()).unwrap_or_default();
    let msgs: Vec<_> = room.iter().filter(|m| !m.note).collect();
    let who: Vec<&str> = msgs.iter().map(|m| m.name).collect();
    smoke::check(who == ["Claude", "Neon", "Claude", "Astra"], format!("speakers: {who:?}"));
    let notes: Vec<String> = room.iter().filter(|m| m.note).map(|m| m.text.join(" ")).collect();
    smoke::check(notes.len() == 2 && notes[1].contains("끝! 깔끔하네"), format!("Jev's notes: {notes:?}"));
    smoke::check(msgs.get(1).is_some_and(|m| m.meta.starts_with("계획 · 19.8만 토큰")), "Neon's meta");
    smoke::check(!st(cx).can_send, "a room not started from a mine tab cannot be written to");
    // The brief Astra got (the same file Neon got): opened, read, drawn as markdown.
    let brief = msgs.get(2).and_then(|m| m.files.first()).map(|f| f.path.clone()).unwrap_or_default();
    act(cx, ws, |w, _, cx| w.pipe_toggle_file(&brief, cx));
    let loaded = until(cx, 5000, || read(cx, ws, |w| w.pipe_file_text(&brief)).flatten().is_some_and(|(t, bold)| t.contains("Fixture brief") && bold)).await;
    smoke::check(loaded, format!("brief loaded as markdown: {:?}", read(cx, ws, |w| w.pipe_file_text(&brief)).flatten()));
    act(cx, ws, |w, win, cx| w.pipe_view(None, win, cx));
    smoke::check(rows(cx).len() == 4 && !st(cx).rows.iter().any(|r| r.5), "room a read");
    let kept = std::fs::read_to_string(&seen).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
    smoke::check(kept.as_ref().and_then(|v| v["a"]["t"].as_str()) == Some("2026-12-10 09:31:00"), format!("read state kept: {kept:?}"));
    // The chat takes the place: this one closes and stops reading.
    act(cx, ws, |w, win, cx| w.toggle_chat(Some(true), win, cx));
    let stopped = until(cx, 1000, || !st(cx).reading).await;
    smoke::check(!st(cx).open && read(cx, ws, |w| w.chat_open()).unwrap_or(false) && stopped, "the chat replaced the panel and nothing reads the log");
    act(cx, ws, |w, win, cx| w.toggle_chat(Some(false), win, cx));
    // Closed on a room with its brief open, then reopened: the brief is asked for again and loads.
    act(cx, ws, |w, win, cx| w.toggle_pipeline(Some(true), win, cx));
    smoke::check(until(cx, 5000, || rows(cx).len() == 4).await, "reopened");
    act(cx, ws, |w, win, cx| w.pipe_view(Some("a".into()), win, cx));
    act(cx, ws, |w, win, cx| w.toggle_pipeline(Some(false), win, cx));
    act(cx, ws, |w, win, cx| w.toggle_pipeline(Some(true), win, cx));
    let again = until(cx, 5000, || read(cx, ws, |w| w.pipe_file_text(&brief)).flatten().is_some()).await;
    smoke::check(again && st(cx).view.as_deref() == Some("a"), "brief after reopening");
    act(cx, ws, |w, win, cx| w.pipe_view(None, win, cx));
    // Writing in a room: a task started from this tab (its start line carries MINE_PANE and MINE_RUN, as jev.py writes
    // it, and claude_pid = this shell, standing in for Claude Code: NOOK_SMOKE_CLAUDE_EXE is its exe) takes a pasted
    // picture and a message; both are typed into this tab, which reads keys until Enter and prints what it got.
    e.write(concat!(
        "Add-Content -LiteralPath $env:NOOK_PIPELINE_EVENTS -Encoding utf8 -Value ('{\"t\":\"' + (Get-Date -Format 'yyyy-MM-dd HH:mm:ss') + ",
        "'\",\"task_id\":\"s\",\"repo\":\"d:/smoke\",\"actor\":\"jev\",\"kind\":\"start\",\"say\":\"보내기 시험\",\"pane\":\"' + $env:MINE_PANE + ",
        "'\",\"mine_run\":\"' + $env:MINE_RUN + '\",\"claude_pid\":\"' + $PID + '\"}')\r"
    ).as_bytes());
    wait(cx, 800).await;
    e.write(b"$s=''; while(($k=[Console]::ReadKey($true)).KeyChar -ne [char]13){ $s+=$k.KeyChar }; Write-Output ('GOT:' + $s.Replace([string][char]27,'<ESC>').Replace([string][char]10,'<LF>'))\r");
    smoke::check(until(cx, 5000, || rows(cx).first().is_some_and(|r| r == "s")).await, format!("the new room: {:?}", rows(cx)));
    act(cx, ws, |w, win, cx| w.pipe_view(Some("s".into()), win, cx));
    wait(cx, 100).await;
    smoke::check(st(cx).can_send, "the room started here can be written to");
    // A 120×80 picture, as a screenshot pasted from the clipboard would come.
    let mut png = Vec::new();
    let pic = image::RgbaImage::from_fn(120, 80, |x, y| if (20..70).contains(&x) && (20..60).contains(&y) { image::Rgba([0x57, 0x3e, 0x5c, 255]) } else { image::Rgba([0x9f, 0xca, 0xfc, 255]) });
    let _ = image::DynamicImage::ImageRgba8(pic).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png);
    act(cx, ws, |w, _, cx| w.pipe_paste_test_image(png, cx));
    smoke::check(until(cx, 5000, || st(cx).draft_images.first().is_some_and(Option::is_some)).await, format!("the pasted picture waits by the box: {:?}", st(cx).draft_images));
    act(cx, ws, |w, _, cx| w.pipe_draft("스모크 보냄", cx));
    act(cx, ws, |w, win, cx| w.pipe_send(win, cx));
    wait(cx, 100).await;
    let s = st(cx);
    smoke::check(!s.sending && s.note.is_empty(), format!("the message went: {:?}", s.note));
    let empty = act(cx, ws, |w, _, cx| w.pipe_box_text(cx)).unwrap_or_default();
    smoke::check(empty.is_empty() && s.draft_images.is_empty(), format!("the box is empty again: {empty:?} {:?}", s.draft_images));
    let mine = || read(cx, ws, |w| w.pipe_room().into_iter().find(|m| m.own)).flatten();
    smoke::check(until(cx, 5000, || mine().is_some_and(|m| m.images.len() == 1 && m.text.join(" ").contains("스모크 보냄"))).await, format!("the user's bubble with the picture: {:?}", mine()));
    let screen = || e.screen_text().join("\n");
    let got = until(cx, 5000, || screen().lines().any(|l| l.contains("GOT:") && l.contains("스모크 보냄"))).await;
    smoke::check(got, format!("the tab got the message: {:?}", screen().lines().filter(|l| l.contains("GOT")).collect::<Vec<_>>()));
    // The path may wrap anywhere (rows joined back for the look).
    smoke::check(screen().replace('\n', "").contains("pipeline-images"), format!("and the picture's path: {:?}", e.tail_lines(6)));
    // The sent picture shown big: nothing is sent while it is (a click to close it lands on it alone).
    let pic = mine().and_then(|m| m.images.first().cloned()).unwrap_or_default();
    act(cx, ws, |w, _, cx| w.pipe_zoom(pic, cx));
    act(cx, ws, |w, _, cx| w.pipe_draft("또", cx));
    act(cx, ws, |w, win, cx| w.pipe_send(win, cx));
    let kept = act(cx, ws, |w, _, cx| w.pipe_box_text(cx)).unwrap_or_default();
    smoke::check(kept == "또", format!("sent while a picture was shown big: box {kept:?}"));
    // Ctrl+Shift+Enter is not Enter.
    key(cx, "escape", false);
    key_mods(cx, "enter", true, false, true);
    wait(cx, 100).await;
    let kept = act(cx, ws, |w, _, cx| w.pipe_box_text(cx)).unwrap_or_default();
    smoke::check(kept == "또" && !st(cx).sending, format!("Ctrl+Shift+Enter sent: box {kept:?}"));
    act(cx, ws, |w, _, cx| w.pipe_draft("", cx));
    act(cx, ws, |w, win, cx| w.toggle_pipeline(Some(false), win, cx));
}

/// talk: the group chat with no script behind it. A fake Claude tab keeps a session log, a fake OpenCode answers
/// (tests/fixtures/fake-opencode.mjs): signed out, nothing is written and the panel says what to do; signed in, a
/// request, Gemini asked for a plan and coming back, and the turn's end make a room where Claude and Gemini talk, then
/// ChatGPT, whose review ends while Claude works; what goes to
/// OpenCode holds no command, key or name; the room can be written to; an answer without lines three times rests, a
/// tool used stops it, a room other scripts write is left alone, and nothing runs once the panel closes.
#[cfg(not(feature = "company"))]
async fn talk_smoke(cx: &mut Cx, ws: &WeakEntity<Workspace>, e: &Arc<Engine>) {
    use crate::talk::State;
    use serde_json::{Value, json};
    let env = |k: &str| nook::paths::env(k).map(std::path::PathBuf::from);
    let (Some(state), Some(calls), Some(_), Some(_)) = (env("FAKE_OPENCODE_STATE"), env("FAKE_OPENCODE_LOG"), env("NOOK_SMOKE_TALK"), env("FAKE_CLAUDE_SESSIONS")) else {
        return smoke::check(false, "the talk smoke needs its fakes (regress.ps1)");
    };
    if !crate::workspace::test_events_ok() {
        return smoke::check(false, "NOOK_PIPELINE_EVENTS is not a test file next to NOOK_HOME");
    }
    let events = nook::pipeline::events_path();
    let written = || std::fs::read_to_string(&events).unwrap_or_default().lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).collect::<Vec<_>>();
    let called = || std::fs::read_to_string(&calls).unwrap_or_default().lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).collect::<Vec<_>>();
    let runs = || called().into_iter().filter(|c| c["args"][0] == "run").collect::<Vec<_>>();
    let set = |s: &str| std::fs::write(&state, s).unwrap();
    let st = |cx: &Cx| read(cx, ws, |w| w.pipe_state()).expect("workspace");
    let room = |cx: &Cx| read(cx, ws, |w| w.pipe_room()).unwrap_or_default();
    prompt(cx, e).await;
    set("out");
    let Some((agent, _)) = agent_tab(cx, ws, Kind::Claude, "? for shortcuts").await else { return smoke::check(false, "no Claude tab") };
    let home = nook::accounts::Vendor::Claude.default_dir();
    let log = std::fs::read_dir(home.join("projects")).ok().and_then(|d| d.flatten().find_map(|p| std::fs::read_dir(p.path()).ok()?.flatten().map(|f| f.path()).find(|f| f.extension().is_some_and(|x| x == "jsonl"))));
    let Some(log) = log else { return smoke::check(false, "the fake Claude keeps no session log") };
    let session = log.file_stem().unwrap().to_string_lossy().into_owned();
    let mut clock = 0;
    let mut add = |mut v: Value| {
        clock += 5;
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        let (y, m, d) = crate::resets_model::civil(t / 86400);
        v["timestamp"] = json!(format!("{y}-{m:02}-{d:02}T{:02}:{:02}:{:02}.000Z", t / 3600 % 24, t / 60 % 60, t % 60));
        use std::io::Write;
        writeln!(std::fs::OpenOptions::new().append(true).open(&log).unwrap(), "{v}").unwrap();
    };
    let ask = |id: &str, s: &str| json!({"type": "user", "uuid": id, "origin": {"kind": "human"}, "message": {"content": s}});
    let says = |s: &str| json!({"type": "assistant", "message": {"stop_reason": "end_turn", "content": [{"type": "text", "text": s}]}});
    let tells = |s: &str| json!({"type": "assistant", "message": {"stop_reason": "tool_use", "content": [{"type": "text", "text": s}]}});

    // Never seen signed in and not answering: nothing is written.
    set("down");
    act(cx, ws, |w, win, cx| w.toggle_pipeline(Some(true), win, cx));
    smoke::check(until(cx, 8000, || st(cx).talk == State::Resting).await, format!("not answering: {:?}", st(cx).talk));
    add(ask("u00", "연결되기 전의 일"));
    wait(cx, 2500).await;
    smoke::check(written().is_empty(), format!("written before it was ever connected: {:?}", written()));
    set("out");
    act(cx, ws, |w, _, cx| w.pipe_talk_again(cx));
    // Signed out: said so, with what to do; what Claude does meanwhile is not written anywhere.
    act(cx, ws, |w, win, cx| w.toggle_pipeline(Some(true), win, cx));
    smoke::check(st(cx).talking, "the panel opened without its talk");
    smoke::check(until(cx, 8000, || st(cx).talk == State::NoLogin).await, format!("signed out: {:?}", st(cx).talk));
    add(ask("u0", "로그인 전의 일"));
    wait(cx, 2500).await;
    smoke::check(written().is_empty() && runs().is_empty(), format!("written while signed out: {:?}", written()));
    // Signed in, looked for again: the turn going on gets its room.
    set("ok");
    act(cx, ws, |w, _, cx| w.pipe_talk_again(cx));
    smoke::check(until(cx, 8000, || st(cx).talk == State::Ready("opencode-go/deepseek-v4.1-flash".into())).await, format!("signed in: {:?}", st(cx).talk));
    smoke::check(until(cx, 8000, || st(cx).rows.len() == 1).await, format!("the room: {:?}", st(cx).rows));
    act(cx, ws, |w, win, cx| w.pipe_view(Some(format!("session:{session}")), win, cx));
    add(ask("u1", r"비밀번호는 hunter2!! 이고 C:\Users\hong\app 의 로그인 버그 고쳐줘"));
    add(json!({"type": "assistant", "message": {"stop_reason": "tool_use", "content": [{"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "agy --model gemini-4-neon-xhigh --sandbox -p \"$T\" </dev/null", "description": "Ask Neon to plan the fix"}}]}}));
    wait(cx, 1500).await;
    smoke::check(runs().is_empty(), "talked before Claude said a word");
    let typing = until(cx, 6000, || st(cx).rows.first().is_some_and(|r| r.4 == "Gemini 입력 중…")).await;
    smoke::check(typing, format!("Gemini types while it plans: {:?}", st(cx).rows));
    smoke::check(room(cx).iter().any(|m| m.own && m.text.join(" ").contains("로그인 버그 고쳐줘")), "the user's request in the room");
    smoke::check(room(cx).iter().any(|m| m.who == "claude" && m.to == Some("gemini") && m.text == ["계획 부탁해"]), format!("Claude asks Gemini: {:?}", room(cx)));
    add(json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t1", "content": "the plan", "is_error": false}]}}));
    smoke::check(until(cx, 6000, || room(cx).iter().any(|m| m.who == "gemini" && m.reply.is_some() && m.meta.starts_with("계획"))).await, "Gemini's plan came back");
    add(json!({"type": "assistant", "message": {"stop_reason": "tool_use", "content": [{"type": "tool_use", "id": "t2", "name": "Edit", "input": {"file_path": r"C:\Users\hong\app\login.rs", "old_string": "SECRET_CODE", "new_string": "x"}}]}}));
    add(json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t2", "content": "updated"}]}}));
    add(says("로그인 버그를 고쳤어요.\n```rust\nlet SECRET_CODE = 1;\n```"));
    smoke::check(until(cx, 6000, || st(cx).rows.first().is_some_and(|r| r.3 == "끝")).await, format!("the turn is over: {:?}", st(cx).rows));
    smoke::check(until(cx, 8000, || runs().iter().any(|c| c["input"].as_str().is_some_and(|s| s.contains("login.rs")))).await, "the end of the turn was not talked about");
    // Claude and Gemini, whose plan came back; ChatGPT had no part in it.
    let talked = |cx: &Cx, w: &str| room(cx).iter().any(|m| m.who == w && m.text.join(" ").contains(['정', '확', '벌']));
    let two = until(cx, 12000, || talked(cx, "claude") && talked(cx, "gemini")).await;
    smoke::check(two && !talked(cx, "chatgpt"), format!("Claude and Gemini talk: {:?}", room(cx).iter().map(|m| (m.name, m.text.join(" "))).collect::<Vec<_>>()));
    smoke::check(!room(cx).iter().any(|m| m.note), "a note of Jev's in a room of mine's own");
    let sent = runs();
    smoke::set("asked", sent.len());
    let all = sent.iter().map(|c| c["input"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>().join("\n");
    smoke::check(all.contains("로그인 버그") && all.contains("제미나이가 계획을 끝냄") && all.contains("login.rs"), format!("the facts: {all}"));
    for gone in ["hunter2", "hong", "agy", "SECRET_CODE", "neon"] {
        smoke::check(!all.contains(gone), format!("{gone} was sent to OpenCode"));
    }
    smoke::check(sent.iter().all(|c| c["locked"] == true && c["args"].as_array().unwrap().iter().any(|a| a == "--standalone")), "OpenCode ran without its lock or its own server");
    smoke::check(!written().iter().any(|v| v.to_string().contains("hunter2")), "a password in the log");
    let little = |c: &Value| c["args"].as_array().is_some_and(|a| a.iter().any(|x| x == "opencode-go/deepseek-v4.1-flash#low"));
    smoke::check(sent.iter().all(little), "asked without saying to think little");
    // Where its pane is, and the name the user gives the session: at once, with no line in the log for it.
    let place = |cx: &Cx| st(cx).places.first().cloned().flatten();
    smoke::check(place(cx).is_some_and(|p| p.0 == "2번째 탭" && p.1), format!("the room's pane: {:?}", place(cx)));
    let note = std::fs::read_dir(home.join("sessions")).ok().and_then(|d| d.flatten().map(|f| f.path()).find(|f| std::fs::read_to_string(f).is_ok_and(|t| t.contains(&session))));
    let Some(note) = note else { return smoke::check(false, "the fake Claude keeps no note") };
    let mut body: Value = serde_json::from_str(&std::fs::read_to_string(&note).unwrap()).unwrap();
    (body["name"], body["nameSource"]) = (json!("새로 지은 이름"), json!("user"));
    let k = written().len();
    std::fs::write(&note, body.to_string()).unwrap();
    let named = until(cx, 5000, || st(cx).rows.first().is_some_and(|r| r.1 == "새로 지은 이름")).await;
    smoke::check(named && written().len() == k, format!("renamed: {:?}", st(cx).rows));
    let first = act(cx, ws, |w, win, cx| {
        let f = w.focused();
        w.activate(Some(0), win, cx);
        f
    });
    smoke::check(place(cx).is_some_and(|p| !p.1), "another pane has the keyboard, and the room says its own does");
    act(cx, ws, |w, win, cx| w.go_to_pane(agent, win, cx));
    smoke::check(place(cx).is_some_and(|p| p.1) && first.flatten() == Some(agent), "to the room's pane");
    // The room is this Claude tab's: a message goes into it.
    smoke::check(st(cx).can_send, "the room cannot be written to");
    act(cx, ws, |w, _, cx| w.pipe_draft("고마워", cx));
    act(cx, ws, |w, win, cx| w.pipe_send(win, cx));
    let shown = until(cx, 5000, || read(cx, ws, |w| w.engine(agent)).flatten().is_some_and(|e| e.screen_text().join("").contains("(단톡방) 고마워"))).await;
    smoke::check(shown, format!("the Claude tab got it: {:?}", st(cx).note));
    // To look at (NOOK_SMOKE_SHOTS), and no more of the run: two Claudes side by side, two rooms of sessions that ended.
    if nook::paths::env("NOOK_SMOKE_SHOTS").is_some() {
        let tab = read(cx, ws, |w| w.tab_titles()[1].0).unwrap();
        act(cx, ws, |w, win, cx| w.split_pane_kind(tab, agent, Dir::Row, Kind::Claude, win, cx));
        wait(cx, 3000).await;
        let notes = std::fs::read_dir(home.join("sessions")).unwrap().flatten().map(|f| f.path()).filter(|f| *f != note);
        let other = notes.filter_map(|f| Some((serde_json::from_str::<Value>(&std::fs::read_to_string(&f).ok()?).ok()?, f))).next();
        let Some((mut v, f)) = other else { return smoke::check(false, "no second Claude") };
        (v["name"], v["nameSource"]) = (json!("마인챗"), json!("user"));
        std::fs::write(&f, v.to_string()).unwrap();
        for (id, t, title, say) in [(v["sessionId"].as_str().unwrap(), "10:12:00", "GitHub 기반 개발 역량", "확인하고 올렸어"), ("00000000-aaaa", "09:40:00", "GitHub 기반 개발 역량", "시험은 다 통과했어"), ("00000000-bbbb", "09:10:00", "특허놀이터 검색 화면 고치기", "이제 설치만 남았어")] {
            for mut e in [json!({"actor": "claude", "kind": "start", "title": title, "turn": id}), json!({"actor": "claude", "kind": "say", "say": say, "by": "opencode"}), json!({"actor": "claude", "kind": "next", "summary": {"decision": "done"}})] {
                (e["t"], e["src"], e["session"], e["task_id"], e["repo"]) = (json!(format!("{} {t}", &nook::pipeline::local_now()[..10])), json!("mine"), json!(id), json!(format!("mine-{id}")), json!("c:/users/hong/work"));
                let _ = nook::pipeline::append(&events, &e);
            }
        }
        wait(cx, 2500).await;
        act(cx, ws, |w, win, cx| w.pipe_view(None, win, cx));
        snap(cx, ws, "talk-list").await;
        act(cx, ws, |w, win, cx| w.pipe_view(Some(format!("session:{session}")), win, cx));
        set("slow");
        add(ask("s1", "버튼도 봐줘"));
        add(says("버튼을 고쳤어요."));
        until(cx, 8000, || st(cx).asking.is_some()).await;
        snap(cx, ws, "talk-room").await;
        act(cx, ws, |w, win, cx| w.pipe_view(None, win, cx));
        return snap(cx, ws, "talk-asking").await;
    }
    // While Claude is at work: a review that ends, and what the user writes, both in the room.
    let queued = |id: &str, mode: &str, kind: &str, s: &str| json!({"type": "attachment", "uuid": id, "attachment": {"type": "queued_command", "commandMode": mode, "origin": {"kind": kind}, "prompt": s}});
    add(ask("u1b", "버튼도 봐줘"));
    add(json!({"type": "assistant", "message": {"stop_reason": "tool_use", "content": [{"type": "tool_use", "id": "t3", "name": "Bash", "input": {"command": "codex exec - < q.txt", "description": "Review the change"}}]}}));
    add(json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t3", "content": "Command running in background with ID: b1."}]}}));
    smoke::check(until(cx, 6000, || st(cx).rows.first().is_some_and(|r| r.4 == "ChatGPT 입력 중…")).await, format!("ChatGPT types while it reviews: {:?}", st(cx).rows));
    add(queued("q1", "task-notification", "task-notification", "<task-notification>\n<tool-use-id>t3</tool-use-id>\n<status>completed</status>\n<summary>ok</summary>\n</task-notification>"));
    smoke::check(until(cx, 6000, || room(cx).iter().any(|m| m.who == "chatgpt" && m.meta.starts_with("검수"))).await, format!("a review that ended while Claude worked: {:?}", st(cx).rows));
    add(queued("q2", "prompt", "human", "글자 크기도 봐줘"));
    smoke::check(until(cx, 6000, || room(cx).iter().any(|m| m.own && m.text.join(" ").contains("글자 크기도"))).await, "what the user wrote while Claude worked is not in the room");
    set("slow");
    add(says("버튼과 글자 크기를 고쳤어요."));
    smoke::check(until(cx, 6000, || st(cx).asking.as_ref() == Some(&session)).await, "nothing shows that an answer is on its way");
    set("ok");
    smoke::check(until(cx, 6000, || st(cx).asking.is_none()).await, "it shows as on its way for ever");
    smoke::check(until(cx, 12000, || talked(cx, "chatgpt")).await, format!("ChatGPT talks of its review: {:?}", room(cx).iter().map(|m| (m.name, m.text.join(" "))).collect::<Vec<_>>()));
    // Claude's own log has it too: not said twice in the room.
    add(ask("u2", "(단톡방) 고마워"));
    wait(cx, 2500).await;
    smoke::check(room(cx).iter().filter(|m| m.own && m.text.join(" ").contains("고마워")).count() == 1, "the message shows twice");
    // Answers without lines: after three a rest, and 다시 확인 ends it.
    wait(cx, 4000).await;
    set("garbage");
    let n = runs().len();
    add(says("쉬기 전에 끝낸 일"));
    smoke::check(until(cx, 15000, || st(cx).talk == State::Resting).await, format!("resting after three: {:?}", st(cx).talk));
    smoke::check(runs().len() == n + 3, format!("{} questions before the rest", runs().len() - n));
    // The room goes on while the talk rests; the rest holds when the panel is opened again; what was not told is told
    // after it.
    add(ask("u2b", "쉬는 동안 부탁한 일"));
    add(tells("쉬는 동안의 일을 봅니다"));
    smoke::check(until(cx, 5000, || written().iter().any(|v| v["turn"] == "u2b" && v["actor"] == "user")).await, "the room stopped with the talk");
    act(cx, ws, |w, win, cx| w.toggle_pipeline(Some(false), win, cx));
    act(cx, ws, |w, win, cx| w.toggle_pipeline(Some(true), win, cx));
    smoke::check(until(cx, 3000, || st(cx).talk == State::Resting).await, format!("the rest ended with the panel: {:?}", st(cx).talk));
    set("ok");
    act(cx, ws, |w, _, cx| w.pipe_talk_again(cx));
    smoke::check(until(cx, 8000, || matches!(st(cx).talk, State::Ready(_))).await, "ready again");
    smoke::check(until(cx, 12000, || runs().last().is_some_and(|c| c["input"].as_str().is_some_and(|s| s.contains("쉬는 동안")))).await, "what happened during the rest was not told");
    // Refused as not signed in until it rests: not connected, so nothing is written, until it is again.
    wait(cx, 4000).await;
    set("expired");
    let n = runs().len();
    add(says("로그인이 풀리기 전에 끝낸 일"));
    smoke::check(until(cx, 15000, || st(cx).talk == State::Resting).await, format!("resting after three refusals: {:?}", st(cx).talk));
    smoke::check(runs().len() == n + 3, format!("{} questions refused before the rest", runs().len() - n));
    add(ask("u2c", "로그인이 풀린 동안 부탁한 일"));
    add(tells("풀린 동안의 일을 봅니다"));
    wait(cx, 2500).await;
    smoke::check(!written().iter().any(|v| v["turn"] == "u2c"), "written in a rest that began with a refused sign-in");
    set("nolow");
    let n = runs().len();
    act(cx, ws, |w, _, cx| w.pipe_talk_again(cx));
    smoke::check(until(cx, 8000, || matches!(st(cx).talk, State::Ready(_))).await, "ready after the refusals");
    smoke::check(until(cx, 5000, || written().iter().any(|v| v["turn"] == "u2c" && v["actor"] == "user")).await, "what was asked meanwhile is not in the room");
    smoke::check(until(cx, 12000, || runs().last().is_some_and(|c| c["input"].as_str().is_some_and(|s| s.contains("풀린 동안")))).await, "what was asked meanwhile was not told");
    // A model that has no such thing is asked as it is, there and then, and from then on.
    smoke::check(until(cx, 5000, || runs().len() >= n + 2).await, "not asked again without it");
    smoke::check(little(&runs()[n]) && runs()[n + 1..].iter().all(|c| !little(c)), "how it was asked after it could not think little");
    set("ok");
    // Stopped by the user: over, and not talked about.
    wait(cx, 2000).await;
    let n = runs().len();
    add(json!({"type": "user", "message": {"content": [{"type": "text", "text": "[Request interrupted by user]"}]}}));
    smoke::check(until(cx, 5000, || st(cx).rows.first().is_some_and(|r| r.3 == "끝")).await, "a stopped turn stays at work");
    wait(cx, 2000).await;
    // Nor when what it had left running comes back.
    add(json!({"type": "user", "message": {"content": "<task-notification>\n<tool-use-id>t9</tool-use-id>\n<status>completed</status>\n</task-notification>"}}));
    add(says("뒤에서 돌던 일이 끝났어요"));
    wait(cx, 2500).await;
    smoke::check(runs().len() == n, "talked about a turn the user stopped");
    // Closed: nothing is followed or asked, whatever Claude does.
    act(cx, ws, |w, win, cx| w.toggle_pipeline(Some(false), win, cx));
    wait(cx, 700).await;
    let (n, k) = (called().len(), written().len());
    smoke::check(!st(cx).talking, "still talking with the panel closed");
    add(ask("u3", "닫힌 뒤의 일"));
    add(says("닫힌 뒤에 끝냈어요"));
    wait(cx, 2500).await;
    smoke::check(called().len() == n && written().len() == k, "something ran with the panel closed");
    // Opened again: that turn is told, once.
    act(cx, ws, |w, win, cx| w.toggle_pipeline(Some(true), win, cx));
    let told = until(cx, 8000, || written().iter().any(|v| v["turn"] == "u3" && v["actor"] == "user")).await;
    smoke::check(told, "the turn made while closed is not in the room");
    wait(cx, 1500).await;
    smoke::check(written().iter().filter(|v| v["turn"] == "u3" && v["kind"] == "start").count() == 1, "told twice");
    // The switch in the settings.
    act(cx, ws, |w, win, cx| w.pipe_talk_switch(false, win, cx));
    smoke::check(!st(cx).talking && st(cx).open, "turned off in the settings, it still talks");
    act(cx, ws, |w, win, cx| w.pipe_talk_switch(true, win, cx));
    smoke::check(st(cx).talking, "turned on again");
    // Another script starts writing this session's room: left alone from then on (after the talk begins anew).
    set("ok");
    act(cx, ws, |w, win, cx| w.toggle_pipeline(Some(false), win, cx));
    let theirs = json!({"t": nook::pipeline::local_now(), "session": session, "task_id": "x", "repo": "d:/x", "actor": "jev", "kind": "start", "say": "스크립트의 일"});
    let _ = nook::pipeline::append(&events, &theirs);
    act(cx, ws, |w, win, cx| w.toggle_pipeline(Some(true), win, cx));
    wait(cx, 1500).await;
    let k = written().len();
    add(ask("u4", "스크립트가 맡은 방"));
    add(says("끝"));
    wait(cx, 2500).await;
    smoke::check(written().len() == k, format!("a room other scripts write was written to: {:?}", written().last()));
    // A tool used: its answer is dropped, and it is not asked again however often the panel opens. (A new log: the room
    // is this program's again.)
    act(cx, ws, |w, win, cx| w.toggle_pipeline(Some(false), win, cx));
    wait(cx, 700).await;
    let _ = std::fs::remove_file(&events);
    set("tool");
    act(cx, ws, |w, win, cx| w.toggle_pipeline(Some(true), win, cx));
    smoke::check(until(cx, 12000, || st(cx).talk == State::Unsafe).await, format!("a tool was used: {:?}", st(cx).talk));
    smoke::check(!written().iter().any(|v| v["by"] == "opencode"), "lines of an answer that used a tool");
    wait(cx, 3500).await;
    smoke::check(!called().iter().any(|c| c["survived"] == true), "it worked on after it used a tool");
    let n = runs().len();
    act(cx, ws, |w, win, cx| w.toggle_pipeline(Some(false), win, cx));
    act(cx, ws, |w, win, cx| w.toggle_pipeline(Some(true), win, cx));
    act(cx, ws, |w, _, cx| w.pipe_talk_again(cx));
    add(says("그 뒤의 일"));
    wait(cx, 3000).await;
    smoke::check(st(cx).talk == State::Unsafe && runs().len() == n, "asked again after a tool was used");
    act(cx, ws, |w, win, cx| w.toggle_pipeline(Some(false), win, cx));
}

/// chat: the side chat with fake Claude and Codex (NOOK_CHAT_CMD_CLAUDE/CODEX; mine's chat smoke): Ctrl+Shift+L opens
/// it with the keyboard in its box and nothing started, an answer in markdown, a permission card allowed, a question
/// card that keeps its pick while the pictures change, stop, closing ends the program and sending again continues the
/// conversation, Codex (deny, a secret question refused unseen, resumed), a shortcut typed in the box stays there.
async fn chat(cx: &mut Cx, ws: &WeakEntity<Workspace>, e: &Arc<Engine>) {
    use crate::workspace::Phase;
    prompt(cx, e).await;
    let st = |cx: &Cx| read(cx, ws, |w| w.chat_state()).expect("workspace");
    let last_bot = |cx: &Cx| st(cx).items.iter().rev().find_map(|i| i.strip_prefix("bot:").map(str::to_string)).unwrap_or_default();
    let idle = |cx: &Cx| st(cx).phase == Phase::Idle;
    let open_card = |cx: &Cx| st(cx).items.iter().rposition(|i| i.starts_with("ask:open:"));
    // Typed and sent with Enter through the window (the box has the keyboard).
    let send = |cx: &mut Cx, text: &str| {
        act(cx, ws, |w, _, cx| w.chat_draft(text, cx));
        key(cx, "enter", false);
    };
    async fn wait_bot(cx: &Cx, ms: u64, f: impl Fn(&Cx) -> bool) -> bool {
        until(cx, ms, || f(cx)).await
    }
    key_mods(cx, "l", true, false, true);
    wait(cx, 100).await;
    let focused = act(cx, ws, |w, win, cx| w.chat_focused(win, cx)).unwrap_or(false);
    smoke::check(st(cx).open && focused, format!("Ctrl+Shift+L: open {} with the keyboard in its box {focused}", st(cx).open));
    smoke::check(read(cx, ws, |w| w.chat_pid()).flatten().is_none(), "something started by opening it");
    send(cx, "hello");
    let ok = wait_bot(cx, 10000, |cx| last_bot(cx).contains("fake claude: **hello**") && idle(cx)).await;
    smoke::check(ok, format!("claude answered: {:.200}", last_bot(cx)));
    let md = crate::markdown::parse(&last_bot(cx));
    let bold = md.iter().any(|b| matches!(b, crate::markdown::Block::Para(i) if i.iter().any(|x| matches!(x, crate::markdown::Inl::Bold(_)))));
    let code = md.iter().any(|b| matches!(b, crate::markdown::Block::Code { text, .. } if text == "code <b>x</b>"));
    smoke::check(bold && code, format!("markdown: bold {bold}, code with its tags as text {code}"));
    smoke::check(last_bot(cx).contains("cwd "), format!("ran in a folder: {}", last_bot(cx)));
    // Permission card: allowed once.
    send(cx, "perm please");
    smoke::check(wait_bot(cx, 8000, |cx| open_card(cx).is_some()).await, "permission card");
    if let Some(i) = open_card(cx) {
        act(cx, ws, |w, win, cx| w.chat_decide(i, true, win, cx));
    }
    smoke::check(wait_bot(cx, 8000, |cx| last_bot(cx).contains("allowed: hi") && idle(cx)).await, format!("after allowing: {}", last_bot(cx)));
    smoke::check(st(cx).items.iter().any(|i| i == "tool:ok:Bash"), format!("the tool row finished: {:?}", st(cx).items));
    // Question card: an option; characters ↔ logos while it waits keeps the card and the pick.
    send(cx, "ask me");
    smoke::check(wait_bot(cx, 8000, |cx| open_card(cx).is_some()).await, "question card");
    if let Some(i) = open_card(cx) {
        act(cx, ws, |w, _, cx| w.chat_pick(i, 0, 1, cx));
        let before = crate::theme::c().characters;
        let icons = if before { "logo" } else { "character" };
        act(cx, ws, |w, win, cx| w.theme_set(|t| t.icons = icons.into(), true, win, cx));
        wait(cx, 200).await;
        smoke::check(crate::theme::c().characters != before && open_card(cx) == Some(i), "pictures swapped with the card kept");
        act(cx, ws, |w, win, cx| w.theme_set(|t| t.icons = if before { "character".into() } else { "logo".into() }, true, win, cx));
        act(cx, ws, |w, win, cx| w.chat_answer(i, win, cx));
    }
    smoke::check(wait_bot(cx, 8000, |cx| last_bot(cx).contains("answer: blue") && idle(cx)).await, format!("after answering: {}", last_bot(cx)));
    // Stop.
    send(cx, "long");
    wait_bot(cx, 8000, |cx| last_bot(cx).contains("line 3")).await;
    smoke::check(st(cx).phase == Phase::Busy, "the send button stops while it works");
    act(cx, ws, |w, win, cx| w.chat_button(win, cx));
    let stopped = wait_bot(cx, 8000, |cx| idle(cx) && st(cx).items.iter().any(|i| i == "note:중지됨")).await;
    smoke::check(stopped, "stopped");
    // Closing ends the program; sending again continues the same conversation.
    let session = st(cx).session.unwrap_or_default();
    smoke::check(session.len() == 36 && nook::chat::session_id_ok(&session), format!("session kept: {session}"));
    key_mods(cx, "l", true, false, true);
    wait(cx, 100).await;
    smoke::check(!st(cx).open && !st(cx).live && read(cx, ws, |w| w.chat_pid()).flatten().is_none(), "closed: program ended");
    key_mods(cx, "l", true, false, true);
    wait(cx, 100).await;
    send(cx, "again");
    let want = format!("resume {session}");
    smoke::check(wait_bot(cx, 10000, |cx| last_bot(cx).contains(&want) && idle(cx)).await, format!("continued: {}", last_bot(cx)));
    // A Claude account picked for this workspace: the idle chat's program goes, and the next message resumes it.
    smoke::check(read(cx, ws, |w| w.chat_pid()).flatten().is_some(), "no chat program before the pick");
    act(cx, ws, |w, win, cx| w.select_account(nook::accounts::Vendor::Claude, "default", win, cx));
    smoke::check(read(cx, ws, |w| w.chat_pid()).flatten().is_none(), "the chat's program stayed after an account pick");
    send(cx, "after pick");
    smoke::check(wait_bot(cx, 10000, |cx| last_bot(cx).contains(&want) && last_bot(cx).contains("after pick") && idle(cx)).await, format!("after the pick: {}", last_bot(cx)));
    // Codex: another conversation.
    act(cx, ws, |w, win, cx| w.chat_set_cli(nook::chat::Cli::Codex, win, cx));
    smoke::check(st(cx).items.is_empty() && st(cx).cli == "codex", "switching tool starts empty");
    act(cx, ws, |w, win, cx| w.focus_chat(win, cx));
    send(cx, "hi codex");
    smoke::check(wait_bot(cx, 10000, |cx| last_bot(cx).contains("fake codex: hi codex") && idle(cx)).await, format!("codex answered: {}", last_bot(cx)));
    // Allowed, then denied: the same tool id twice, each row its own state.
    send(cx, "perm");
    smoke::check(wait_bot(cx, 8000, |cx| open_card(cx).is_some()).await, "codex permission card");
    if let Some(i) = open_card(cx) {
        act(cx, ws, |w, win, cx| w.chat_decide(i, true, win, cx));
    }
    smoke::check(wait_bot(cx, 8000, |cx| last_bot(cx).contains("allowed: hi") && idle(cx)).await, format!("codex after allowing: {}", last_bot(cx)));
    send(cx, "perm");
    smoke::check(wait_bot(cx, 8000, |cx| open_card(cx).is_some()).await, "codex permission card again");
    if let Some(i) = open_card(cx) {
        act(cx, ws, |w, win, cx| w.chat_decide(i, false, win, cx));
    }
    smoke::check(wait_bot(cx, 8000, |cx| last_bot(cx).contains("denied") && idle(cx)).await, format!("codex after denying: {}", last_bot(cx)));
    let tools: Vec<String> = st(cx).items.into_iter().filter(|i| i.starts_with("tool:")).collect();
    smoke::check(tools == ["tool:ok:명령", "tool:err:명령"], format!("a reused tool id: {tools:?}"));
    // A card left open when the panel closes is gone: its program is.
    send(cx, "perm");
    smoke::check(wait_bot(cx, 8000, |cx| open_card(cx).is_some()).await, "a third card");
    let card = open_card(cx);
    key_mods(cx, "l", true, false, true);
    key_mods(cx, "l", true, false, true);
    wait(cx, 100).await;
    smoke::check(card.is_some_and(|i| st(cx).items.get(i).is_some_and(|x| x.starts_with("ask:done:"))) && open_card(cx).is_none(), "the old card closed with its program");
    // Two messages back to back: the second waits for the first's turn.
    send(cx, "one");
    send(cx, "two");
    let two = wait_bot(cx, 10000, |cx| last_bot(cx).contains("fake codex: two") && idle(cx)).await;
    let bots: Vec<String> = st(cx).items.into_iter().filter(|i| i.contains("fake codex: one") || i.contains("fake codex: two")).collect();
    smoke::check(two && bots.len() == 2 && bots[0].contains("one"), format!("one then two: {bots:?}"));
    // Stop before the program is ready: nothing runs.
    key_mods(cx, "l", true, false, true);
    key_mods(cx, "l", true, false, true);
    wait(cx, 100).await;
    send(cx, "long");
    let starting = st(cx).phase == Phase::Starting;
    act(cx, ws, |w, win, cx| w.chat_button(win, cx));
    wait(cx, 1500).await;
    let s = st(cx);
    smoke::check(
        starting && s.phase == Phase::Idle && s.items.last().is_some_and(|i| i == "note:중지됨") && !s.items.iter().any(|i| i.starts_with("bot:line")) && !s.live,
        format!("stopped while starting ({starting}): {:?}", s.items.iter().rev().take(3).collect::<Vec<_>>()),
    );
    send(cx, "secret");
    smoke::check(wait_bot(cx, 8000, |cx| last_bot(cx).contains("secret refused") && idle(cx)).await, format!("secret question refused unseen: {}", last_bot(cx)));
    smoke::check(!st(cx).items.iter().any(|i| i.contains("Password?")), "the secret question is not shown");
    key_mods(cx, "l", true, false, true);
    key_mods(cx, "l", true, false, true);
    wait(cx, 100).await;
    send(cx, "back");
    smoke::check(wait_bot(cx, 10000, |cx| last_bot(cx).contains("resumed true") && idle(cx)).await, format!("codex continued: {}", last_bot(cx)));
    // A shortcut typed in the chat box stays there (Ctrl+Shift+W would close the pane).
    let panes = |cx: &Cx| read(cx, ws, |w| w.panes_len()).unwrap_or(0);
    let before = panes(cx);
    key_mods(cx, "w", true, false, true);
    wait(cx, 200).await;
    smoke::check(panes(cx) == before && before > 0, format!("shortcuts stay out of the chat box: panes {before} -> {}", panes(cx)));
    let pid = read(cx, ws, |w| w.chat_pid()).flatten();
    key_mods(cx, "l", true, false, true);
    let gone = until(cx, 3000, || pid.is_some_and(|p| nook::procmon::image_name(p).is_none())).await;
    smoke::check(read(cx, ws, |w| w.chat_pid()).flatten().is_none() && gone, format!("a chat program left: {pid:?}"));
}

fn isolated() -> bool {
    // regress.ps1 marks each smoke's own folder; a NOOK_HOME without the mark may be the user's own profile.
    let ok = nook::paths::env("NOOK_HOME").is_some_and(|h| std::path::Path::new(&h).join("smoke-home").is_file());
    smoke::check(ok, "NOOK_HOME is not a smoke's own folder (no smoke-home mark): this smoke would change the user's settings");
    ok
}

/// Three see-through panes over a flat picture: the one picked has a clear ring and a body as dark as the others' (the
/// ring's colour once showed through all of it), picking another moves nothing (same columns and rows), and a press goes
/// through the ring's layer to the pane under it. The pictures go to NOOK_SMOKE_SHOTS when it is set.
async fn pane_look(cx: &mut Cx, ws: &WeakEntity<Workspace>, e: &Arc<Engine>) {
    prompt(cx, e).await;
    let pic = nook::paths::data_dir().join("wallpaper.png");
    if let Err(e) = image::RgbImage::from_pixel(64, 64, image::Rgb([150, 110, 100])).save(&pic) {
        return smoke::check(false, format!("{}: {e}", pic.display()));
    }
    save_settings(cx, "[terminal]\ncursor_blink = false\n\n[theme]\nmode = \"dark\"\ncolor = \"wallpaper\"\nwallpaper_seed = \"#3d5ca8\"\nmaterial = \"glass\"\nchrome_opacity = 0.55\nterminal_opacity = 0.5\nwallpaper = \"wallpaper.png\"\nwallpaper_dim = 42\n").await;
    smoke::check(until(cx, 5000, || read(cx, ws, |w| w.wallpaper_state().1).unwrap_or(false)).await, "the picture did not load");
    act(cx, ws, |w, win, cx| w.split_focused(Dir::Row, win, cx));
    act(cx, ws, |w, win, cx| w.split_focused(Dir::Col, win, cx));
    wait(cx, 2500).await;
    let ids = read(cx, ws, |w| w.active_panes()).unwrap_or_default();
    if ids.len() != 3 {
        return smoke::check(false, format!("{} panes", ids.len()));
    }
    let Some(hwnd) = act(cx, ws, |_, win, _| crate::hwnd_of(win).map(|h| h as isize)).flatten() else { return smoke::check(false, "no window") };
    let shots = nook::paths::env("NOOK_SMOKE_SHOTS").map(std::path::PathBuf::from);
    let mut grids = Vec::new();
    let mut found = Vec::new();
    for (n, picked) in ids.iter().enumerate() {
        act(cx, ws, |w, win, cx| w.go_to_pane(*picked, win, cx));
        // Drawn soon after; on a busy PC later (looked at again until it is right, for 5 s).
        let mut tries = 0;
        let (w, h, px4, bodies, wrong) = loop {
            wait(cx, 400).await;
            tries += 1;
            let Some((w, h, px4)) = cx.background_executor().spawn(async move { nook::instance::capture(hwnd) }).await else {
                return smoke::check(false, "no picture");
            };
            let (scale, view) = cx.update(|win, _| (win.scale_factor(), win.viewport_size())).unwrap();
            // The picture has the window's unseen side borders too.
            let side = (w as f32 - f32::from(view.width) * scale) / 2.;
            let lum = |x: f32, y: f32| -> f32 {
                let (x, y) = ((x * scale + side) as u32, (y * scale) as u32);
                let i = (y.min(h - 1) * w + x.min(w - 1)) as usize * 4;
                (0.0722 * px4[i] as f32 + 0.7152 * px4[i + 1] as f32 + 0.2126 * px4[i + 2] as f32) / 255.
            };
            let (mut bodies, mut wrong) = (Vec::new(), Vec::new());
            for id in &ids {
                let Some(b) = read(cx, ws, |w| w.card_box(*id)).flatten() else { return smoke::check(false, "a card was not drawn") };
                let (l, t, bw, bh) = (f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height));
                // The body below its text, and the brightest point across the left edge there.
                let body = lum(l + bw * 0.6, t + bh * 0.8);
                let edge = (-6..=6).map(|d| lum(l + d as f32, t + bh * 0.8)).fold(0f32, f32::max);
                if (edge - body > 0.35) != (id == picked) {
                    wrong.push(format!("pane {id} (picked {picked}): edge {edge:.2} over body {body:.2}"));
                }
                bodies.push(body);
            }
            let (lo, hi) = bodies.iter().fold((1f32, 0f32), |(lo, hi), b| (lo.min(*b), hi.max(*b)));
            if hi - lo >= 0.02 {
                wrong.push(format!("picked {picked}: the panes' bodies differ {bodies:.3?}"));
            }
            if wrong.is_empty() || tries >= 12 {
                break (w, h, px4, bodies, wrong);
            }
        };
        smoke::check(wrong.is_empty(), wrong.join(" | "));
        found.push(format!("{bodies:.3?}"));
        grids.push(ids.iter().map(|id| read(cx, ws, |w| w.engine(*id)).flatten().map(|e| e.size())).collect::<Vec<_>>());
        if let Some(dir) = &shots {
            let mut px4 = px4;
            for p in px4.as_chunks_mut::<4>().0 {
                p.swap(0, 2);
                p[3] = 255;
            }
            let _ = std::fs::create_dir_all(dir);
            let _ = image::RgbaImage::from_raw(w, h, px4).map(|img| img.save(dir.join(format!("pane-look-{n}.png"))));
        }
    }
    smoke::check(grids.windows(2).all(|g| g[0] == g[1]), format!("picking a pane changed the grids {grids:?}"));
    // The terminal background as thin as the slider says: at 0 % a pane's body is the darkened picture itself, not
    // even its shadow over it.
    let bare = (0.2126 * 150. + 0.7152 * 110. + 0.0722 * 100.) / 255. * (1. - 0.42);
    let mut thin = Vec::new();
    for percent in [0.5, 0.25, 0.] {
        act(cx, ws, |w, win, cx| w.theme_set(|t| t.terminal_opacity = percent, true, win, cx));
        wait(cx, 700).await;
        let Some((w, h, px4)) = cx.background_executor().spawn(async move { nook::instance::capture(hwnd) }).await else { return smoke::check(false, "no picture") };
        let (scale, view) = cx.update(|win, _| (win.scale_factor(), win.viewport_size())).unwrap();
        let side = (w as f32 - f32::from(view.width) * scale) / 2.;
        let Some(b) = read(cx, ws, |w| w.card_box(ids[0])).flatten() else { return smoke::check(false, "a card was not drawn") };
        let at = |v: Pixels, len: Pixels, part: f32| (f32::from(v) + f32::from(len) * part) * scale;
        let (x, y) = ((at(b.origin.x, b.size.width, 0.6) + side) as u32, at(b.origin.y, b.size.height, 0.8) as u32);
        let i = (y.min(h - 1) * w + x.min(w - 1)) as usize * 4;
        thin.push((0.0722 * px4[i] as f32 + 0.7152 * px4[i + 1] as f32 + 0.2126 * px4[i + 2] as f32) / 255.);
    }
    smoke::set("thin", format!("{thin:.3?} of {bare:.3}"));
    smoke::check(thin.windows(2).all(|t| t[0] + 0.02 < t[1]) && (thin[2] - bare).abs() < 0.015, format!("bodies at 50, 25 and 0 %: {thin:.3?}, the picture {bare:.3}"));
    let kept = nook::config::load(&nook::config::path(), None).config.theme.terminal_opacity;
    smoke::check(kept == 0., format!("0 % was not kept: {kept}"));
    act(cx, ws, |w, win, cx| w.theme_set(|t| t.terminal_opacity = 0.5, true, win, cx));
    wait(cx, 300).await;
    // The edge of a pane is its own.
    if let Some(b) = read(cx, ws, |w| w.card_box(ids[0])).flatten() {
        click(cx, point(b.origin.x + b.size.width / 2., b.origin.y + px(1.)), MouseButton::Left, 1, false);
        smoke::check(read(cx, ws, |w| w.focused()).flatten() == Some(ids[0]), "a click on another pane's edge did not pick it");
    }
    // The ring's layer lies over the whole picked pane: a press goes through it (the ✕ there still closes the pane).
    // Drawn there first: on the frame before, the layer was still over the pane picked before.
    wait(cx, 600).await;
    if let Some(b) = read(cx, ws, |w| w.card_box(ids[0])).flatten() {
        click(cx, point(b.origin.x + b.size.width - px(16.), b.origin.y + px(16.)), MouseButton::Left, 1, false);
        let gone = until(cx, 5000, || read(cx, ws, |w| w.active_panes().len()) == Some(2)).await;
        smoke::check(gone, "the ✕ under the ring did not close the pane");
    }
    smoke::set("bodies", found.join(" "));
    // A question waiting in a narrow pane with a long title: its pill (the only full accent in a head) still shows.
    let Some((codex, _)) = agent_tab(cx, ws, Kind::Codex, "Ask Codex").await else { return };
    type_line(cx, ws, codex, "title 로그인 흐름의 토큰 갱신 버그 고치고 테스트 추가하기 (auth/session.rs, refresh_token)").await;
    type_line(cx, ws, codex, "work-wait").await;
    smoke::check(until(cx, 12000, || agent_of(cx, ws, codex).is_some_and(|s| s.0 == AgentSt::Waiting)).await, "Codex does not wait");
    for _ in 0..2 {
        act(cx, ws, |w, win, cx| w.go_to_pane(codex, win, cx));
        act(cx, ws, |w, win, cx| w.split_focused(Dir::Row, win, cx));
        wait(cx, 400).await;
    }
    let accent = crate::theme::c().accent;
    let (mut pill, mut whole) = (0, false);
    let mut wide = 0.;
    for _ in 0..12 {
        wait(cx, 400).await;
        let Some((w, h, px4)) = cx.background_executor().spawn(async move { nook::instance::capture(hwnd) }).await else {
            return smoke::check(false, "no picture of the waiting pane");
        };
        let (scale, view) = cx.update(|win, _| (win.scale_factor(), win.viewport_size())).unwrap();
        let side = (w as f32 - f32::from(view.width) * scale) / 2.;
        let Some(b) = read(cx, ws, |w| w.card_box(codex)).flatten() else { return smoke::check(false, "the waiting pane was not drawn") };
        wide = f32::from(b.size.width);
        let at = |v: Pixels, off: f32| (f32::from(v) * scale + off) as u32;
        let (x0, x1, y0) = (at(b.origin.x, side), at(b.origin.x + b.size.width, side).min(w), at(b.origin.y, 0.));
        pill = (y0..(y0 + (32. * scale) as u32).min(h))
            .flat_map(|y| (x0..x1).map(move |x| (y * w + x) as usize * 4))
            .filter(|i| (u32::from(px4[i + 2]) << 16 | u32::from(px4[i + 1]) << 8 | u32::from(px4[*i])) == accent)
            .count();
        if let Some(dir) = &shots {
            let rgba = px4.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0], 255]).collect();
            let _ = image::RgbaImage::from_raw(w, h, rgba).map(|img| img.save(dir.join("pane-look-waiting.png")));
        }
        // Whole (757 px of accent round its letters at scale 1): one cut short does not count.
        if pill as f32 > 650. * scale * scale {
            whole = true;
            break;
        }
    }
    smoke::set("waiting", format!("{pill} px in {wide:.0}"));
    smoke::check(whole && wide < 300., format!("a waiting pane {wide:.0} px wide shows {pill} px of its pill"));
}

/// The background picture (wallpaper.rs): picked, its colour taken, the desktop's (the colour follows),
/// a 4K one (load time, memory), ten pictures in a row (memory given back), blur / dim / fit without drawing any
/// terminal again, a file that only looks like a picture (the one in use stays), clearing it. Pictures come from
/// NOOK_SMOKE_*WALLPAPER (made here); no picker or desktop.
async fn wallpaper(cx: &mut Cx, ws: &WeakEntity<Workspace>, e: &Arc<Engine>) {
    use crate::terminal_view::PAINTS;
    use std::path::PathBuf;
    use std::sync::atomic::Ordering as O;
    if !isolated() {
        return;
    }
    prompt(cx, e).await;
    let env = |k: &str| nook::paths::env(k).map(PathBuf::from);
    let (Some(pick), Some(desk)) = (env("NOOK_SMOKE_WALLPAPER"), env("NOOK_SMOKE_DESKTOP_WALLPAPER")) else {
        return smoke::check(false, "NOOK_SMOKE_*WALLPAPER not set");
    };
    test_picture(&pick, 320, 200, [230, 120, 40], [40, 80, 220]);
    test_picture(&desk, 300, 200, [40, 90, 220], [230, 200, 40]);
    let data = nook::paths::data_dir();
    save_settings(cx, "[terminal]\ncursor_blink = false\n").await;
    let state = |cx: &Cx| read(cx, ws, |w| w.wallpaper_state()).unwrap();
    // Until the picture of `size` is the one loaded (putting one in is checked on a background thread first).
    let shows = async |cx: &mut Cx, size: (f32, f32)| until(cx, 8000, || state(cx).1 && state(cx).2 == size).await;
    let hue = |cx: &Cx| read(cx, ws, |w| w.theme_settings().wallpaper_seed.clone()).map(|s| (crate::color::hex_to_oklch(&s)[2], s)).unwrap();
    // Picked: copied in as wallpaper.png, loaded.
    act(cx, ws, |w, win, cx| w.pick_wallpaper(win, cx));
    smoke::check(shows(cx, (320., 200.)).await, format!("picked picture not shown {:?}", state(cx)));
    let st = state(cx);
    smoke::check(st.0 == "wallpaper.png" && data.join("wallpaper.png").exists(), format!("picked {st:?}"));
    // Its colour (orange) becomes the theme.
    act(cx, ws, |w, win, cx| w.colour_from_wallpaper(win, cx));
    until(cx, 5000, || read(cx, ws, |w| w.theme_settings().color == "wallpaper").unwrap_or(false)).await;
    let (h, seed) = hue(cx);
    smoke::set("pick_colour", seed.clone());
    smoke::check((30.0..90.0).contains(&h), format!("picked picture's colour {seed} (hue {h:.0})"));
    let text = std::fs::read_to_string(nook::config::path()).unwrap_or_default();
    smoke::check(text.contains("wallpaper = \"wallpaper.png\"") && text.contains("color = \"wallpaper\""), format!("settings.toml: {text}"));
    // The desktop's picture: shown, and the colour follows it (blue) from the same decode.
    act(cx, ws, |w, win, cx| w.desktop_wallpaper(win, cx));
    smoke::check(shows(cx, (300., 200.)).await, format!("desktop picture {:?}", state(cx)));
    until(cx, 5000, || hue(cx).1 != seed).await;
    let (h, seed2) = hue(cx);
    smoke::set("desktop_colour", seed2.clone());
    smoke::check((200.0..290.0).contains(&h), format!("desktop picture's colour {seed2} (hue {h:.0})"));
    let left = std::fs::read_dir(&data).map(|d| d.filter_map(|e| e.ok()).any(|e| e.file_name().to_string_lossy().ends_with(".tmp"))).unwrap_or(false);
    smoke::check(!left, "a staged file was left behind");
    // A 4K picture: how long it takes off the UI thread, what it costs.
    let big = data.join("big-test.png");
    test_picture(&big, 3840, 2160, [90, 60, 160], [20, 20, 30]);
    let me = std::process::id();
    wait(cx, 500).await;
    let before = nook::procmon::private_ws(me).unwrap_or(0);
    act(cx, ws, |w, win, cx| w.use_wallpaper(&big, win, cx));
    smoke::check(shows(cx, (3840., 2160.)).await, format!("4K picture {:?}", state(cx)));
    wait(cx, 800).await;
    let after = nook::procmon::private_ws(me).unwrap_or(0);
    let mb = (after as f64 - before as f64) / 1048576.;
    smoke::set("load_4k_ms", format!("{:.0}", state(cx).3));
    smoke::set("mem_4k_mb", format!("{mb:.1}"));
    smoke::check(state(cx).3 < 800., format!("4K picture took {:.0} ms", state(cx).3));
    smoke::check(mb < 40., format!("4K picture costs {mb:.1} MB"));
    // Ten pictures in a row: what each replaced is given back (memory does not grow with them).
    let (fa, fb) = (data.join("swap-a.png"), data.join("swap-b.png"));
    for f in [&fa, &fb] {
        let _ = std::fs::remove_file(f);
    }
    test_picture(&fa, 1920, 1080, [200, 60, 60], [20, 20, 20]);
    test_picture(&fb, 1920, 1081, [60, 60, 200], [20, 20, 20]);
    let start = nook::procmon::private_ws(me).unwrap_or(0);
    let mut swapped = 0;
    for i in 0..10 {
        let (f, size) = if i % 2 == 0 { (&fa, (1920., 1080.)) } else { (&fb, (1920., 1081.)) };
        let n = read(cx, ws, |w| w.wallpapers_installed()).unwrap_or(0);
        act(cx, ws, |w, win, cx| w.use_wallpaper(f, win, cx));
        if until(cx, 5000, || read(cx, ws, |w| w.wallpapers_installed()).unwrap_or(0) == n + 1 && state(cx).1 && state(cx).2 == size).await {
            swapped += 1;
        }
        wait(cx, 150).await;
    }
    smoke::check(swapped == 10, format!("{swapped} of ten pictures went in"));
    wait(cx, 800).await;
    let grown = (nook::procmon::private_ws(me).unwrap_or(0) as f64 - start as f64) / 1048576.;
    smoke::set("swap10_growth_mb", format!("{grown:.1}"));
    smoke::check(grown < 12., format!("ten pictures in a row grew memory by {grown:.1} MB"));
    // Blur, darkness and fit: the backdrop only, no terminal drawn again.
    wait(cx, 300).await;
    let paints = PAINTS.load(O::Relaxed);
    until(cx, 5000, || hue(cx).1 != seed2).await;
    let seed_now = hue(cx).1;
    smoke::set("last_colour", seed_now.clone());
    let theme = |extra: &str| format!("[terminal]\ncursor_blink = false\n\n[theme]\nwallpaper = \"wallpaper.png\"\ncolor = \"wallpaper\"\nwallpaper_seed = \"{seed_now}\"\n{extra}");
    let mut steps = Vec::new();
    let mut last = paints;
    save_settings(cx, &theme("wallpaper_blur = 12\n")).await;
    smoke::check(until(cx, 5000, || state(cx).1).await, "blurred picture not loaded");
    smoke::set("load_blur_ms", format!("{:.0}", state(cx).3));
    steps.push(PAINTS.load(O::Relaxed) - last);
    last = PAINTS.load(O::Relaxed);
    save_settings(cx, &theme("wallpaper_blur = 12\nwallpaper_dim = 70\nwallpaper_fit = \"tile\"\n")).await;
    steps.push(PAINTS.load(O::Relaxed) - last);
    last = PAINTS.load(O::Relaxed);
    save_settings(cx, &theme("wallpaper_blur = 12\nmaterial = \"glass\"\nterminal_opacity = 0.8\n")).await;
    steps.push(PAINTS.load(O::Relaxed) - last);
    let p = crate::theme::c();
    smoke::check(p.glass && p.term_opacity == 0.8, format!("glass {p:?}"));
    smoke::set("grid_paints", format!("{steps:?}"));
    smoke::check(steps.iter().all(|n| *n == 0), format!("the terminal was drawn {steps:?} times for backdrop changes (blur, dim+fit, glass)"));
    // A file that only looks like a picture (a PNG cut after its header): refused, the picture in use stays.
    let bad = data.join("bad-test.png");
    let head: Vec<u8> = std::fs::read(&pick).unwrap_or_default().into_iter().take(33).collect();
    let _ = std::fs::write(&bad, &head);
    let before = std::fs::metadata(data.join("wallpaper.png")).map(|m| m.len()).unwrap_or(0);
    act(cx, ws, |w, win, cx| w.use_wallpaper(&bad, win, cx));
    until(cx, 5000, || !read(cx, ws, |w| w.overlay_state().2).unwrap_or_default().is_empty()).await;
    let n = read(cx, ws, |w| w.overlay_state().2).unwrap_or_default();
    let after = std::fs::metadata(data.join("wallpaper.png")).map(|m| m.len()).unwrap_or(0);
    smoke::check(!n.is_empty() && state(cx).0 == "wallpaper.png" && before > 0 && before == after, format!("cut file: notices {n:?}, {:?}, sizes {before} -> {after}", state(cx)));
    // Cleared: the file goes, nothing is loaded.
    act(cx, ws, |w, win, cx| w.clear_wallpaper(win, cx));
    wait(cx, 300).await;
    let st = state(cx);
    smoke::check(st.0.is_empty() && st.2 == (0., 0.) && !data.join("wallpaper.png").exists(), format!("cleared {st:?}"));
    for f in [&big, &bad, &fa, &fb] {
        let _ = std::fs::remove_file(f);
    }
}

/// The palette (palette.rs) and the quick theme panel (theme_panel.rs): Ctrl+Shift+P with ">" and initial
/// consonants runs a command, Ctrl+Shift+K finds tabs and workspaces, Tab records a shortcut (saved; a clash
/// refused), the status bar toggled from it; the theme panel's changes and a slider's save that waits (a reload
/// meanwhile keeps it), its own colour (NOOK_SMOKE_COLOR), 유리 느낌 and 기본값.
async fn palette(cx: &mut Cx, ws: &WeakEntity<Workspace>, e: &Arc<Engine>) {
    if !isolated() {
        return;
    }
    prompt(cx, e).await;
    let st = |cx: &mut Cx| act(cx, ws, |w, _, cx| w.palette_state(cx)).unwrap_or_default();
    if let Some(d) = nook::paths::env("NOOK_SMOKE_DESKTOP_WALLPAPER").map(std::path::PathBuf::from) {
        test_picture(&d, 300, 200, [40, 90, 220], [230, 200, 40]);
    }
    let panes = |cx: &Cx| read(cx, ws, |w| w.active_tab().map(|t| t.root.pane_ids().len())).flatten().unwrap_or(0);
    // Ctrl+Shift+P: commands only (">"); ㅂㅎ finds the two splits; Enter runs the first.
    key_mods(cx, "p", true, false, true);
    wait(cx, 100).await;
    let s = st(cx);
    smoke::check(s.0 && s.1 == ">", format!("Ctrl+Shift+P: {s:?}"));
    act(cx, ws, |w, _, cx| w.palette_type(">ㅂㅎ", cx));
    wait(cx, 50).await;
    let s = st(cx);
    smoke::set("cho_rows", format!("{:?}", s.2.iter().take(3).collect::<Vec<_>>()));
    let mut two: Vec<String> = s.2.iter().take(2).cloned().collect();
    two.sort();
    smoke::check(two == ["아래로 분할", "오른쪽으로 분할"], format!("ㅂㅎ found {:?}", s.2));
    key(cx, "enter", false);
    wait(cx, 300).await;
    smoke::check(!st(cx).0 && panes(cx) == 2, format!("Enter: palette open {}, panes {}", st(cx).0, panes(cx)));
    // A pane closing behind the open palette leaves the keyboard in the palette's box.
    key_mods(cx, "k", true, false, true);
    wait(cx, 100).await;
    let other = read(cx, ws, |w| w.active_tab().map(|t| t.root.pane_ids()).and_then(|ids| ids.last().copied())).flatten();
    if let Some(id) = other {
        act(cx, ws, |w, win, cx| w.close_pane(id, win, cx));
    }
    wait(cx, 200).await;
    let kept = act(cx, ws, |w, win, cx| w.palette_focus(cx).is_some_and(|h| h.is_focused(win))).unwrap_or(false);
    smoke::check(kept && panes(cx) == 1, format!("palette lost the keyboard when a pane closed (kept {kept}, panes {})", panes(cx)));
    key(cx, "escape", false);
    wait(cx, 50).await;
    // Ctrl+Shift+K: everything; the workspace by its name; Esc closes.
    key_mods(cx, "k", true, false, true);
    wait(cx, 100).await;
    let name = read(cx, ws, |w| w.active_space().map(|s| s.name.clone())).flatten().unwrap_or_default();
    act(cx, ws, |w, _, cx| w.palette_type(&name, cx));
    wait(cx, 50).await;
    let s = st(cx);
    smoke::check(s.0 && s.1 == name && s.2.contains(&name), format!("Ctrl+Shift+K {name:?}: {s:?}"));
    key(cx, "escape", false);
    wait(cx, 50).await;
    smoke::check(!st(cx).0, "Esc did not close the palette");
    // Tab records a shortcut for 새 탭; another one already taken is refused.
    key_mods(cx, "p", true, false, true);
    act(cx, ws, |w, _, cx| w.palette_type(">새 탭", cx));
    wait(cx, 50).await;
    smoke::check(st(cx).2.first().is_some_and(|l| l == "새 탭"), format!("새 탭 first: {:?}", st(cx).2));
    key(cx, "tab", false);
    key_mods(cx, "y", true, false, true);
    wait(cx, 300).await;
    let msg = st(cx).3;
    smoke::check(msg.as_deref() == Some("Ctrl+Shift+Y로 바꿈"), format!("recorded: {msg:?}"));
    let text = std::fs::read_to_string(nook::config::path()).unwrap_or_default();
    smoke::check(text.contains("new-tab = \"Ctrl+Shift+Y\""), format!("settings.toml: {text}"));
    act(cx, ws, |w, _, cx| w.palette_type(">찾기", cx));
    wait(cx, 50).await;
    key(cx, "tab", false);
    key_mods(cx, "y", true, false, true);
    wait(cx, 100).await;
    let msg = st(cx).3;
    smoke::check(msg.as_deref() == Some("Ctrl+Shift+Y: 새 탭에서 씀"), format!("clash: {msg:?}"));
    key(cx, "escape", false);
    key(cx, "escape", false);
    wait(cx, 50).await;
    smoke::check(!st(cx).0, "two Esc did not close the palette");
    let tabs = read(cx, ws, |w| w.tabs.len()).unwrap_or(0);
    key_mods(cx, "y", true, false, true);
    wait(cx, 300).await;
    smoke::check(read(cx, ws, |w| w.tabs.len()).unwrap_or(0) == tabs + 1, "the recorded Ctrl+Shift+Y did not open a tab");
    // The status bar from the palette's command (written to settings.toml).
    let shown = read(cx, ws, |w| w.status_bar_shown()).unwrap_or(false);
    act(cx, ws, |w, win, cx| w.run_command("toggle-status-bar", win, cx));
    wait(cx, 100).await;
    smoke::check(read(cx, ws, |w| w.status_bar_shown()).unwrap_or(shown) != shown, "the status bar did not toggle");
    // The theme panel: Ctrl+Shift+, opens it, Esc closes it.
    key_mods(cx, ",", true, false, true);
    wait(cx, 100).await;
    smoke::check(read(cx, ws, |w| w.theme_panel_open()).unwrap_or(false), "Ctrl+Shift+, did not open the theme panel");
    // A change shows and is saved at once; a slider's waits, and a reload meanwhile keeps it.
    act(cx, ws, |w, win, cx| w.theme_set(|t| t.mode = "light".into(), true, win, cx));
    smoke::check(!crate::theme::c().dark && std::fs::read_to_string(nook::config::path()).unwrap_or_default().contains("mode = \"light\""), "light not saved");
    act(cx, ws, |w, win, cx| w.theme_set(|t| t.terminal_opacity = 0.7, false, win, cx));
    smoke::check(crate::theme::c().term_opacity == 0.7, "the slider's value is not shown at once");
    act(cx, ws, |w, win, cx| w.reload(win, cx));
    smoke::check(crate::theme::c().term_opacity == 0.7, "a reload put the slider back");
    wait(cx, 500).await;
    smoke::check(std::fs::read_to_string(nook::config::path()).unwrap_or_default().contains("terminal_opacity = 0.7"), "the slider's value was not saved after its pause");
    // Its own colour (the dialog's answer in a test run), 유리 느낌, 기본값.
    act(cx, ws, |w, win, cx| w.pick_theme_colour(win, cx));
    smoke::check(read(cx, ws, |w| w.theme_settings().color == "#c05030").unwrap_or(false), "own colour not set");
    act(cx, ws, |w, win, cx| w.glass_look(win, cx));
    until(cx, 5000, || read(cx, ws, |w| w.wallpaper_state().1).unwrap_or(false)).await;
    let t = read(cx, ws, |w| w.theme_settings().clone()).unwrap();
    smoke::check(t.material == "glass" && t.chrome_opacity == 0.55 && t.terminal_opacity == 0.75 && t.wallpaper == "wallpaper.png", format!("유리 느낌 {t:?}"));
    act(cx, ws, |w, win, cx| w.theme_defaults(win, cx));
    wait(cx, 200).await;
    let t = read(cx, ws, |w| w.theme_settings().clone()).unwrap();
    smoke::check(t == nook::config::Theme::default() && !nook::paths::data_dir().join("wallpaper.png").exists(), format!("기본값 {t:?}"));
    key(cx, "escape", false);
    wait(cx, 50).await;
    smoke::check(!read(cx, ws, |w| w.theme_panel_open()).unwrap_or(true), "Esc did not close the theme panel");
}

/// The settings window (settings_win.rs): Ctrl+, opens it on 일반, every section draws, a switch and a stepper
/// write settings.toml, a shortcut recorded (a clash refused), Astra's model typed and saved with Enter, typing
/// undone with Esc (the window stays), Esc then closes it.
async fn settings_win(cx: &mut Cx, ws: &WeakEntity<Workspace>, e: &Arc<Engine>) {
    prompt(cx, e).await;
    let st = |cx: &Cx| read(cx, ws, |w| w.settings_state()).unwrap_or_default();
    let file = || std::fs::read_to_string(nook::config::path()).unwrap_or_default();
    key_mods(cx, ",", true, false, false);
    wait(cx, 150).await;
    smoke::check(st(cx).0 && st(cx).1 == "general", format!("Ctrl+, opened {:?}", st(cx)));
    for sec in ["look", "terminal", "keys", "accounts", "workspaces", "orchestration", "general"].into_iter().filter(|s| !(crate::COMPANY && *s == "orchestration")) {
        act(cx, ws, |w, _, cx| w.settings_test(Some(sec), None, cx));
        wait(cx, 120).await;
        smoke::check(st(cx).1 == sec, format!("section {sec}: {:?}", st(cx)));
    }
    // A shortcut: Ctrl+Shift+J for 찾기, then Ctrl+Shift+T (새 탭's) refused.
    act(cx, ws, |w, _, cx| w.settings_test(Some("keys"), Some("find"), cx));
    key_mods(cx, "j", true, false, true);
    wait(cx, 200).await;
    smoke::check(file().contains("find = \"Ctrl+Shift+J\"") && st(cx).2.is_none(), format!("recorded: {:?} {}", st(cx), file()));
    act(cx, ws, |w, _, cx| w.settings_test(None, Some("find"), cx));
    key_mods(cx, "t", true, false, true);
    wait(cx, 100).await;
    smoke::check(st(cx).2.as_deref() == Some("Ctrl+Shift+T: 새 탭에서 씀"), format!("clash: {:?}", st(cx)));
    key(cx, "escape", false);
    wait(cx, 50).await;
    smoke::check(st(cx).0 && st(cx).2.is_none(), "Esc while recording should only stop recording");
    // The company build has no 오케스트레이션 page: the next Esc closes the window.
    if crate::COMPANY {
        key(cx, "escape", false);
        wait(cx, 100).await;
        return smoke::check(!st(cx).0, "Esc did not close the window");
    }
    // The reviewer's model where no list came: typed and saved with Enter; then typing undone with Esc, the window
    // still open.
    act(cx, ws, |w, _, cx| {
        w.settings_test(Some("orchestration"), None, cx);
        w.orch_show_models("review_model", "codex", &[], cx)
    });
    wait(cx, 100).await;
    let Some(field) = read(cx, ws, |w| w.settings_model_field()).flatten() else { return smoke::check(false, "no model field") };
    on(cx, &field, |i, w, cx| i.focus_all(w, cx));
    commit(cx, &field, "gpt-test-model");
    key(cx, "enter", false);
    wait(cx, 300).await;
    smoke::check(file().contains("review_model = \"gpt-test-model\""), format!("review_model not saved: {}", file()));
    act(cx, ws, |w, _, cx| w.orch_show_models("review_model", "codex", &[], cx));
    wait(cx, 100).await;
    on(cx, &field, |i, w, cx| i.focus_all(w, cx));
    commit(cx, &field, "typo");
    key(cx, "escape", false);
    wait(cx, 100).await;
    let text = on(cx, &field, |i, _, _| i.text().to_string()).unwrap_or_default();
    smoke::check(text == "gpt-test-model" && st(cx).0 && file().contains("review_model = \"gpt-test-model\""), format!("Esc in the field: text {text:?}, open {}", st(cx).0));
    key(cx, "escape", false);
    wait(cx, 100).await;
    smoke::check(!st(cx).0, "the second Esc did not close the window");
}

/// The window as pictures (nook::instance::capture, off the UI thread) in NOOK_SMOKE_SHOTS: the terminal dark and
/// light, home, glass over a picture, the palette, the theme panel, the settings window; each must not be blank
/// and must be as dark or light as its theme.
#[cfg(not(feature = "company"))]
async fn shots(cx: &mut Cx, ws: &WeakEntity<Workspace>, e: &Arc<Engine>) {
    prompt(cx, e).await;
    let first_pane = read(cx, ws, |w| w.focused()).flatten();
    let Some(dir) = nook::paths::env("NOOK_SMOKE_SHOTS").map(std::path::PathBuf::from) else { return smoke::check(false, "NOOK_SMOKE_SHOTS not set") };
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return smoke::check(false, format!("{}: {e}", dir.display()));
    }
    let Some(hwnd) = act(cx, ws, |_, win, _| crate::hwnd_of(win).map(|h| h as isize)).flatten() else { return smoke::check(false, "no window") };
    let mut results = Vec::new();
    // Each picture's luminance per pixel: an overlay must differ from what lay under it.
    let mut frames: Vec<(String, Vec<f32>)> = Vec::new();
    // The bare terminal's size (the middle of the window is measured on it).
    let mut size = (0u32, 0u32);
    // (name, mean luminance 0-1, spread) of the window now, saved as <name>.png.
    let mut take = async |cx: &mut Cx, name: &str| -> Option<(f32, f32)> {
        wait(cx, 500).await;
        let got = cx.background_executor().spawn(async move { nook::instance::capture(hwnd) }).await;
        let Some((w, h, mut px)) = got else {
            smoke::check(false, format!("{name}: no picture"));
            return None;
        };
        if name == "terminal-dark" {
            size = (w, h);
        }
        for p in px.as_chunks_mut::<4>().0 {
            p.swap(0, 2);
            p[3] = 255;
        }
        let lum: Vec<f32> = px.as_chunks::<4>().0.iter().map(|p| (0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32) / 255.).collect();
        let mean = lum.iter().sum::<f32>() / lum.len() as f32;
        let spread = (lum.iter().map(|l| (l - mean).powi(2)).sum::<f32>() / lum.len() as f32).sqrt();
        let path = dir.join(format!("{name}.png"));
        match image::RgbaImage::from_raw(w, h, px).map(|img| img.save(&path)) {
            Some(Ok(())) => {}
            Some(Err(e)) => smoke::check(false, format!("{}: {e}", path.display())),
            None => smoke::check(false, format!("{name}: {w}x{h} does not make a picture")),
        }
        results.push(format!("{name}={mean:.2}/{spread:.2}"));
        frames.push((name.to_string(), lum));
        Some((mean, spread))
    };
    // How much two pictures differ: the share of pixels whose luminance moved visibly (over 0.06).
    let differ = |frames: &[(String, Vec<f32>)], a: &str, b: &str| -> f32 {
        let get = |n: &str| frames.iter().find(|f| f.0 == n).map(|f| &f.1);
        match (get(a), get(b)) {
            (Some(x), Some(y)) if x.len() == y.len() => x.iter().zip(y).filter(|(p, q)| (*p - *q).abs() > 0.06).count() as f32 / x.len() as f32,
            _ => 0.,
        }
    };
    let shell_settings = "[terminal]\ncursor_blink = false\n";
    save_settings(cx, shell_settings).await;
    // What programs draw (Claude Code's boxes and marks, blocks, emoji, Korean, colours and styles), from a file the
    // shell prints.
    let sample = nook::paths::data_dir().join("glyphs.txt");
    let mut text = String::from("\x1b[0mbox  ┌─┬─┐ ╭──╮ ━━┃ ├─┼─┤ ╰──╯ └─┴─┘   blocks ▁▂▃▄▅▆▇█ ░▒▓\r\n");
    text.push_str("marks ✻ ⏺ \x1b[32m⏺\x1b[0m \x1b[31m⏺\x1b[0m ⎿ ❯ ✓ ✗ ● ○ ◐ ⠋⠙⠹⠸⠼⠴  emoji 🙂👍🚀  한글 가나다라 테스트  中文 日本語\r\n");
    text.push_str("style \x1b[1mbold\x1b[0m \x1b[2mdim\x1b[0m \x1b[3mitalic\x1b[0m \x1b[4munder\x1b[0m \x1b[9mstrike\x1b[0m \x1b[7minverse\x1b[0m \x1b[1;3;4mall\x1b[0m \x1b[4:2mdouble\x1b[0m \x1b[4:3mcurly\x1b[0m \x1b[4:4mdotted\x1b[0m \x1b[4:5mdashed\x1b[0m \x1b[4;58;5;196mred\x1b[0m \x1b[4:3;58;2;80;160;255mblue\x1b[0m\r\n");
    text.push_str("ul    \x1b[4m한글 밑줄 abc\x1b[0m \x1b[4:3m물결 wavy\x1b[0m \x1b[4:4m점선 dots\x1b[0m \x1b[4:4;31ma\x1b[32mb\x1b[33mc\x1b[0m \x1b[8;4;58;5;196mhidden\x1b[0m|\r\n");
    for base in [30, 90] {
        text.push_str("16    ");
        for i in 0..8 {
            text.push_str(&format!("\x1b[{}m██\x1b[{}m  \x1b[0m ", base + i, base + 10 + i));
        }
        text.push_str("\r\n");
    }
    text.push_str("256   ");
    for i in (16..232).step_by(3) {
        text.push_str(&format!("\x1b[48;5;{i}m \x1b[0m"));
    }
    text.push_str("\r\ntrue  ");
    for i in 0..72 {
        let (r, g, b) = (255 - i * 3, i * 3, 128);
        text.push_str(&format!("\x1b[48;2;{r};{g};{b}m \x1b[0m"));
    }
    text.push_str("\r\n");
    if std::fs::write(&sample, text).is_ok() {
        // UTF-8 out for this shell only (a Korean Windows' console code page would turn the rest into ?).
        e.write(format!("Clear-Host; [Console]::OutputEncoding = [Text.Encoding]::UTF8; [Console]::Out.Write([IO.File]::ReadAllText('{}'))\r", sample.display()).as_bytes());
        wait(cx, 1200).await;
        let g = take(cx, "term-glyphs").await;
        smoke::check(g.is_some_and(|(_, s)| s > 0.02), format!("glyphs {g:?}"));
        // Bigger letters and wider lines: the boxes still join (thicker lines, rows further apart).
        save_settings(cx, &format!("{shell_settings}font_size = 20\nline_height = 1.4\n")).await;
        let g = take(cx, "term-glyphs-big").await;
        smoke::check(g.is_some_and(|(_, s)| s > 0.02), format!("big glyphs {g:?}"));
        save_settings(cx, shell_settings).await;
        e.write(b"Clear-Host\r");
        wait(cx, 600).await;
    }
    // The find bar's matches: outlined as mine (the current one gold in the dark tone).
    e.write(b"Clear-Host; 'one findme two', 'three findme', 'findme four findme'\r");
    until(cx, 5000, || has_row(e, "findme four findme")).await;
    act(cx, ws, |w, win, cx| w.run(Action::Find, win, cx));
    if let Some(fi) = read(cx, ws, |w| w.find_input()).flatten() {
        commit(cx, &fi, "findme");
        let g = take(cx, "term-find").await;
        smoke::check(g.is_some(), "no find picture");
        key(cx, "escape", false);
        wait(cx, 100).await;
    } else {
        smoke::check(false, "the find bar did not open for the picture");
    }
    // The scrollbar (xterm.js 6's) with lines scrolled off, the pointer over the pane.
    e.write(b"1..200 | % { \"line $_\" }\r");
    until(cx, 5000, || has_row(e, "line 200")).await;
    let over = match first_pane.and_then(|id| read(cx, ws, |w| w.view(id)).flatten()) {
        Some(view) => view.read_with(cx, |v, _| v.cell_center(3, 10)),
        None => None,
    };
    if let Some(p) = over {
        input(cx, PlatformInput::MouseMove(MouseMoveEvent { position: p, pressed_button: None, modifiers: mods(false) }));
        let g = take(cx, "term-scrollbar").await;
        smoke::check(g.is_some(), "no scrollbar picture");
        input(cx, PlatformInput::MouseMove(MouseMoveEvent { position: point(px(-20.), px(-20.)), pressed_button: None, modifiers: mods(false) }));
    }
    e.write(b"Clear-Host\r");
    wait(cx, 1000).await;
    let dark = take(cx, "terminal-dark").await;
    smoke::check(dark.is_some_and(|(m, s)| m < 0.25 && s > 0.02), format!("dark terminal {dark:?}"));
    save_settings(cx, &format!("{shell_settings}\n[theme]\nmode = \"light\"\n")).await;
    let light = take(cx, "terminal-light").await;
    smoke::check(light.is_some_and(|(m, s)| m > 0.7 && s > 0.02), format!("light terminal {light:?}"));
    act(cx, ws, |w, win, cx| w.run(Action::Home, win, cx));
    let home = take(cx, "home-light").await;
    smoke::check(home.is_some_and(|(m, s)| m > 0.7 && s > 0.02), format!("light home {home:?}"));
    act(cx, ws, |w, win, cx| w.activate(Some(0), win, cx));
    save_settings(cx, shell_settings).await;
    // Glass over a picture (written here; the theme follows the file).
    let pic = nook::paths::data_dir().join("wallpaper.png");
    let img = image::RgbImage::from_fn(640, 360, |x, y| image::Rgb([(x * 255 / 640) as u8, (y * 255 / 360) as u8, 160]));
    if let Err(e) = img.save(&pic) {
        return smoke::check(false, format!("{}: {e}", pic.display()));
    }
    save_settings(cx, &format!("{shell_settings}\n[theme]\nmaterial = \"glass\"\nterminal_opacity = 0.75\nwallpaper = \"wallpaper.png\"\nwallpaper_dim = 30\n")).await;
    let shown = until(cx, 5000, || read(cx, ws, |w| w.wallpaper_state().1).unwrap_or(false)).await;
    smoke::check(shown, "the test picture did not load");
    let glass = take(cx, "glass-wallpaper").await;
    smoke::check(glass.is_some_and(|(_, s)| s > 0.05), format!("glass over a picture {glass:?}"));
    save_settings(cx, shell_settings).await;
    act(cx, ws, |w, win, cx| w.toggle_palette(true, win, cx));
    act(cx, ws, |w, _, cx| w.palette_type("ㅂㅎ", cx));
    let pal = take(cx, "palette").await;
    smoke::check(pal.is_some_and(|(_, s)| s > 0.02), format!("palette {pal:?}"));
    key(cx, "escape", false);
    act(cx, ws, |w, win, cx| w.toggle_theme_panel(win, cx));
    let panel = take(cx, "theme-panel").await;
    smoke::check(panel.is_some_and(|(_, s)| s > 0.02), format!("theme panel {panel:?}"));
    key(cx, "escape", false);
    act(cx, ws, |w, win, cx| w.open_settings(Some("terminal"), win, cx));
    smoke::check(read(cx, ws, |w| w.settings_state().1 == "terminal").unwrap_or(false), "settings did not open on 터미널");
    let set = take(cx, "settings-terminal").await;
    smoke::check(set.is_some_and(|(_, s)| s > 0.02), format!("settings {set:?}"));
    for sec in ["keys", "accounts", "workspaces", "orchestration", "look"] {
        act(cx, ws, |w, _, cx| w.settings_test(Some(sec), None, cx));
        let shot = take(cx, &format!("settings-{sec}")).await;
        smoke::check(shot.is_some_and(|(_, s)| s > 0.02), format!("settings {sec} {shot:?}"));
    }
    // The narrowest window: the choice rows (엔진, 아래 상태줄) go on to a second line inside the settings window.
    let wide = cx.update(|window, _| window.viewport_size()).unwrap();
    act(cx, ws, |_, win, _| win.resize(gpui::size(gpui::px(480.), gpui::px(620.))));
    for sec in ["general", "look", "terminal", "keys", "accounts", "workspaces", "orchestration"] {
        act(cx, ws, |w, _, cx| w.settings_test(Some(sec), None, cx));
        let shot = take(cx, &format!("narrow-{sec}")).await;
        smoke::check(shot.is_some_and(|(_, s)| s > 0.02), format!("narrow {sec} {shot:?}"));
    }
    act(cx, ws, |_, win, _| win.resize(wide));
    wait(cx, 300).await;
    key(cx, "escape", false);
    // The side chat and the pipeline panel on the right.
    act(cx, ws, |w, win, cx| w.chat_demo(win, cx));
    let chat = take(cx, "chat").await;
    smoke::check(chat.is_some_and(|(_, s)| s > 0.02), format!("chat {chat:?}"));
    // The pointer resting on the answer's link: its address.
    for dx in [0., 3.] {
        input(cx, PlatformInput::MouseMove(MouseMoveEvent { position: point(px(925. + dx), px(268.)), pressed_button: None, modifiers: mods(false) }));
        wait(cx, 150).await;
    }
    wait(cx, 900).await;
    let n = take(cx, "chat-link").await;
    smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("chat link {n:?}"));
    input(cx, PlatformInput::MouseMove(MouseMoveEvent { position: point(px(300.), px(400.)), pressed_button: None, modifiers: mods(false) }));
    act(cx, ws, |w, win, cx| w.toggle_pipeline(Some(true), win, cx));
    until(cx, 5000, || read(cx, ws, |w| w.pipe_state().rows.len()).unwrap_or(0) > 0).await;
    let list = take(cx, "pipeline-list").await;
    smoke::check(list.is_some_and(|(_, s)| s > 0.02), format!("pipeline list {list:?}"));
    act(cx, ws, |w, win, cx| w.pipe_view(Some("g".into()), win, cx));
    let room = take(cx, "pipeline-room").await;
    smoke::check(room.is_some_and(|(_, s)| s > 0.02), format!("pipeline room {room:?}"));
    // The same at the narrowest window (pictures to look at; the window stays narrow to the end).
    act(cx, ws, |_, win, _| win.resize(gpui::size(gpui::px(480.), gpui::px(620.))));
    let n = take(cx, "narrow-pipeline-room").await;
    smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("narrow pipeline room {n:?}"));
    act(cx, ws, |w, win, cx| w.toggle_pipeline(Some(false), win, cx));
    act(cx, ws, |w, win, cx| w.toggle_chat(Some(true), win, cx));
    let n = take(cx, "narrow-chat").await;
    smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("narrow chat {n:?}"));
    act(cx, ws, |w, win, cx| w.toggle_chat(Some(false), win, cx));
    act(cx, ws, |w, win, cx| w.toggle_palette(true, win, cx));
    act(cx, ws, |w, _, cx| w.palette_type("ㅂㅎ", cx));
    let n = take(cx, "narrow-palette").await;
    smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("narrow palette {n:?}"));
    key(cx, "escape", false);
    act(cx, ws, |w, win, cx| w.toggle_theme_panel(win, cx));
    let n = take(cx, "narrow-theme-panel").await;
    smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("narrow theme panel {n:?}"));
    key(cx, "escape", false);
    act(cx, ws, |w, win, cx| w.run(Action::Home, win, cx));
    let n = take(cx, "narrow-home").await;
    smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("narrow home {n:?}"));
    // Agents in their states (fake ones): a question and finished work in the background, work in front; the wide
    // sidebar, the tabs and home show them.
    act(cx, ws, |_, win, _| win.resize(wide));
    wait(cx, 300).await;
    if let (Some((claude, _)), Some((codex, _))) = (agent_tab(cx, ws, Kind::Claude, "? for shortcuts").await, agent_tab(cx, ws, Kind::Codex, "Ask Codex").await) {
        type_line(cx, ws, codex, "work-wait").await;
        let agy = agent_tab(cx, ws, Kind::Agy, "agy (fake)").await.map(|a| a.0);
        if let Some(agy) = agy {
            type_line(cx, ws, agy, "work-finish").await;
        }
        act(cx, ws, |w, win, cx| w.go_to_pane(claude, win, cx));
        until(cx, 12000, || agent_of(cx, ws, codex).is_some_and(|s| s.0 == AgentSt::Waiting) && agy.is_none_or(|a| agent_of(cx, ws, a).is_some_and(|s| s.0 == AgentSt::Finished))).await;
        type_line(cx, ws, claude, "work-long").await;
        wait(cx, 300).await;
        act(cx, ws, |w, win, cx| w.run(Action::ToggleSidebar, win, cx));
        let n = take(cx, "agents-sidebar").await;
        smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("agents sidebar {n:?}"));
        act(cx, ws, |w, win, cx| w.run(Action::Home, win, cx));
        let n = take(cx, "agents-home").await;
        smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("agents home {n:?}"));
        // The notices sit left of the side chat (its box and buttons stay usable) and above the status bar.
        act(cx, ws, |w, win, cx| w.toggle_chat(Some(true), win, cx));
        let n = take(cx, "agents-chat").await;
        smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("agents chat {n:?}"));
        // Narrow panes: the Claude tab split three ways, its heads (name, state, account, CPU and memory) in less room.
        act(cx, ws, |w, win, cx| w.toggle_chat(Some(false), win, cx));
        act(cx, ws, |w, win, cx| w.go_to_pane(claude, win, cx));
        for a in [Action::SplitRight, Action::SplitRight, Action::SplitDown] {
            act(cx, ws, |w, win, cx| w.run(a, win, cx));
            wait(cx, 400).await;
        }
        wait(cx, 1500).await;
        let n = take(cx, "agents-splits").await;
        smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("agents splits {n:?}"));
        act(cx, ws, |_, win, _| win.resize(gpui::size(gpui::px(480.), gpui::px(620.))));
        let n = take(cx, "narrow-splits").await;
        smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("narrow splits {n:?}"));
        // The window's close question there, then the menus and the question at full size.
        act(cx, ws, |w, win, cx| _ = w.should_close(win, cx));
        let n = take(cx, "narrow-modal").await;
        smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("narrow modal {n:?}"));
        act(cx, ws, |_, win, _| win.resize(wide));
        let n = take(cx, "modal-close").await;
        smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("close question {n:?}"));
        key(cx, "escape", false);
        act(cx, ws, |w, win, cx| w.pane_menu(claude, point(px(520.), px(200.)), win, cx));
        let n = take(cx, "menu-pane").await;
        smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("pane menu {n:?}"));
        key(cx, "escape", false);
        act(cx, ws, |w, _, cx| w.account_menu(None, point(px(40.), px(680.)), cx));
        let n = take(cx, "menu-account").await;
        smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("account menu {n:?}"));
        key(cx, "escape", false);
        // The same in the light theme: the panes with notices, the side chat, the settings window.
        save_settings(cx, &format!("{shell_settings}\n[theme]\nmode = \"light\"\n")).await;
        let n = take(cx, "light-agents").await;
        smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("light agents {n:?}"));
        act(cx, ws, |w, win, cx| w.toggle_chat(Some(true), win, cx));
        let n = take(cx, "light-chat").await;
        smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("light chat {n:?}"));
        act(cx, ws, |w, win, cx| w.toggle_pipeline(Some(true), win, cx));
        act(cx, ws, |w, win, cx| w.pipe_view(Some("g".into()), win, cx));
        let n = take(cx, "light-pipeline").await;
        smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("light pipeline {n:?}"));
        act(cx, ws, |w, win, cx| w.toggle_pipeline(Some(false), win, cx));
        act(cx, ws, |w, win, cx| w.open_settings(Some("orchestration"), win, cx));
        let n = take(cx, "light-settings").await;
        smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("light settings {n:?}"));
        key(cx, "escape", false);
        act(cx, ws, |w, win, cx| w.toggle_palette(true, win, cx));
        act(cx, ws, |w, _, cx| w.palette_type("ㅂㅎ", cx));
        let n = take(cx, "light-palette").await;
        smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("light palette {n:?}"));
        key(cx, "escape", false);
        // Usage chips with numbers (fake readings) and the status bar's usage; then a strip full of tabs: one merged
        // chip and its list, the "▾ N" list.
        save_settings(cx, shell_settings).await;
        let n = take(cx, "chips-usage").await;
        smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("chips usage {n:?}"));
        for _ in 0..12 {
            if act(cx, ws, |w, win, cx| w.new_tab(win, cx)).flatten().is_none() {
                break;
            }
            wait(cx, 120).await;
        }
        wait(cx, 600).await;
        let n = take(cx, "tabs-many").await;
        smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("tabs many {n:?}"));
        // The pointer over a squeezed tab: its ✕ over the end of its name.
        let first = read(cx, ws, |w| w.tab_titles().iter().find_map(|t| w.tab_box(t.0))).flatten();
        if let Some(b) = first {
            // Two moves (the hint is scheduled once the tab shows as hovered), then its whole title.
            for dx in [0., 2.] {
                input(cx, PlatformInput::MouseMove(MouseMoveEvent { position: b.center() + point(px(dx), px(0.)), pressed_button: None, modifiers: mods(false) }));
                wait(cx, 150).await;
            }
            wait(cx, 900).await;
            let n = take(cx, "tabs-hover").await;
            smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("tabs hover {n:?}"));
        }
        if let Some(b) = read(cx, ws, |w| w.strip_stage().1).flatten() {
            click(cx, b.center(), MouseButton::Left, 1, false);
            let n = take(cx, "chips-list").await;
            smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("chips list {n:?}"));
            key(cx, "escape", false);
        }
        act(cx, ws, |w, win, cx| w.tabs_menu(win, cx));
        let n = take(cx, "tabs-more").await;
        smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("tabs more {n:?}"));
        key(cx, "escape", false);
        // A second workspace (a test folder on D, regress.ps1's): the wide sidebar with both, then the narrow rail.
        let pick = nook::paths::env("NOOK_SMOKE_BRANCH_ROOT").map(|r| std::path::PathBuf::from(r).join("shots-ws"));
        if let Some(pick) = pick.filter(|p| std::fs::create_dir_all(p).is_ok()) {
            act(cx, ws, |w, win, cx| w.add_folder(&pick.to_string_lossy(), win, cx));
            wait(cx, 300).await;
            let n = take(cx, "workspaces-two").await;
            smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("two workspaces {n:?}"));
            act(cx, ws, |w, win, cx| w.run(Action::ToggleSidebar, win, cx));
            let n = take(cx, "workspaces-rail").await;
            smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("workspaces rail {n:?}"));
            let _ = std::fs::remove_dir(&pick);
        }
        // Notices for settings that cannot be used: several problems at once, then a file that does not parse.
        save_settings(cx, &format!("{shell_settings}bogus = 1\nfont_size = 99\n\n[keys]\nnew-tab = \"Ctrl+C\"\nfind = \"Enter\"\ncopy = \"Ctrl+Shift+W\"\n")).await;
        let n = take(cx, "notice-settings").await;
        smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("settings notice {n:?}"));
        save_settings(cx, "[terminal\nfont_size = = 3\n").await;
        let n = take(cx, "notice-broken").await;
        smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("broken settings notice {n:?}"));
        // Its notice says why the file was not used, not the kept keys' problems again.
        let last = read(cx, ws, |w| w.overlay_state().2.last().cloned()).flatten().unwrap_or_default();
        smoke::check(last.contains("설정 파일을 읽지 못해") && !last.contains("키:"), format!("broken file notice: {last}"));
        // A look in daily use: dark glass with no picture (the glow), see-through chrome and terminals; the panes, the
        // wide sidebar with agents, the side chat, the settings window and home.
        let daily = format!("{shell_settings}\n[theme]\nmode = \"dark\"\ncolor = \"blue\"\nmaterial = \"glass\"\nchrome_opacity = 0.55\nterminal_opacity = 0.75\nwallpaper = \"\"\n");
        save_settings(cx, &daily).await;
        act(cx, ws, |w, win, cx| w.run(Action::ToggleSidebar, win, cx));
        act(cx, ws, |w, win, cx| w.go_to_pane(claude, win, cx));
        let n = take(cx, "daily-panes").await;
        smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("daily panes {n:?}"));
        act(cx, ws, |w, win, cx| w.toggle_chat(Some(true), win, cx));
        let n = take(cx, "daily-chat").await;
        smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("daily chat {n:?}"));
        act(cx, ws, |w, win, cx| w.toggle_chat(Some(false), win, cx));
        act(cx, ws, |w, win, cx| w.open_settings(Some("general"), win, cx));
        let n = take(cx, "daily-settings").await;
        smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("daily settings {n:?}"));
        key(cx, "escape", false);
        act(cx, ws, |w, win, cx| w.run(Action::Home, win, cx));
        let n = take(cx, "daily-home").await;
        smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("daily home {n:?}"));
        act(cx, ws, |w, win, cx| w.go_to_pane(claude, win, cx));
        act(cx, ws, |w, win, cx| w.toggle_theme_panel(win, cx));
        let n = take(cx, "daily-theme").await;
        smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("daily theme {n:?}"));
        key(cx, "escape", false);
        act(cx, ws, |w, win, cx| w.toggle_palette(true, win, cx));
        act(cx, ws, |w, _, cx| w.palette_type("ㅂㅎ", cx));
        let n = take(cx, "daily-palette").await;
        smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("daily palette {n:?}"));
        key(cx, "escape", false);
        act(cx, ws, |w, win, cx| w.pane_menu(claude, point(px(520.), px(200.)), win, cx));
        let n = take(cx, "daily-menu").await;
        smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("daily menu {n:?}"));
        key(cx, "escape", false);
        // A long title (as Claude Code names a session): the tab, the sidebar row, the pane head and home cut it.
        if let Some(first) = first_pane {
            act(cx, ws, |w, win, cx| w.go_to_pane(first, win, cx));
            type_line(cx, ws, first, "$Host.UI.RawUI.WindowTitle = '로그인 흐름의 토큰 갱신 버그 고치고 테스트 추가하기 (auth/session.rs, refresh_token)'").await;
            wait(cx, 800).await;
            let n = take(cx, "long-title").await;
            smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("long title {n:?}"));
            act(cx, ws, |w, win, cx| w.run(Action::Home, win, cx));
            let n = take(cx, "long-title-home").await;
            smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("long title home {n:?}"));
        }
        // Long words in the side chat (a path, an address, a code line), and a workspace with a long folder name.
        act(cx, ws, |w, win, cx| w.chat_demo_long(win, cx));
        let n = take(cx, "long-chat").await;
        smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("long chat {n:?}"));
        act(cx, ws, |w, win, cx| w.toggle_chat(Some(false), win, cx));
        let long = nook::paths::env("NOOK_SMOKE_BRANCH_ROOT").map(|r| std::path::PathBuf::from(r).join("고객사-대시보드-리뉴얼-2026-하반기-프론트엔드-작업"));
        if let Some(long) = long.filter(|p| std::fs::create_dir_all(p).is_ok()) {
            act(cx, ws, |w, win, cx| w.add_folder(&long.to_string_lossy(), win, cx));
            wait(cx, 600).await;
            let n = take(cx, "long-workspace").await;
            smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("long workspace {n:?}"));
            act(cx, ws, |w, win, cx| w.run(Action::Home, win, cx));
            let n = take(cx, "long-workspace-home").await;
            smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("long workspace home {n:?}"));
            act(cx, ws, |w, win, cx| w.open_settings(Some("workspaces"), win, cx));
            let n = take(cx, "long-workspace-settings").await;
            smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("long workspace settings {n:?}"));
            key(cx, "escape", false);
            act(cx, ws, |w, win, cx| w.toggle_pipeline(Some(true), win, cx));
            act(cx, ws, |w, win, cx| w.pipe_view(None, win, cx));
            let n = take(cx, "daily-pipeline-list").await;
            smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("daily pipeline list {n:?}"));
            act(cx, ws, |w, win, cx| w.toggle_pipeline(Some(false), win, cx));
            // A question with a box (the workspace's name), its long name in it.
            let id = read(cx, ws, |w| w.spaces_state().1).unwrap_or_default();
            act(cx, ws, |w, win, cx| w.ask_rename_ws(&id, win, cx));
            let n = take(cx, "daily-prompt").await;
            smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("daily prompt {n:?}"));
            key(cx, "escape", false);
            // The pointer resting on the Claude usage chip (its card, after gpui's hover wait).
            // Two moves, as a hand makes: gpui schedules the card on a move once the chip shows as hovered.
            for x in [720., 723.] {
                input(cx, PlatformInput::MouseMove(MouseMoveEvent { position: point(px(x), px(19.)), pressed_button: None, modifiers: mods(false) }));
                wait(cx, 150).await;
            }
            wait(cx, 1000).await;
            let n = take(cx, "chip-card").await;
            smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("chip card {n:?}"));
            // Back in the first workspace: Codex ended with an error (종료됨, its tab in italics), then the narrow rail
            // with the agents' state marks.
            let first_ws = read(cx, ws, |w| w.spaces_state().0.first().map(|s| s.id.clone())).flatten();
            if let Some(id) = first_ws {
                act(cx, ws, |w, win, cx| w.switch_ws(&id, win, cx));
                act(cx, ws, |w, win, cx| w.go_to_pane(codex, win, cx));
                type_line(cx, ws, codex, "").await;
                wait(cx, 600).await;
                type_line(cx, ws, codex, "exit 1").await;
                until(cx, 8000, || agent_of(cx, ws, codex).is_some_and(|s| s.0 == AgentSt::Ended)).await;
                let n = take(cx, "agents-ended").await;
                smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("agents ended {n:?}"));
                act(cx, ws, |w, win, cx| w.run(Action::ToggleSidebar, win, cx));
                let n = take(cx, "agents-rail").await;
                smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("agents rail {n:?}"));
                // A button's hint under a resting pointer (the pane's ✕: 칸 닫기).
                let head_x = read(cx, ws, |w| w.focused().and_then(|id| w.card_box(id))).flatten();
                if let Some(b) = head_x {
                    let at = |dx: f32| point(b.origin.x + b.size.width - px(18. + dx), b.origin.y + px(20.));
                    for dx in [0., 2.] {
                        input(cx, PlatformInput::MouseMove(MouseMoveEvent { position: at(dx), pressed_button: None, modifiers: mods(false) }));
                        wait(cx, 150).await;
                    }
                    wait(cx, 1000).await;
                    let n = take(cx, "hint").await;
                    smoke::check(n.is_some_and(|(_, s)| s > 0.02), format!("hint {n:?}"));
                }
            }
        }
    } else {
        smoke::check(false, "no fake agent tabs");
    }
    // Each overlay changed what was under it (the dark terminal), each settings section the one before; and where the
    // settings window sits (the middle of the window) every section differs from the bare terminal.
    let mut diffs = Vec::new();
    for (a, b) in [("chat", "terminal-dark"), ("pipeline-list", "chat"), ("pipeline-room", "pipeline-list"), ("palette", "terminal-dark"), ("theme-panel", "terminal-dark"), ("settings-terminal", "terminal-dark"), ("settings-keys", "settings-terminal"), ("settings-accounts", "settings-keys"), ("settings-workspaces", "settings-accounts"), ("settings-orchestration", "settings-workspaces"), ("settings-look", "settings-orchestration")] {
        let d = differ(&frames, a, b);
        diffs.push(format!("{a}:{d:.3}"));
        smoke::check(d > 0.005, format!("{a} looks like {b} ({:.2} % of pixels differ)", d * 100.));
    }
    let (w, h) = (size.0 as usize, size.1 as usize);
    let middle = |frames: &[(String, Vec<f32>)], a: &str| -> f32 {
        let get = |n: &str| frames.iter().find(|f| f.0 == n).map(|f| &f.1);
        let (Some(x), Some(y)) = (get(a), get("terminal-dark")) else { return 0. };
        let (mut moved, mut all) = (0usize, 0usize);
        for row in h / 4..h * 3 / 4 {
            for col in w / 4..w * 3 / 4 {
                let i = row * w + col;
                if let (Some(p), Some(q)) = (x.get(i), y.get(i)) {
                    all += 1;
                    moved += usize::from((p - q).abs() > 0.02);
                }
            }
        }
        moved as f32 / all.max(1) as f32
    };
    for sec in ["terminal", "keys", "accounts", "workspaces", "orchestration", "look"] {
        let name = format!("settings-{sec}");
        let m = middle(&frames, &name);
        diffs.push(format!("{name}@middle:{m:.2}"));
        smoke::check(m > 0.3, format!("{name}: the middle of the window looks like the bare terminal ({:.0} % changed)", m * 100.));
    }
    smoke::set("diffs", diffs.join(" "));
    smoke::set("shots", results.join(" "));
}
