//! The window, the webview inside it, and the shells behind each pane. Everything here runs on the UI thread;
//! PTY threads only send wake-ups through the event loop proxy.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::json;
use tao::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::run_return::EventLoopExtRunReturn;
use tao::platform::windows::{WindowBuilderExtWindows, WindowExtWindows};
use tao::window::{Icon, ResizeDirection, Window, WindowBuilder};
use windows_sys::Win32::Foundation::HWND;
use wry::http::{Response, header::CONTENT_TYPE};
use wry::{DragDropEvent, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows};

use crate::accounts::{self, Account, Selected, Vendor};
use crate::geometry::{self, Placement};
use crate::ipc::{self, In, WinOp};
use crate::pty::{self, Pty, PtyEvent, SpawnSpec};
use crate::{assets, clipboard, config, icon, paths, shell, usage};

#[derive(Debug)]
pub enum UserEvent {
    Ipc(String),
    Pty(u32, PtyEvent),
    /// settings.toml was saved.
    ConfigChanged,
    /// Files dropped on the window, at a client pixel position.
    Drop(Vec<PathBuf>, (i32, i32)),
    /// Fresh usage numbers from Headroom.
    Usage(serde_json::Value),
    /// Changed per-pane CPU and memory (a ready message for the page).
    PaneStats(String),
    /// The page has not said it is ready in time.
    Reveal,
    /// GPT usage-limit resets per Codex account (and fresh 5-hour/weekly numbers).
    Resets(serde_json::Value),
    /// A reset was used (or could not be).
    ResetUsed(serde_json::Value),
    /// Panes whose folder is now on another branch.
    Branches(Vec<(u32, Option<String>)>),
    /// A line from the side chat's program, or its end.
    Chat(crate::chat::Out),
    /// A random picture was fetched to the file (with its source page), or could not be. The number is the
    /// picture generation it was asked in.
    RandomWallpaper(u64, Result<(PathBuf, String), String>),
    /// A ready message from the pipeline panel's reader.
    Pipeline(String),
    /// Enter for pane `id`, a moment after a room's message was pasted into it.
    PipelineEnter(u32),
}

#[derive(Default)]
pub struct Options {
    /// Run a built-in test scenario in the page (`drift`) and exit with its result.
    pub smoke: Option<String>,
    pub smoke_out: Option<PathBuf>,
    pub smoke_timeout: Option<Duration>,
}

const BG: (u8, u8, u8, u8) = (0x10, 0x14, 0x18, 0xff);

/// Where a random picture lands before it is checked and copied like a picked one.
const RANDOM_DL: &str = "wallpaper.dl";
const BG_LIGHT: (u8, u8, u8, u8) = (0xf4, 0xf6, 0xfa, 0xff);

/// The window colour before the page draws: the theme's background, so a light theme does not flash dark.
fn initial_bg(theme: &config::Theme) -> (u8, u8, u8, u8) {
    let light = match theme.mode.as_str() {
        "light" => true,
        "system" => windows_uses_light_theme(),
        _ => false,
    };
    if light { BG_LIGHT } else { BG }
}

/// Windows' "app mode" setting (Settings > Personalization > Colors).
fn windows_uses_light_theme() -> bool {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    let key: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0".encode_utf16().collect();
    let name: Vec<u16> = "AppsUseLightTheme\0".encode_utf16().collect();
    let mut value: u32 = 0;
    let mut size = 4u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut value as *mut u32).cast(),
            &mut size,
        )
    };
    r == 0 && value == 1
}

struct App {
    window: Window,
    webview: WebView,
    proxy: EventLoopProxy<UserEvent>,
    ptys: HashMap<u32, Pty>,
    shell: shell::Shell,
    /// PowerShell run at the start of each tab before accounts::SHELL_SETUP (test runs: no history file).
    shell_setup: String,
    /// Last restored (not maximized, not minimized) placement, saved on exit.
    normal: Option<Placement>,
    start_maximized: bool,
    shown: bool,
    smoke_out: Option<PathBuf>,
    smoke: bool,
    /// This run's id (MINE_RUN in every pane): `jev.py start` records it with MINE_PANE, so a room is only typed into
    /// a pane of the run it was started in (pane ids start again at 1 every run).
    run_id: String,
    /// The last files dropped on the window: the only paths the pipeline panel may take as pictures.
    recent_drops: Vec<PathBuf>,
    /// Panes a room's message was pasted into whose Enter has not been typed yet.
    enter_pending: std::collections::HashSet<u32>,
    started: Instant,
    config: config::Config,
    /// When the page was last asked whether the window may close; a second request soon after closes anyway
    /// (so a stuck page can never keep the window open).
    close_asked: Option<Instant>,
    /// Shared with the usage thread, which reads Headroom for these accounts.
    accounts: Arc<Mutex<Vec<Account>>>,
    selected: Selected,
    account_warnings: Vec<String>,
    /// API-key variables in nook's environment that make the tools ignore folder logins (names only).
    overriding: Vec<String>,
    /// Reads each pane folder's branch again while nook is in front.
    branches: crate::git::Watcher,
    /// The side chat's program, when a chat is open.
    chats: crate::chat::Chats,
    /// Reads the dev pipeline's events while the pipeline panel is open.
    pipeline: crate::pipeline::Pipeline,
    /// False while minimized: the usage thread skips its runs.
    visible: Arc<AtomicBool>,
    /// settings.toml's (modified, length) right after nook wrote it, so the watcher's echo is not a change.
    own_write: Option<(Option<std::time::SystemTime>, u64)>,
    /// When the taskbar button last flashed (rate limit).
    last_attention: Option<Instant>,
    /// Samples the visible panes' CPU and memory while nook is focused.
    procmon: crate::procmon::Monitor,
    /// The panes on screen, as the page last said.
    visible_panes: Vec<u32>,
    /// Asks the resets thread for a read now (None when it does not run).
    resets_wake: Option<std::sync::mpsc::Sender<()>>,
    /// A reset is being used: a second click waits for it.
    resetting: Arc<AtomicBool>,
    /// A random picture is being fetched: a second click waits for it.
    wallpaper_fetching: bool,
    /// Counts pictures put in or cleared; a random picture asked for before the latest change is dropped.
    wallpaper_gen: u64,
}

pub fn run(opts: Options) -> ! {
    let mut event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let window = WindowBuilder::new()
        .with_title("mine")
        .with_decorations(false)
        .with_undecorated_shadow(true)
        .with_visible(false)
        .with_min_inner_size(LogicalSize::new(480.0, 300.0))
        .with_inner_size(LogicalSize::new(1100.0, 700.0))
        .with_window_icon(Icon::from_rgba(icon::rgba(32), 32, 32).ok())
        .with_taskbar_icon(Icon::from_rgba(icon::rgba(64), 64, 64).ok())
        .build(&event_loop)
        .expect("create the window");
    crate::instance::mark(window.hwnd() as HWND);

    let areas: Vec<geometry::Area> = window
        .available_monitors()
        .map(|m| {
            let (p, s) = (m.position(), m.size());
            (p.x, p.y, p.x + s.width as i32, p.y + s.height as i32)
        })
        .collect();
    let saved = geometry::load(&paths::window_state_file());
    let mut start_maximized = false;
    if let Some(p) = saved.and_then(|p| geometry::usable(p, &areas, (400, 250))) {
        window.set_outer_position(PhysicalPosition::new(p.x, p.y));
        window.set_inner_size(PhysicalSize::new(p.width, p.height));
        start_maximized = p.maximized;
    }

    let settings = config::load(&config::path(), None);
    let mut account_warnings = Vec::new();
    let account_list = accounts::list().unwrap_or_else(|e| {
        account_warnings.push(format!("계정 목록을 못 읽었습니다: {e}"));
        accounts::parse(None).unwrap_or_default()
    });
    let selected = accounts::load_selected();
    let overriding = accounts::overriding_keys(std::env::vars());
    if !overriding.is_empty() {
        account_warnings.push(format!("{}가 있어 계정 폴더 로그인 대신 그 키가 쓰입니다", overriding.join(", ")));
    }
    let init = format!(
        "window.__NOOK = {};",
        json!({
            "build": windows_build(),
            "smoke": opts.smoke,
            "conptySideloaded": pty::conpty::api().sideloaded,
            "conptyVersion": pty::conpty::version(),
            "hasPretendard": assets::has_pretendard(),
            "opencodeAvatar": assets::has_opencode_avatar(),
            "startDir": start_dir(&settings.config).map(|p| p.to_string_lossy().into_owned()),
            // Whether OpenCode Go's usage can be asked (the key itself never goes to the page).
            "opencodeKey": usage::opencode_key().is_some(),
            // Smoke runs leave the user's saved workspaces alone unless a scenario asks for them.
            "workspaces": if keep_workspaces(opts.smoke.is_some()) { crate::workspaces::load(&crate::workspaces::path()) } else { None },
            "smokeWorkspaces": opts.smoke.is_some() && keep_workspaces(true),
            "smokeWallpaper": opts.smoke.is_some() && paths::env("NOOK_SMOKE_WALLPAPER").is_some(),
            "smokeRandomWallpaper": opts.smoke.is_some() && paths::env("NOOK_SMOKE_RANDOM_WALLPAPER").is_some(),
            "smokePick": opts
                .smoke
                .as_ref()
                .and_then(|_| paths::env("NOOK_SMOKE_PICK"))
                .map(|p| crate::workspaces::normalize(std::path::Path::new(&p)).to_string_lossy().into_owned()),
            "config": settings.config,
            "warnings": settings.warnings,
        })
    ) + &format!(
        "window.__NOOK_ACCOUNTS = {};",
        ipc::accounts(&account_list, &selected, &account_warnings, &overriding)
    );
    // WebView2 refuses a data folder whose browser process belongs to another nook on another desktop or session,
    // or is still closing after the last run ("in use", 0x800700AA): wait a moment, then use a spare folder for
    // this run (the page keeps nothing in it) instead of failing.
    let build = |context: &mut WebContext| {
        let ipc_proxy = proxy.clone();
        let drop_proxy = proxy.clone();
        WebViewBuilder::new_with_web_context(context)
            .with_custom_protocol("nook".into(), |_id, req| {
                let path = req.uri().path().to_string();
                match assets::get(&path) {
                    Some(body) => Response::builder()
                        .header(CONTENT_TYPE, assets::content_type(&path))
                        // A room's picture never changes under its name: kept, so a redraw does not load it again.
                        .header("Cache-Control", if path.starts_with("/pipeline-images/") { "private, max-age=31536000, immutable" } else { "no-store" })
                        .body(body)
                        .unwrap(),
                    None => Response::builder().status(404).body(Cow::Borrowed(&b"not found"[..])).unwrap(),
                }
            })
            .with_ipc_handler(move |req| {
                let _ = ipc_proxy.send_event(UserEvent::Ipc(req.into_body()));
            })
            .with_drag_drop_handler(move |e| {
                if let DragDropEvent::Drop { paths, position } = e {
                    let _ = drop_proxy.send_event(UserEvent::Drop(paths, position));
                }
                // Never let the webview navigate to a dropped file.
                true
            })
            .with_initialization_script(init.clone())
            .with_url("nook://localhost/index.html")
            .with_https_scheme(true)
            .with_background_color(initial_bg(&settings.config.theme))
            .with_browser_accelerator_keys(false)
            .with_default_context_menus(false)
            .with_hotkeys_zoom(false)
            .with_devtools(cfg!(feature = "devtools"))
            .with_focused(true)
            .build(&window)
    };
    let busy = |e: &wry::Error| format!("{e:?}").contains("0x800700AA");
    let (mut tries, mut spare) = (0, 0);
    let (webview, context) = loop {
        let dir = match spare {
            0 => paths::webview_dir(),
            n => paths::data_dir().join(format!("webview-{n}")),
        };
        let mut context = WebContext::new(Some(dir));
        match build(&mut context) {
            Ok(w) => break (w, context),
            Err(e) if busy(&e) && spare == 0 && tries < 8 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(250));
            }
            Err(e) if busy(&e) && spare < 3 => {
                spare += 1;
                log(&format!("webview data folder busy: trying webview-{spare}"));
            }
            Err(e) => panic!("create the webview: {e:?}"),
        }
    };
    // Waited for on exit, so a restart (or the next test run) finds the folder free.
    let browser = BrowserProcess::of(&webview);

    let shell = shell::default_shell();
    // Run at the start of each PowerShell tab, before accounts::SHELL_SETUP (test runs only).
    let mut shell_setup = String::new();
    if opts.smoke.is_some() && shell::is_powershell(&shell.program) {
        // Test runs type commands; keep them out of the user's PSReadLine history file.
        let mut setup = String::from("Set-PSReadLineOption -HistorySaveStyle SaveNothing");
        if opts.smoke.as_deref() == Some("drift-osc133") {
            // Control run: wrap the prompt in OSC 133 marks the way Aynx's shell integration does, to see whether
            // that alone makes the input line drift on this console host.
            setup.push_str(
                "; $__o = $function:prompt; function global:prompt { \"$([char]27)]133;A$([char]7)\" + (& $__o) + \"$([char]27)]133;B$([char]7)\" }",
            );
        }
        // Control run with another terminal's whole shell-integration script (dot-sourced), e.g. Aynx's.
        if let Some(script) = paths::env("NOOK_SMOKE_SETUP") {
            setup.push_str(&format!("; . '{}'", script.to_string_lossy().replace('\'', "''")));
        }
        shell_setup = setup;
    }
    let proxy_for_procmon = proxy.clone();
    let proxy_for_branches = proxy.clone();
    let mut app = App {
        normal: placement_of(&window),
        window,
        webview,
        proxy,
        ptys: HashMap::new(),
        shell,
        shell_setup,
        start_maximized,
        shown: false,
        smoke_out: opts.smoke_out,
        smoke: opts.smoke.is_some(),
        run_id: format!("{}-{}", std::process::id(), now_ms()),
        recent_drops: Vec::new(),
        enter_pending: Default::default(),
        started: Instant::now(),
        config: settings.config,
        close_asked: None,
        accounts: Arc::new(Mutex::new(account_list)),
        selected,
        account_warnings,
        overriding,
        chats: crate::chat::Chats::default(),
        pipeline: crate::pipeline::Pipeline::new(),
        branches: crate::git::Watcher::start(move |list| {
            proxy_for_branches.send_event(UserEvent::Branches(list)).is_ok()
        }),
        visible: Arc::new(AtomicBool::new(true)),
        procmon: {
            let proxy = proxy_for_procmon;
            crate::procmon::Monitor::start(move |list| {
                proxy.send_event(UserEvent::PaneStats(ipc::pane_stats(&list))).is_ok()
            })
        },
        visible_panes: Vec::new(),
        own_write: None,
        last_attention: None,
        resets_wake: None,
        resetting: Arc::new(AtomicBool::new(false)),
        wallpaper_fetching: false,
        wallpaper_gen: 0,
    };
    if opts.smoke.is_none() || paths::env("NOOK_SMOKE_USAGE").is_some() {
        start_usage_thread(app.proxy.clone(), Arc::clone(&app.accounts), Arc::clone(&app.visible));
    }
    if opts.smoke.is_none() || paths::env("NOOK_SMOKE_RESETS").is_some() {
        app.resets_wake =
            Some(start_resets_thread(app.proxy.clone(), Arc::clone(&app.accounts), Arc::clone(&app.visible)));
    }
    let watch_proxy = app.proxy.clone();
    config::watch(config::path(), move || {
        let _ = watch_proxy.send_event(UserEvent::ConfigChanged);
    });
    // A page that never gets ready would leave a hidden nook holding the data folder's lock, and every later start
    // would quietly give up: show the window anyway, so it can be seen and closed.
    let reveal_proxy = app.proxy.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(10));
        let _ = reveal_proxy.send_event(UserEvent::Reveal);
    });
    let deadline = opts.smoke.as_ref().map(|_| Instant::now() + opts.smoke_timeout.unwrap_or(Duration::from_secs(90)));
    // Keep the context alive as long as the webview.
    let _context = context;

    let code = event_loop.run_return(move |event, _, control_flow| {
        let _ = &_context;
        if *control_flow != ControlFlow::Exit {
            *control_flow = deadline.map_or(ControlFlow::Wait, ControlFlow::WaitUntil);
        }
        match event {
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) => {
                app.finish_smoke(false, json!("timeout"));
                app.quit(control_flow);
            }
            Event::UserEvent(UserEvent::Ipc(s)) => app.on_ipc(&s, control_flow),
            Event::UserEvent(UserEvent::Pty(id, ev)) => app.on_pty(id, ev, control_flow),
            Event::UserEvent(UserEvent::ConfigChanged) => app.reload_config(),
            Event::UserEvent(UserEvent::Drop(paths, (x, y))) => {
                app.post(&ipc::dropped(&paths, x, y));
                app.recent_drops = paths;
            }
            Event::UserEvent(UserEvent::Usage(list)) => app.post(&ipc::usage(&list)),
            Event::UserEvent(UserEvent::PaneStats(msg)) => app.post(&msg),
            Event::UserEvent(UserEvent::Reveal) if !app.shown => {
                log("page not ready after 10 s: showing the window anyway");
                app.show();
            }
            Event::UserEvent(UserEvent::Reveal) => {}
            Event::UserEvent(UserEvent::Resets(list)) => app.post(&ipc::resets(&list)),
            Event::UserEvent(UserEvent::Chat(o)) => match o {
                crate::chat::Out::Line(epoch, line) => app.post(&ipc::chat_line(epoch, &line)),
                crate::chat::Out::Exit(epoch, why) => {
                    app.chats.ended(epoch);
                    app.post(&ipc::chat_exit(epoch, &why));
                }
            },
            Event::UserEvent(UserEvent::Branches(list)) => {
                for (id, b) in list {
                    app.post(&ipc::pane_branch(id, b.as_deref()));
                }
            }
            Event::UserEvent(UserEvent::RandomWallpaper(generation, got)) => app.random_wallpaper_done(generation, got),
            Event::UserEvent(UserEvent::Pipeline(m)) => app.post(&m),
            Event::UserEvent(UserEvent::PipelineEnter(id)) => {
                app.enter_pending.remove(&id);
                if let Some(p) = app.ptys.get(&id)
                    && !p.write(b"\r".to_vec())
                {
                    app.post(&ipc::notice("단톡방 메시지를 넣었지만 Enter를 못 쳤어요. 그 탭에서 Enter를 눌러 주세요", "warn"));
                }
            }
            Event::UserEvent(UserEvent::ResetUsed(v)) => {
                app.resetting.store(false, Ordering::Release);
                app.post(&ipc::reset_used(&v));
            }
            Event::WindowEvent { event, .. } => match event {
                WindowEvent::CloseRequested => app.close_requested(control_flow),
                WindowEvent::Resized(_) | WindowEvent::Moved(_) => app.on_geometry(),
                WindowEvent::Focused(focused) => {
                    if focused {
                        // No webview.focus() here: wry already moves focus into the page on the window's
                        // WM_SETFOCUS, and a second move makes the page lose and regain focus right away, which
                        // was seen (12/09) with the Korean IME dropping its composition and coming back without one.
                        app.reload_accounts();
                    }
                    // Smoke runs sit on a desktop that never gets input focus: the page treats them as focused.
                    // Coming to the front reads every pane's branch at once, then every few seconds while in front.
                    app.set_active((focused || app.smoke) && !app.window.is_minimized());
                    app.post(&ipc::window_state(app.window.is_maximized(), focused || app.smoke));
                }
                _ => {}
            },
            _ => {}
        }
    });
    // The loop has dropped the window and the webview; WebView2's browser process now closes by itself.
    // Not for long: another nook on this desktop may share the same browser process, which then stays.
    browser.wait(Duration::from_secs(3));
    std::process::exit(code)
}

/// This window's WebView2 browser process, held open so its exit can be waited for (a nook started again right
/// away, or the next test run, then finds the data folder free).
struct BrowserProcess(Option<windows_sys::Win32::Foundation::HANDLE>);

impl BrowserProcess {
    fn of(webview: &WebView) -> Self {
        use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE};
        let mut pid = 0u32;
        let found = unsafe { webview.webview().BrowserProcessId(&mut pid) }.is_ok() && pid != 0;
        let h = if found { unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) } } else { std::ptr::null_mut() };
        Self((!h.is_null()).then_some(h))
    }

    fn wait(self, limit: Duration) {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::WaitForSingleObject;
        if let Some(h) = self.0 {
            let started = Instant::now();
            let r = unsafe { WaitForSingleObject(h, limit.as_millis() as u32) };
            unsafe { CloseHandle(h) };
            log(&format!(
                "webview closed after {} ms{}",
                started.elapsed().as_millis(),
                if r == 0 { "" } else { " (gave up)" }
            ));
        }
    }
}

impl App {
    fn hwnd(&self) -> HWND {
        self.window.hwnd() as HWND
    }

    fn post(&self, msg: &str) {
        post_to(&self.webview.webview(), msg);
    }

    /// Smoke runs only: a PNG of the page next to the smoke result, then `shot-done` to the page.
    fn shot(&self, name: &str) {
        use std::os::windows::ffi::OsStrExt;
        use webview2_com::CapturePreviewCompletedHandler;
        use webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG;
        use windows_core::Interface;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
        use windows_sys::Win32::UI::Shell::SHCreateStreamOnFileEx;

        let wv = self.webview.webview();
        let done = |wv: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2, ok: bool| {
            post_to(wv, &json!({"t": "shot-done", "ok": ok}).to_string())
        };
        let Some(out) = self.smoke_out.as_ref().filter(|_| self.smoke) else {
            return done(&wv, false);
        };
        let clean: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(40).collect();
        let stem = out.file_stem().and_then(|s| s.to_str()).unwrap_or("smoke");
        let path = out.with_file_name(format!("{stem}-{clean}.png"));
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let mut raw = std::ptr::null_mut();
        // STGM_CREATE | STGM_WRITE
        let hr = unsafe {
            SHCreateStreamOnFileEx(
                wide.as_ptr(),
                0x1000 | 0x1,
                FILE_ATTRIBUTE_NORMAL,
                1,
                std::ptr::null_mut(),
                &mut raw,
            )
        };
        if hr < 0 || raw.is_null() {
            return done(&wv, false);
        }
        let stream = unsafe { windows::Win32::System::Com::IStream::from_raw(raw) };
        let keep = stream.clone();
        let wv2 = wv.clone();
        let handler = CapturePreviewCompletedHandler::create(Box::new(move |res| {
            drop(keep);
            done(&wv2, res.is_ok());
            Ok(())
        }));
        if unsafe { wv.CapturePreview(COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG, &stream, &handler) }.is_err() {
            done(&wv, false);
        }
    }

    fn on_ipc(&mut self, raw: &str, cf: &mut ControlFlow) {
        let msg = match ipc::parse(raw) {
            Ok(m) => m,
            Err(e) => {
                log(&format!("bad message from page: {e}: {}", raw.chars().take(200).collect::<String>()));
                return;
            }
        };
        match msg {
            In::Ready => self.show(),
            In::Spawn { id, cols, rows, cwd, kind, ws, accounts } => {
                self.spawn(id, cols, rows, cwd.as_deref(), kind, ws.as_deref(), accounts.unwrap_or_default())
            }
            In::CloseCancelled => self.close_asked = None,
            In::SaveTheme { mut theme } => {
                // The picture's name is Rust's: only picking, the random button, the desktop and clearing change it.
                // A page save sent before it heard of a new picture would otherwise put the old name back.
                theme.wallpaper = self.config.theme.wallpaper.clone();
                self.save_theme(theme);
            }
            In::SaveSettings { section, values } => match config::patch_section(&config::path(), &section, &values) {
                // Read back and send at once (the page applies the checked values); the watcher's echo is skipped.
                Ok(()) => {
                    let loaded = config::load(&config::path(), Some(&self.config));
                    self.config = loaded.config.clone();
                    self.own_write = file_stamp(&config::path());
                    self.post(&ipc::config(&loaded));
                }
                Err(e) => {
                    self.post(&ipc::notice(&e, "warn"));
                    self.post_current_config();
                }
            },
            In::PickWallpaper => {
                let src = if self.smoke {
                    paths::env("NOOK_SMOKE_WALLPAPER").map(PathBuf::from)
                } else {
                    crate::dialog::pick_image(self.hwnd() as isize, "배경 그림")
                };
                if let Some(src) = src {
                    self.use_wallpaper(&src, "");
                }
            }
            In::RandomWallpaper => self.random_wallpaper(),
            In::ChatStart { cli, cwd, accounts, resume } => {
                self.chat_start(&cli, cwd.as_deref(), accounts.unwrap_or_default(), resume.as_deref())
            }
            In::ChatWrite { epoch, line } => {
                if !self.chats.write(epoch, &line) {
                    self.post(&ipc::chat_exit(epoch, ""));
                }
            }
            In::ChatClose => self.chats.close(),
            In::PipelineOpen => {
                let proxy = self.proxy.clone();
                self.pipeline.open(self.run_id.clone(), move |m| proxy.send_event(UserEvent::Pipeline(m)).is_ok());
            }
            In::PipelineSend { req, task, text, images } => {
                let error = self.pipeline_send(&task, &text, &images).err().unwrap_or_default();
                if !error.is_empty() {
                    log(&format!("pipeline send to {task}: {error}"));
                }
                self.post(&ipc::pipeline_sent(req, &error));
            }
            In::PipelineImage { req, data } => {
                let proxy = self.proxy.clone();
                // base64 of 10 MB is under 14 MB; more is not a picture we keep.
                let bytes = (data.len() <= 14 * 1024 * 1024).then(|| ipc::decode_b64(&data)).flatten();
                std::thread::spawn(move || {
                    let r = bytes.ok_or_else(|| "사진을 읽지 못했어요".to_string()).and_then(|b| crate::pipeline::save_image(&b));
                    let _ = proxy.send_event(UserEvent::Pipeline(ipc::pipeline_image(req, &r)));
                });
            }
            In::PipelineDiscardImage { name } => {
                // Only a name save_image made, in its own folder (never sent: a sent one stays with the log).
                if crate::pipeline::image_name_ok(&name)
                    && let Err(e) = std::fs::remove_file(crate::pipeline::images_dir().join(&name))
                {
                    log(&format!("pipeline picture {name} not removed: {e}"));
                }
            }
            In::PipelineImportImage { req, path } => {
                let proxy = self.proxy.clone();
                let path = PathBuf::from(path);
                // Only a file the user just dropped on the window, never a path the page made up.
                let dropped = self.recent_drops.contains(&path);
                std::thread::spawn(move || {
                    let r = if dropped { crate::pipeline::import_image(&path) } else { Err("끌어다 놓은 파일이 아니에요".into()) };
                    let _ = proxy.send_event(UserEvent::Pipeline(ipc::pipeline_image(req, &r)));
                });
            }
            In::PipelineClose => self.pipeline.close(),
            In::PipelineRead { req, path } => {
                let proxy = self.proxy.clone();
                self.pipeline.read(req, path, move |m| {
                    let _ = proxy.send_event(UserEvent::Pipeline(m));
                });
            }
            In::DesktopWallpaper => {
                let src = if self.smoke {
                    paths::env("NOOK_SMOKE_DESKTOP_WALLPAPER").map(PathBuf::from)
                } else {
                    crate::wallpaper::desktop()
                };
                match src {
                    Some(src) => self.use_wallpaper(&src, ""),
                    None => self.post(&ipc::notice("Windows 바탕화면 그림을 찾지 못했습니다", "warn")),
                }
            }
            In::ClearWallpaper => {
                self.wallpaper_gen += 1;
                let mut t = self.config.theme.clone();
                t.wallpaper.clear();
                if self.save_theme(t) {
                    crate::wallpaper::clear(&paths::data_dir());
                    self.post(&ipc::wallpaper("", now_ms(), ""));
                }
            }
            In::SaveWorkspaces { state } => {
                if keep_workspaces(self.smoke)
                    && let Err(e) = crate::workspaces::save(&crate::workspaces::path(), &state)
                {
                    log(&format!("workspaces not saved: {e}"));
                }
            }
            In::PickFolder { req, initial } => {
                let picked = if self.smoke {
                    // Tests cannot click a dialog: NOOK_SMOKE_PICK stands in for the choice.
                    paths::env("NOOK_SMOKE_PICK").map(PathBuf::from)
                } else {
                    let start = initial.as_deref().and_then(crate::workspaces::usable_dir);
                    crate::dialog::pick_folder(self.hwnd() as isize, start.as_deref(), "작업 공간 폴더")
                };
                let picked = picked.filter(|p| p.is_dir()).map(|p| crate::workspaces::normalize(&p));
                self.post(&ipc::folder_picked(req, picked.as_deref()));
            }
            In::Input { id, d } => {
                if let Some(p) = self.ptys.get(&id)
                    && !p.write(d.into_bytes())
                {
                    log(&format!("pane {id}: input dropped, the shell is not reading"));
                }
            }
            In::InputBin { id, d } => {
                if let (Some(p), Some(bytes)) = (self.ptys.get(&id), ipc::decode_b64(&d)) {
                    p.write(bytes);
                }
            }
            In::Resize { id, cols, rows } => {
                if let Some(p) = self.ptys.get(&id) {
                    p.resize(cols, rows);
                }
            }
            In::Ack { id, n } => {
                if let Some(p) = self.ptys.get(&id) {
                    p.output.ack(n);
                }
                self.flush(id, cf);
            }
            In::Kill { id } => {
                self.ptys.remove(&id);
                self.branches.remove(id);
                self.update_procmon();
            }
            In::VisiblePanes { ids } => {
                self.visible_panes = ids;
                self.update_procmon();
            }
            In::Copy { text } => {
                clipboard::set_text(self.hwnd(), &text);
            }
            In::Paste { id } => {
                let text = clipboard::get_text(self.hwnd());
                self.post(&ipc::paste(id, text.as_deref()));
            }
            // Test runs never open the user's browser.
            In::Open { url } if self.smoke => log(&format!("open {url}")),
            In::Open { url } => open_url(self.hwnd(), &url),
            In::Win { op } => match op {
                WinOp::Min => self.window.set_minimized(true),
                WinOp::ToggleMax => self.window.set_maximized(!self.window.is_maximized()),
                WinOp::Close => self.quit(cf),
            },
            In::Drag => {
                let _ = self.window.drag_window();
            }
            In::ResizeEdge { dir } => {
                let d = match dir.as_str() {
                    "nw" => ResizeDirection::NorthWest,
                    "ne" => ResizeDirection::NorthEast,
                    _ => ResizeDirection::North,
                };
                if !self.window.is_maximized() {
                    let _ = self.window.drag_resize_window(d);
                }
            }
            In::Smoke { ok, detail } => {
                self.finish_smoke(ok, detail);
                self.quit(cf);
            }
            In::Log { msg } => log(&msg),
            In::InputTrace { text } => save_input_trace(&text),
            In::Shot { name } => self.shot(&name),
            In::OpenSettings => open_settings(self.hwnd() as isize),
            In::SelectAccount { vendor, name, ws } => {
                if let Some(v) = Vendor::parse(&vendor) {
                    // The workspace's open PowerShell tabs take it at their next claude/codex: its folder brought up to
                    // date the way a new tab's is, then the workspace's file. If the file cannot be written, say so.
                    let acc = self.accounts.lock().unwrap().iter().find(|a| a.vendor == v && a.name == name).cloned();
                    if let (Some(ws), Some(acc)) = (ws.as_deref(), acc) {
                        if !acc.is_default {
                            let r = accounts::share::provision(acc.vendor, &acc.vendor.default_dir(), &acc.dir);
                            if !r.errors.is_empty() {
                                log(&format!("account {}: {}", acc.name, r.errors.join("; ")));
                            }
                        }
                        if let Err(e) = accounts::write_live(&accounts::live_file(ws), &[&acc]) {
                            log(&format!("live accounts for {ws}: {e}"));
                            self.post(&ipc::notice("열린 탭에는 계정을 못 넘겼어요. 새 탭부터 바뀌어요", "warn"));
                        }
                    }
                    self.selected.set(v, Some(name));
                    accounts::save_selected(&self.selected);
                    self.reload_accounts();
                    self.post_accounts();
                }
            }
            In::AddAccount { vendor, name, ws } => match Vendor::parse(&vendor)
                .ok_or("모르는 도구".to_string())
                .and_then(|v| accounts::add(v, &name).map(|a| (v, a)))
            {
                Ok((v, a)) => {
                    // The workspace it was added from (not whichever is active when the answer arrives) follows it.
                    if let Some(ws) = ws.as_deref()
                        && let Err(e) = accounts::write_live(&accounts::live_file(ws), &[&a])
                    {
                        log(&format!("live accounts for {ws}: {e}"));
                        self.post(&ipc::notice("열린 탭에는 계정을 못 넘겼어요. 새 탭부터 바뀌어요", "warn"));
                    }
                    self.selected.set(v, Some(a.name.clone()));
                    accounts::save_selected(&self.selected);
                    self.reload_accounts();
                    // The selection changed even if the list did not.
                    self.post_accounts();
                    self.post(&ipc::account_added(v.key(), &a.name, v.login_command()));
                }
                Err(e) => self.post(&ipc::account_error(&e)),
            },
            In::ResetsRefresh => {
                if let Some(w) = &self.resets_wake {
                    let _ = w.send(());
                }
            }
            In::UseReset { name } => self.use_reset(name),
            In::Attention => {
                // At most once in 3 s, so several agents finishing together flash once.
                let recent = self.last_attention.is_some_and(|t| t.elapsed() < Duration::from_secs(3));
                if !self.window.is_focused() && !recent {
                    self.last_attention = Some(Instant::now());
                    self.window.request_user_attention(Some(tao::window::UserAttentionType::Informational));
                }
            }
            In::Stats => {
                let (handles, gdi, user) = own_counts();
                self.post(&ipc::stats(
                    handles,
                    gdi,
                    user,
                    self.ptys.len(),
                    self.branches.last_round(),
                    self.chats.is_live(),
                    self.pipeline.running(),
                ));
            }
            In::Title { text } => {
                let text = text.trim();
                self.window
                    .set_title(if text.is_empty() { "mine".to_string() } else { format!("{text} - mine") }.as_str());
            }
        }
    }

    fn close_requested(&mut self, cf: &mut ControlFlow) {
        if self.smoke || !self.shown || self.close_asked.is_some_and(|t| t.elapsed() < Duration::from_secs(5)) {
            self.quit(cf);
            return;
        }
        self.close_asked = Some(Instant::now());
        self.post(&ipc::close_requested());
    }

    /// Re-reads the account list (Headroom's own window edits the same file); tells the page if it changed.
    fn start_dir(&self) -> Option<PathBuf> {
        start_dir(&self.config)
    }

    /// Uses one GPT reset of Codex account `name` in the background; answered with `reset-used`, the new count
    /// with `resets`.
    fn use_reset(&mut self, name: String) {
        let account =
            self.accounts.lock().unwrap().iter().find(|a| a.vendor == Vendor::Codex && a.name == name).cloned();
        let Some(account) = account else {
            self.post(&ipc::reset_used(&json!({"name": name, "error": "그 Codex 계정이 없습니다"})));
            return;
        };
        if self.resetting.swap(true, Ordering::AcqRel) {
            return;
        }
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let msg = match crate::resets::consume(&account) {
                Ok((outcome, after)) => {
                    log(&format!("reset used for codex {}: {outcome}", account.name));
                    if let Some(r) = &after {
                        let one = crate::resets::to_json(&account, Ok(r), crate::resets::now_s());
                        let _ = proxy.send_event(UserEvent::Resets(json!([one])));
                    }
                    json!({"name": account.name, "outcome": outcome})
                }
                Err(e) => json!({"name": account.name, "error": e}),
            };
            let _ = proxy.send_event(UserEvent::ResetUsed(msg));
        });
    }

    fn reload_accounts(&mut self) {
        match accounts::list() {
            Ok(list) => {
                let changed = *self.accounts.lock().unwrap() != list;
                if changed {
                    *self.accounts.lock().unwrap() = list;
                    self.post_accounts();
                }
            }
            // Keep the last good list rather than fall back to defaults.
            Err(e) => log(&format!("accounts: {e}")),
        }
    }

    fn post_accounts(&self) {
        let list = self.accounts.lock().unwrap().clone();
        self.post(&ipc::accounts(&list, &self.selected, &self.account_warnings, &self.overriding));
    }

    fn reload_config(&mut self) {
        // Nook's own saves come back through the file watcher: the page already has them (and sending them again
        // would undo a slider the user is still moving).
        if self.own_write.is_some() && file_stamp(&config::path()) == self.own_write {
            return;
        }
        self.own_write = None;
        let loaded = config::load(&config::path(), Some(&self.config));
        // A picture named or cleared in the file by hand is the user's latest word: a random one on its way is late.
        if loaded.config.theme.wallpaper != self.config.theme.wallpaper {
            self.wallpaper_gen += 1;
        }
        self.config = loaded.config.clone();
        self.post(&ipc::config(&loaded));
    }

    /// Writes `theme` to settings.toml; false (reported, the page put back) when the file refused it.
    fn save_theme(&mut self, mut theme: config::Theme) -> bool {
        let mut warnings = Vec::new();
        config::validate_theme(&mut theme, &mut warnings);
        let round = |x: f32| ((x as f64 * 100.0).round() / 100.0) as f32;
        theme.chrome_opacity = round(theme.chrome_opacity);
        theme.terminal_opacity = round(theme.terminal_opacity);
        match config::patch_theme(&config::path(), &theme) {
            Ok(()) => {
                self.config.theme = theme;
                self.own_write = file_stamp(&config::path());
                true
            }
            Err(e) => {
                self.post(&ipc::notice(&e, "warn"));
                self.post_current_config();
                false
            }
        }
    }

    /// The settings in force, to undo what the page showed for a save that was refused.
    fn post_current_config(&self) {
        self.post(&ipc::config(&config::Loaded { config: self.config.clone(), warnings: Vec::new(), fresh: true }));
    }

    fn show(&mut self) {
        if self.shown {
            // Shown before the page was ready (Reveal) or the page loaded again: it missed the window state.
            self.post(&ipc::window_state(self.window.is_maximized(), self.smoke || self.window.is_focused()));
            return;
        }
        self.shown = true;
        self.window.set_visible(true);
        if self.start_maximized {
            self.window.set_maximized(true);
        }
        // The page gets the keyboard from wry (focused at creation, and again on the window's WM_SETFOCUS).
        self.window.set_focus();
        // Smoke runs sit on a desktop that never gets input focus; treat them as focused.
        self.set_active(self.smoke || self.window.is_focused());
        self.post(&ipc::window_state(self.window.is_maximized(), true));
        log(&format!("shown after {} ms", self.started.elapsed().as_millis()));
    }

    /// `ws_accounts`: the pane's workspace's accounts by name; a tool left out (or a name no longer listed) falls back
    /// to the last pick, then the default account.
    #[allow(clippy::too_many_arguments)] // the spawn message's fields, one each
    fn spawn(
        &mut self,
        id: u32,
        cols: u16,
        rows: u16,
        cwd: Option<&str>,
        kind: crate::agents::Kind,
        ws: Option<&str>,
        ws_accounts: Selected,
    ) {
        if self.ptys.contains_key(&id) {
            return;
        }
        let chosen = self.chosen_accounts(&ws_accounts);
        let chosen: Vec<&Account> = chosen.iter().collect();
        let cwd = cwd.and_then(crate::workspaces::usable_dir).or_else(|| self.start_dir());
        // A MINE_ACCOUNTS inherited from another mine (started from one of its tabs) must not point here.
        let mut env = with_settings_var(
            accounts::launch_env(std::env::vars(), &chosen)
                .into_iter()
                .filter(|(k, _)| !k.eq_ignore_ascii_case(accounts::LIVE_VAR))
                .collect(),
        );
        // Which pane of which run this is: `jev.py start` records both, so the task's pipeline room can type here.
        env.push(("MINE_PANE".to_string(), id.to_string()));
        env.push(("MINE_RUN".to_string(), self.run_id.clone()));
        // A PowerShell tab of a workspace follows that workspace's later picks (accounts::SHELL_SETUP), unless the
        // shell is set up to run something of its own.
        let mut follows = kind == crate::agents::Kind::Shell
            && ws.is_some()
            && shell::is_powershell(&self.shell.program)
            && !self.shell.args.iter().any(|a| ["-command", "-c", "-file", "-f", "-encodedcommand"].contains(&a.to_ascii_lowercase().as_str()));
        // An agent starts directly (no shell around it); one that cannot be found says so in its pane.
        let command_line = if kind == crate::agents::Kind::Shell {
            let mut sh = self.shell.clone();
            // A file that could not be brought up to date would hand the tab an old account at its first claude:
            // then the tab keeps the one it starts with (as before), without following.
            if let (true, Some(ws)) = (follows, ws)
                && let Err(e) = accounts::write_live(&accounts::live_file(ws), &chosen)
            {
                log(&format!("live accounts for {ws}: {e}"));
                follows = false;
            }
            if let (true, Some(ws)) = (follows, ws) {
                let live = accounts::live_file(ws);
                env.push((accounts::LIVE_VAR.to_string(), live.display().to_string()));
                let setup = [self.shell_setup.as_str(), accounts::SHELL_SETUP].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join("; ");
                sh.args.extend(["-NoExit".to_string(), "-Command".to_string(), setup]);
            } else if !self.shell_setup.is_empty() && shell::is_powershell(&sh.program) {
                sh.args.extend(["-NoExit".to_string(), "-Command".to_string(), self.shell_setup.clone()]);
            }
            sh.command_line()
        } else {
            match crate::agents::command_line(kind) {
                Ok(c) => c,
                Err(e) => {
                    self.post(&ipc::spawn_failed(id, &e));
                    return;
                }
            }
        };
        let spec = SpawnSpec {
            kill_tree: kind != crate::agents::Kind::Shell,
            command_line,
            cwd: cwd.clone(),
            env: Some(env),
            cols,
            rows,
        };
        let name_of = |v: Vendor| chosen.iter().find(|a| a.vendor == v).map(|a| a.name.clone());
        let (claude_name, codex_name) = (name_of(Vendor::Claude), name_of(Vendor::Codex));
        let proxy = self.proxy.clone();
        let notify: pty::Notify = Arc::new(move |ev| {
            let _ = proxy.send_event(UserEvent::Pty(id, ev));
        });
        match Pty::spawn(&spec, notify) {
            Ok(p) => {
                log(&format!("pane {id}: {} (pid {}) {cols}x{rows}", spec.command_line, p.pid));
                self.ptys.insert(id, p);
                let branch = cwd.as_deref().and_then(crate::git::branch);
                self.post(&ipc::pane_accounts(
                    id,
                    claude_name.as_deref(),
                    codex_name.as_deref(),
                    cwd.as_deref(),
                    branch.as_deref(),
                    kind,
                    follows,
                ));
                if let Some(dir) = cwd {
                    self.branches.add(id, dir, branch);
                }
                self.update_procmon();
            }
            Err(e) => self.post(&ipc::spawn_failed(id, &e.to_string())),
        }
    }

    /// Types a room's message into the pane where that task's Claude Code runs, then logs it as the user's line.
    /// Refused (nothing typed, nothing logged) unless the task was started in this run's pane, no later task started
    /// there (read from the file now), and the very claude.exe that started it (its pid, recorded by jev.py) still
    /// runs in that pane: not a Claude started there later, not a leftover one, never a plain shell (the text would run
    /// as a command).
    fn pipeline_send(&mut self, task: &str, text: &str, images: &[String]) -> Result<(), String> {
        let text = text.trim();
        if text.is_empty() && images.is_empty() {
            return Err("보낼 내용이 없어요".into());
        }
        if text.chars().count() > 8000 || images.len() > 6 {
            return Err("한 번에 글 8000자, 사진 6장까지예요".into());
        }
        let st = self.pipeline.target(task)?;
        if st.run != self.run_id {
            return Err("이 작업은 전에 켠 mine에서 시작했어요".into());
        }
        let path = crate::pipeline::events_path();
        match crate::pipeline::latest_start(&path, &st.run, &st.pane) {
            Err(_) => return Err("기록 파일을 못 읽어서 안 보냈어요".into()),
            Ok(Some(t)) if t != task => return Err("그 탭은 다른 작업으로 넘어갔어요".into()),
            Ok(_) => {}
        }
        let id: u32 = st.pane.parse().map_err(|_| "탭 번호가 이상해요".to_string())?;
        if self.enter_pending.contains(&id) {
            return Err("방금 보낸 게 아직 들어가는 중이에요".into());
        }
        let pty = self.ptys.get(&id).ok_or("그 작업의 탭이 닫혔어요")?;
        let claude: u32 = st.claude.parse().map_err(|_| "이 작업을 시작한 Claude를 몰라요".to_string())?;
        // Test runs have no Claude Code: they name the program that stands in for it.
        let exe = if self.smoke { paths::env("NOOK_SMOKE_CLAUDE_EXE").map(|s| s.to_string_lossy().into_owned()) } else { None }
            .unwrap_or_else(|| "claude.exe".into());
        let in_pane = pty.job.as_ref().is_some_and(|j| j.pids().contains(&claude));
        if !in_pane || !crate::procmon::image_name(claude).is_some_and(|n| n.eq_ignore_ascii_case(&exe)) {
            return Err("이 작업을 하던 Claude가 그 탭에서 끝났어요".into());
        }
        // It must hold the tab's keyboard: the tab's own program, or started straight from the tab's shell (a Claude
        // run in the background, under another process, does not read what is typed there).
        if claude != pty.pid && crate::procmon::parent_pid(claude) != Some(pty.pid) {
            return Err("그 탭의 Claude가 앞에서 돌고 있지 않아요".into());
        }
        let files = images
            .iter()
            .map(|n| crate::pipeline::image_file(n).ok_or_else(|| "사진 파일이 없어요".to_string()))
            .collect::<Result<Vec<_>, _>>()?;
        if !pty.write(crate::pipeline::paste_payload(text, &files)) {
            return Err("그 탭에 못 보냈어요".into());
        }
        // Enter on its own, once Claude Code has taken the paste (with it, a paste can swallow it); no second message
        // goes to that pane until it has (two pastes would run together).
        self.enter_pending.insert(id);
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(120));
            let _ = proxy.send_event(UserEvent::PipelineEnter(id));
        });
        let line = json!({
            "t": crate::pipeline::local_now(),
            "task_id": task,
            "repo": st.repo,
            "actor": "user",
            "kind": "say",
            "say": crate::pipeline::clean_text(text),
            "images": files.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>(),
        });
        // Logged off the event loop (the scripts' lock may be held for a while), then the reader looks at once.
        let (proxy, wake) = (self.proxy.clone(), self.pipeline.waker());
        std::thread::spawn(move || {
            if let Err(e) = crate::pipeline::append(&path, &line) {
                log(&format!("pipeline log: {e}"));
                let _ = proxy.send_event(UserEvent::Pipeline(ipc::notice("Claude에는 보냈지만 단톡방 기록에는 못 남겼어요", "warn")));
            }
            if let Some(w) = wake {
                let _ = w.send(());
            }
        });
        Ok(())
    }

    /// The visible panes whose shell runs in a job, for the CPU/memory sampler.
    fn update_procmon(&self) {
        let roots = self
            .visible_panes
            .iter()
            .filter_map(|id| self.ptys.get(id).and_then(|p| p.job.clone()).map(|j| (*id, j)))
            .collect();
        self.procmon.set_roots(roots);
    }

    /// Makes `src` the background picture. It is checked and copied aside first; the earlier one is replaced only
    /// after settings.toml has taken the new name (a refused file has been reported and the page put back).
    fn use_wallpaper(&mut self, src: &Path, source: &str) {
        let data = paths::data_dir();
        match crate::wallpaper::stage(src, &data) {
            Ok(name) => {
                let old = self.config.theme.clone();
                let mut t = old.clone();
                t.wallpaper = name.to_string();
                if !self.save_theme(t) {
                    crate::wallpaper::unstage(&data);
                } else if let Err(e) = crate::wallpaper::install(name, &data) {
                    // The earlier picture is still there: name it again.
                    crate::wallpaper::unstage(&data);
                    self.post(&ipc::notice(&e, "warn"));
                    self.save_theme(old);
                } else {
                    // A random picture still on its way is now older than this one.
                    self.wallpaper_gen += 1;
                    self.post(&ipc::wallpaper(name, now_ms(), source));
                }
            }
            Err(e) => self.post(&ipc::notice(&e, "warn")),
        }
    }

    /// The random button: fetch on a thread of its own (smoke runs take NOOK_SMOKE_RANDOM_WALLPAPER instead of the
    /// network), then `random_wallpaper_done`.
    fn random_wallpaper(&mut self) {
        if self.wallpaper_fetching {
            return;
        }
        self.wallpaper_fetching = true;
        self.post(&ipc::wallpaper_fetch(true));
        let dest = paths::data_dir().join(RANDOM_DL);
        let generation = self.wallpaper_gen;
        let proxy = self.proxy.clone();
        let smoke = self.smoke.then(|| paths::env("NOOK_SMOKE_RANDOM_WALLPAPER").map(PathBuf::from));
        std::thread::spawn(move || {
            let got = match smoke {
                Some(Some(src)) => std::fs::copy(&src, &dest)
                    .map(|_| crate::wallpaper::random::source_page(1))
                    .map_err(|e| e.to_string()),
                Some(None) => Err("smoke: NOOK_SMOKE_RANDOM_WALLPAPER가 없음".to_string()),
                None => std::fs::create_dir_all(paths::data_dir())
                    .map_err(|e| e.to_string())
                    .and_then(|_| crate::wallpaper::random::fetch(&dest)),
            };
            let _ = proxy.send_event(UserEvent::RandomWallpaper(generation, got.map(|source| (dest, source))));
        });
    }

    fn random_wallpaper_done(&mut self, generation: u64, got: Result<(PathBuf, String), String>) {
        self.wallpaper_fetching = false;
        match got {
            // The user put in or cleared a picture meanwhile: theirs stays, and a late failure is not news.
            _ if generation != self.wallpaper_gen => {}
            Ok((file, source)) => self.use_wallpaper(&file, &source),
            Err(e) => self.post(&ipc::notice(&format!("랜덤 그림을 받지 못했습니다: {e}"), "warn")),
        }
        let _ = std::fs::remove_file(paths::data_dir().join(RANDOM_DL));
        self.post(&ipc::wallpaper_fetch(false));
    }

    /// The accounts a program started for a workspace gets (its names; a tool left out, or a name no longer listed,
    /// falls back to the last pick, then the default), with non-default account folders brought up to date. Panes
    /// and the side chat both come through here, so they cannot differ.
    fn chosen_accounts(&mut self, ws_accounts: &Selected) -> Vec<Account> {
        // The account list may have changed outside nook (Headroom's own window edits the same file).
        self.reload_accounts();
        let list = self.accounts.lock().unwrap().clone();
        let chosen: Vec<Account> = Vendor::ALL
            .iter()
            .filter_map(|v| {
                ws_accounts
                    .get(*v)
                    .and_then(|n| list.iter().find(|a| a.vendor == *v && a.name == n))
                    .or_else(|| accounts::resolve(&list, &self.selected, *v))
                    .cloned()
            })
            .collect();
        for a in chosen.iter().filter(|a| !a.is_default) {
            let r = accounts::share::provision(a.vendor, &a.vendor.default_dir(), &a.dir);
            if !r.errors.is_empty() {
                log(&format!("account {}: {}", a.name, r.errors.join("; ")));
            }
        }
        chosen
    }

    fn chat_start(&mut self, cli: &str, cwd: Option<&str>, ws_accounts: Selected, resume: Option<&str>) {
        let Some(c) = crate::chat::Cli::parse(cli) else {
            return self.post(&ipc::chat_error("모르는 도구"));
        };
        let chosen = self.chosen_accounts(&ws_accounts);
        let chosen: Vec<&Account> = chosen.iter().collect();
        let env = with_settings_var(accounts::launch_env(std::env::vars(), &chosen));
        let cwd = cwd.and_then(crate::workspaces::usable_dir).or_else(|| self.start_dir());
        let proxy = self.proxy.clone();
        match self.chats.start(c, cwd, env, resume, move |o| proxy.send_event(UserEvent::Chat(o)).is_ok()) {
            Ok(epoch) => {
                log(&format!("chat {cli} started (pid {:?})", self.chats.pid()));
                self.post(&ipc::chat_started(epoch, cli));
            }
            Err(e) => self.post(&ipc::chat_error(&e)),
        }
    }

    /// In front (focused, or a smoke run) and not minimized: the CPU/memory sampler and the branch reads run.
    fn set_active(&self, active: bool) {
        self.procmon.set_active(active);
        self.branches.set_active(active);
    }

    fn on_pty(&mut self, id: u32, ev: PtyEvent, cf: &mut ControlFlow) {
        match ev {
            PtyEvent::Output => self.flush(id, cf),
            PtyEvent::Exited(code) => {
                self.post(&ipc::exited(id, code));
                if let Some(p) = self.ptys.get(&id) {
                    p.close_console();
                }
            }
        }
    }

    /// Post what the shell wrote, as much as the page has room for. When the output has ended and is all
    /// delivered, the pane's shell is gone (the page decides whether the pane closes).
    fn flush(&mut self, id: u32, _cf: &mut ControlFlow) {
        let Some(p) = self.ptys.get(&id) else { return };
        let mut chunks = Vec::new();
        while let Some(c) = p.output.take() {
            chunks.push(c);
        }
        let ended = p.output.is_eof() && p.output.buffered() == 0;
        for c in chunks {
            self.post(&ipc::output(id, &c));
        }
        if ended {
            self.post(&ipc::output_end(id));
            self.ptys.remove(&id);
            // Stop sampling the ended shell's job (and let its handle go) now, not when the pane closes.
            self.update_procmon();
        }
    }

    fn on_geometry(&mut self) {
        self.visible.store(!self.window.is_minimized(), Ordering::Release);
        self.set_active((self.smoke || self.window.is_focused()) && !self.window.is_minimized());
        if let Some(p) = placement_of(&self.window) {
            self.normal = Some(p);
        }
        self.post(&ipc::window_state(self.window.is_maximized(), self.smoke || self.window.is_focused()));
    }

    fn finish_smoke(&mut self, ok: bool, detail: serde_json::Value) {
        if let Some(path) = self.smoke_out.take() {
            let result = json!({
                "ok": ok,
                "detail": detail,
                "build": windows_build(),
                "conpty_sideloaded": pty::conpty::api().sideloaded,
                "elapsed_ms": self.started.elapsed().as_millis() as u64,
                // The runner checks these are gone once nook exits (no leaked shells).
                "shell_pids": self.ptys.values().map(|p| p.pid).collect::<Vec<_>>(),
            });
            let _ = std::fs::write(path, serde_json::to_vec_pretty(&result).unwrap_or_default());
        }
    }

    fn quit(&mut self, cf: &mut ControlFlow) {
        if *cf == ControlFlow::Exit {
            return;
        }
        // First: from here on a second start must wait for this one to finish, not hand over to it.
        crate::instance::unmark(self.hwnd());
        if let Some(mut p) = self.normal.filter(|_| !self.smoke) {
            p.maximized = self.window.is_maximized();
            geometry::save(&paths::window_state_file(), &p);
        }
        for p in self.ptys.values() {
            p.shutdown();
        }
        self.chats.close();
        self.ptys.clear();
        *cf = ControlFlow::Exit;
    }
}

/// The restored placement, or None while maximized or minimized (those don't describe the normal size).
fn placement_of(w: &Window) -> Option<Placement> {
    if w.is_maximized() || w.is_minimized() {
        return None;
    }
    let pos = w.outer_position().ok()?;
    let size = w.inner_size();
    Some(Placement { x: pos.x, y: pos.y, width: size.width, height: size.height, maximized: false })
}

/// This process's kernel handle, GDI and USER object counts (mine-native's churn smoke too).
pub fn own_counts() -> (u32, u32, u32) {
    use windows_sys::Win32::System::Threading::{
        GR_GDIOBJECTS, GR_USEROBJECTS, GetCurrentProcess, GetGuiResources, GetProcessHandleCount,
    };
    unsafe {
        let p = GetCurrentProcess();
        let mut handles = 0u32;
        GetProcessHandleCount(p, &mut handles);
        (handles, GetGuiResources(p, GR_GDIOBJECTS), GetGuiResources(p, GR_USEROBJECTS))
    }
}

/// Reads Headroom's usage for nook's accounts: soon after start, then once a minute while the window is not
/// minimized. Nothing at all if Headroom is not installed.
/// Headroom's numbers for every account, and OpenCode Go's from its own endpoint when `OPENCODE_API_KEY` is set:
/// once a minute, nothing while minimized.
fn start_usage_thread(proxy: EventLoopProxy<UserEvent>, list: Arc<Mutex<Vec<Account>>>, visible: Arc<AtomicBool>) {
    let exe = usage::headroom_exe();
    let key = usage::opencode_key();
    if exe.is_none() && key.is_none() {
        return;
    }
    let _ = std::thread::Builder::new().name("usage".into()).spawn(move || {
        std::thread::sleep(Duration::from_secs(3));
        loop {
            if visible.load(Ordering::Acquire) {
                let mut v = match exe.as_ref().and_then(usage::run_status) {
                    Some(status) => {
                        let accts = list.lock().unwrap().clone();
                        usage::for_accounts(&accts, &status, &usage::active_logins())
                    }
                    None => json!([]),
                };
                if let (Some(k), Some(arr)) = (key.as_deref(), v.as_array_mut())
                    && let Some(e) = usage::opencode_usage(k)
                {
                    arr.push(e);
                }
                if v.as_array().is_some_and(|a| !a.is_empty()) && proxy.send_event(UserEvent::Usage(v)).is_err() {
                    return;
                }
            }
            std::thread::sleep(Duration::from_secs(60));
        }
    });
}

/// Reads every Codex account's resets through Codex's app server: soon after start, every 15 minutes, and when the
/// page asks (hovering the usage chip), at most once a minute; nothing while minimized. Returns the wake-up line.
fn start_resets_thread(
    proxy: EventLoopProxy<UserEvent>,
    list: Arc<Mutex<Vec<Account>>>,
    visible: Arc<AtomicBool>,
) -> std::sync::mpsc::Sender<()> {
    use std::sync::mpsc::RecvTimeoutError;
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let _ = std::thread::Builder::new().name("resets".into()).spawn(move || {
        const EVERY: Duration = Duration::from_secs(15 * 60);
        const GAP: Duration = Duration::from_secs(60);
        std::thread::sleep(Duration::from_secs(5));
        let mut last: Option<Instant> = None;
        loop {
            if visible.load(Ordering::Acquire) {
                let codex: Vec<Account> =
                    list.lock().unwrap().iter().filter(|a| a.vendor == Vendor::Codex).cloned().collect();
                let out: Vec<serde_json::Value> = codex
                    .iter()
                    .map(|a| {
                        let r = crate::resets::read(a);
                        crate::resets::to_json(a, r.as_ref().map_err(String::as_str), crate::resets::now_s())
                    })
                    .collect();
                last = Some(Instant::now());
                if proxy.send_event(UserEvent::Resets(serde_json::Value::Array(out))).is_err() {
                    return;
                }
            }
            // Until the next regular read; an ask in between counts once the last read is a minute old. Minimized:
            // a look each minute (a read due by then would wait zero and spin a core until the window is back).
            loop {
                let due = last.map_or(Duration::ZERO, |t| EVERY.saturating_sub(t.elapsed()));
                let due = if visible.load(Ordering::Acquire) { due } else { due.max(GAP) };
                match rx.recv_timeout(due) {
                    Ok(()) if last.is_some_and(|t| t.elapsed() < GAP) => continue,
                    Ok(()) | Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        }
    });
    tx
}

/// Opens settings.toml with whatever edits .toml files here, or Notepad if nothing does (also mine-native's gear).
/// `owner`: the window handle as a number (a pointer would make a safe pub fn take one, clippy).
pub fn open_settings(owner: isize) {
    let owner = owner as HWND;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let file = config::path();
    if !file.exists() {
        let _ = config::load(&file, None);
    }
    let path = pty::conpty::wide(&file.to_string_lossy());
    let open = pty::conpty::wide("open");
    unsafe {
        let r = ShellExecuteW(owner, open.as_ptr(), path.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL);
        if (r as isize) <= 32 {
            let notepad = pty::conpty::wide("notepad.exe");
            let arg = pty::conpty::wide(&shell::quote(&file.to_string_lossy()));
            ShellExecuteW(owner, open.as_ptr(), notepad.as_ptr(), arg.as_ptr(), std::ptr::null(), SW_SHOWNORMAL);
        }
    }
}

fn open_url(owner: HWND, url: &str) {
    if !ipc::safe_url(url) {
        return;
    }
    let wide = pty::conpty::wide(url.trim());
    let verb = pty::conpty::wide("open");
    unsafe {
        windows_sys::Win32::UI::Shell::ShellExecuteW(
            owner,
            verb.as_ptr(),
            wide.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        );
    }
}

/// The real Windows build number (the manifest declares Windows 10 support, so this is not shimmed).
pub fn windows_build() -> u32 {
    use windows_sys::Win32::System::SystemInformation::{GetVersionExW, OSVERSIONINFOW};
    unsafe {
        let mut v: OSVERSIONINFOW = std::mem::zeroed();
        v.dwOSVersionInfoSize = std::mem::size_of::<OSVERSIONINFOW>() as u32;
        if GetVersionExW(&mut v) != 0 { v.dwBuildNumber } else { 0 }
    }
}

fn file_stamp(path: &std::path::Path) -> Option<(Option<std::time::SystemTime>, u64)> {
    std::fs::metadata(path).ok().map(|m| (m.modified().ok(), m.len()))
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// `start_dir` from the settings (`~` = home) if it is a folder, otherwise the home folder (mine-native too).
pub fn start_dir(config: &config::Config) -> Option<PathBuf> {
    let s = config.terminal.start_dir.trim();
    if !s.is_empty() {
        let p = accounts::expand(s);
        if p.is_dir() {
            return Some(crate::workspaces::normalize(&p));
        }
        log(&format!("start_dir {s} is not a folder; using the home folder"));
    }
    shell::home_dir().map(|h| crate::workspaces::normalize(&h))
}

/// Whether to read and write `data/workspaces.json`: always, except in smoke runs that did not ask for it
/// (`NOOK_SMOKE_WORKSPACES`).
fn keep_workspaces(smoke: bool) -> bool {
    !smoke || paths::env("NOOK_SMOKE_WORKSPACES").is_some()
}

fn post_to(wv: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2, msg: &str) {
    let wide: Vec<u16> = msg.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let _ = wv.PostWebMessageAsString(windows_core::PCWSTR(wide.as_ptr()));
    }
}

/// `data/input-trace/<ms since 1970>.txt`; the page sends at most 20 a run, each about 30 KB.
fn save_input_trace(text: &str) {
    const MAX_BYTES: usize = 256 * 1024;
    let dir = paths::data_dir().join("input-trace");
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let mut end = text.len().min(MAX_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let path = dir.join(format!("{ms}.txt"));
    let ok = std::fs::create_dir_all(&dir).is_ok() && std::fs::write(&path, &text[..end]).is_ok();
    log(&format!("input-trace {} bytes saved={ok}", end));
}

/// Appends to `data/nook.log` when `NOOK_LOG` is set (always during smoke runs, which set it).
pub fn log(msg: &str) {
    if paths::env("NOOK_LOG").is_none() {
        return;
    }
    use std::io::Write;
    let path = paths::data_dir().join("nook.log");
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{msg}");
    }
}

/// Where this mine's settings are (`MINE_SETTINGS`, replacing an inherited one): the dev-pipeline scripts run in its tabs
/// read the [orchestration] section from there (dev-pipeline/orchestration.py). Not NOOK_HOME: a mine started from a
/// tab must keep its own data folder.
fn with_settings_var(mut env: Vec<(String, String)>) -> Vec<(String, String)> {
    // A mine started from another mine's tab must not hand that one's pane and run on (its rooms would type there).
    env.retain(|(k, _)| !["MINE_SETTINGS", "MINE_PANE", "MINE_RUN"].iter().any(|v| k.eq_ignore_ascii_case(v)));
    env.push(("MINE_SETTINGS".to_string(), config::path().display().to_string()));
    env
}
