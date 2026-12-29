//! The window's content: the title strip (홈, pill tabs, +, drag area, window buttons), the home screen, and the
//! active tab's panes laid out by layout.rs as mine's cards (ui/panes.js): a 32 px head with the title and folder,
//! branch and CPU/memory chips, 8 px draggable dividers, Alt+Arrow focus and Alt+Shift+Arrow resize.
//!
//! Over them (workspace/): the tab strip with renaming and dragging (strip.rs), the find bar (find.rs), and the menus,
//! question boxes, shortcut list and notices (overlays.rs).
//!
//! Only the panes on screen redraw: a pane in a background tab still parses its output but only marks its tab
//! unread (once), and the CPU sampler and branch reads cover the visible panes while the window is in front.

mod accounts;
mod agents;
mod chat;
mod find;
mod home;
mod orchestration;
mod overlays;
mod palette;
mod pipeline;
mod programs;
mod settings;
mod settings_win;
mod sidebar;
mod spaces;
mod status;
mod strip;
mod shell_agents;
mod switch;
mod theme_panel;
mod tracks;
mod usage;
mod usage_chips;
mod wallpaper;

pub use chat::Phase;
pub use overlays::Choice;
pub use pipeline::test_events_ok;
pub use settings::company_default_file;
pub use settings_win::settings_section_id;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures::StreamExt;
use gpui::{
    AsyncApp, AsyncWindowContext, Bounds, BoxShadow, ClickEvent, Context, DispatchPhase, Entity, FocusHandle, FontWeight, Hsla, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, ScrollEvent, SharedString,
    StyleRefinement, Subscription, WeakEntity, Window, canvas, div, point, prelude::*, px, relative, rgb,
};
use nook::procmon::Shown;

use crate::layout::{Dir, Node, PaneId, RESIZE_STEP, Rect, Side, Step, UNIT};
use crate::keymap::Keymap;
use crate::agent_state::AgentState;
use crate::term_engine::{Engine, Ev, Launch, Sink, TermOpts};
use crate::terminal_view::{Blink, CloseRequest, MenuRequest, Metrics, OpenLink, PasteRequest, TerminalView, Typed, ViewOpts};
use nook::agents::Kind;
use crate::titlebar;

pub const MAX_TABS: usize = 16;
pub const MAX_PANES_PER_TAB: usize = 8;
pub const MAX_LIVE: usize = 32;
const HEAD_H: f32 = 32.;
/// A pane card's corner radius (its head's top corners and the ring follow it: gpui clips to a rectangle only).
const CARD_R: f32 = 16.;
/// The chrome's font (assets.rs: Pretendard when it is there, else Segoe UI).
fn ui_font() -> &'static str {
    crate::assets::ui_font()
}

// Colours come from the theme (theme.rs `c()`): mine's ui/styles.css tokens, dark or light.
use crate::theme::c;

/// A pane's title: the program's own, or its agent's name (mine's shortTitle).
fn pane_title(p: &Pane) -> String {
    titlebar::short_title_for(&p.title, (p.face() != Kind::Shell).then(|| p.face().label()))
}

/// The small mark for an agent state (mine's GLYPH): a ring while running, a dot asking (accent) or done (green).
fn glyph(state: crate::agent_state::State) -> Option<gpui::Div> {
    use crate::agent_state::State;
    let base = div().flex_none().w(px(10.)).h(px(10.)).rounded_full();
    match state {
        State::Running => Some(base.border_2().border_color(hex(c().accent))),
        State::Waiting => Some(base.bg(hex(c().accent))),
        State::Finished => Some(base.bg(hex(c().ok))),
        _ => None,
    }
}

fn hex(v: u32) -> Hsla {
    rgb(v).into()
}

/// A hover or press ink at mine's dark strength `a` (theme.rs: lighter black on a light theme).
fn ink(a: f32) -> Hsla {
    c().ink(a)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    NewTab,
    ClosePane,
    NextTab,
    PrevTab,
    /// 1-based; 9 is the last tab.
    Tab(usize),
    SplitRight,
    SplitDown,
    Focus(Side),
    Resize(Side),
    Home,
    Find,
    Shortcuts,
    ToggleSidebar,
    Settings,
    /// The quick theme panel (theme_panel.rs).
    Theme,
    /// The palette: everything (true, Ctrl+Shift+K) or commands only (Ctrl+Shift+P).
    Palette(bool),
    /// A new tab running an agent (Claude Code, Codex, agy, OpenCode).
    NewAgent(Kind),
    /// The side chat (chat.rs).
    ToggleChat,
    /// The pipeline panel (pipeline.rs).
    TogglePipeline,
    /// The orchestration tracks in the sidebar (tracks.rs).
    ToggleTracks,
    Copy,
    Paste,
    ScrollPageUp,
    ScrollPageDown,
    ScrollTop,
    ScrollBottom,
    FontBigger,
    FontSmaller,
    FontReset,
    ResetTerminal,
}

pub struct Tab {
    pub id: u32,
    pub root: Node,
    pub focus: PaneId,
    pub unread: bool,
    pub bell: bool,
    /// A name typed for the tab (double-click its title); None: the shell's title.
    pub name: Option<String>,
    /// The workspace it belongs to (its strip shows while that workspace is in front).
    pub ws: String,
}

pub struct Pane {
    pub id: PaneId,
    pub tab: u32,
    pub view: Entity<TerminalView>,
    pub engine: Arc<Engine>,
    pub folder: Option<String>,
    /// The folder it started in, whole (its folder chip's hint).
    pub dir: Option<String>,
    pub branch: Option<String>,
    pub stat: Shown,
    /// The program's own title (OSC 0/2), as set.
    pub title: String,
    pub ended: Option<u32>,
    /// What it runs; an agent has its state (agent_state.rs).
    pub kind: Kind,
    pub agent: Option<AgentState>,
    /// The accounts it started with (and whether it follows later picks).
    pub accounts: accounts::PaneAccounts,
    /// On screen: output redraws it. Off screen, the first output only marks the tab unread.
    visible: Arc<AtomicBool>,
    hidden_sent: Arc<AtomicBool>,
    /// The program's latest title (set on the parser thread for every title, sent or not): an event only says it
    /// changed, so events handled late or held back while hidden never show an older one.
    title_slot: Arc<std::sync::Mutex<Option<String>>>,
    /// The engine's output count when the agent state last heard of output (agents.rs schedule_agents).
    pub(super) seen_gen: u64,
    /// Keys typed into it so far, and whether something was typed since the last Enter or Ctrl+C (a prompt not
    /// sent yet: a session there does not move to another account under the user's hands; switch.rs).
    pub(super) keys: u64,
    pub(super) draft: bool,
    /// A shell running Claude Code in front: its process (the pane has an agent state while it runs; shell_agents.rs),
    /// and when the pane was last looked at for one.
    pub(super) agent_pid: Option<(u32, u64)>,
    pub(super) probed: Option<std::time::Instant>,
    /// Its Claude Code's session note (config folder, pid, start), once found; and when it was last looked for.
    pub(super) note: Option<(std::path::PathBuf, u32, u64)>,
    /// The session that note names (its log's name).
    pub(super) session: Option<String>,
    pub(super) note_looked: Option<std::time::Instant>,
    /// The last word read from it, and reads that failed since (a note caught mid-write keeps the last word once).
    pub(super) note_last: Option<(bool, Option<f64>)>,
    pub(super) note_misses: u8,
    /// Looks after Enter: the latest Enter's count, and whether a wait for them runs (one at a time per pane).
    pub(super) enters: u64,
    pub(super) probe_waiting: bool,
    /// An extra look after a later Enter is on its way.
    pub(super) probe_soon: bool,
    /// Off screen, an agent waiting for its next check to be armed: the next output wakes the UI thread once more.
    want_output: Arc<AtomicBool>,
    /// A redraw is on its way to the UI thread (one at a time).
    pending: Arc<AtomicBool>,
    _close: Subscription,
    _menu: Subscription,
    _paste: Subscription,
    _link: Subscription,
    _typed: Subscription,
    _selected: Subscription,
}

impl Pane {
    /// What it shows as: its agent while one runs (Claude Code started in a shell too), else what it is.
    pub fn face(&self) -> Kind {
        self.agent.as_ref().map_or(self.kind, |a| a.kind)
    }
}

struct Drag {
    /// The tab whose divider it is (a tab switch mid-drag ends it).
    tab: u32,
    path: Vec<Step>,
    dir: Dir,
    bx: Rect,
}

pub struct Workspace {
    pub tabs: Vec<Tab>,
    /// None: the home screen.
    pub active: Option<usize>,
    /// Tab ids, most recently shown first (closing the active tab goes back to the one before).
    mru: Vec<u32>,
    pub panes: HashMap<PaneId, Pane>,
    next_id: u32,
    m: Metrics,
    /// settings.toml as last read (re-read when it is saved).
    config: nook::config::Config,
    keymap: Keymap,
    /// Ctrl+= / Ctrl+- / Ctrl+0 on top of font_size (mine's fontDelta), within 6..48 in all.
    font_delta: f32,
    /// font_family as last read, and its families that are installed.
    fonts: (String, Vec<String>),
    view_opts: Rc<Cell<ViewOpts>>,
    term_opts: TermOpts,
    blink: Rc<Blink>,
    blinking: bool,
    /// The window is in front (or a test run).
    front: bool,
    /// The last taskbar flash for a bell (at most one in 3 s, mine).
    flashed: Option<std::time::Instant>,
    /// Links Ctrl+clicked in a test run (not opened).
    pub opened_links: Vec<String>,
    /// The active tab's pane area (window coordinates), for dragging dividers and sizing new shells.
    body: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Where each pane card on screen was drawn last.
    cards: Rc<RefCell<HashMap<PaneId, Bounds<Pixels>>>>,
    drag: Option<Drag>,
    stage: Cell<u8>,
    first_tab: Cell<usize>,
    /// The active tab is kept in sight by the strip's layout, until the strip is scrolled by hand (a tab switch
    /// turns it back on).
    reveal: Cell<bool>,
    procmon: nook::procmon::Monitor,
    git: nook::git::Watcher,
    /// settings' start_dir (the first workspace's folder on a first run).
    start_dir: Option<PathBuf>,
    /// A folder every new shell starts in (the branch smoke's repository).
    cwd_override: Option<PathBuf>,
    spaces: Vec<crate::workspace_model::Space>,
    /// The workspace in front.
    active_ws: String,
    /// The tab each workspace showed last (back to it on switching).
    ws_tab: HashMap<String, u32>,
    sidebar_wide: bool,
    /// The orchestration tracks at the sidebar's foot (tracks.rs).
    tracks: tracks::Panel,
    /// What the orchestration settings meet on this PC (orchestration.rs).
    orch: orchestration::Orch,
    save_pending: bool,
    /// settings.toml's time and size when it was last read and applied (its watcher's echo of that is skipped).
    settings_seen: Option<(Option<std::time::SystemTime>, u64)>,
    /// [theme] as the file has it (last read or written): what a slider whose save failed goes back to.
    theme_on_disk: nook::config::Theme,
    /// workspaces.json was there but could not be read: kept aside before the first write over it.
    ws_file_unreadable: bool,
    /// The folder picker is open.
    picking: bool,
    /// The home clock's timer is set (only while home shows and the window is in front); a timer of an older
    /// generation stops at its next wake.
    clock_running: bool,
    /// A clock timer is waiting for the next minute (at most one: a quick return to home reuses it).
    clock_waiting: bool,
    /// The pending save (a newer change replaces it).
    save_task: Option<gpui::Task<()>>,
    /// The last branch reported in each workspace (its card keeps it when no pane is open).
    ws_branch: HashMap<String, String>,
    /// When the agents' check timer and minutes timer are set to fire (agents.rs), if they are.
    agent_due: Option<f64>,
    elapsed_due: Option<f64>,
    agent_timer: Option<gpui::Task<()>>,
    elapsed_timer: Option<gpui::Task<()>>,
    /// A workspace whose pane just closed (its remembered branch is checked against the panes left).
    reconcile_branch_later: Option<String>,
    /// Whether the pane area was drawn with the wide sidebar (its bounds size new shells only if that still holds).
    body_wide: Rc<Cell<(bool, bool)>>,
    /// The shell new tabs run, what a test run adds to it, and whether it can follow account picks (a PowerShell
    /// not set up to run something of its own).
    shell: nook::shell::Shell,
    shell_setup: String,
    shell_follows: bool,
    /// Claude sessions waiting to move to a newly picked account, and the ones moving now (switch.rs).
    switch: switch::Switches,
    /// Headroom's account list, the last picks, API keys in the environment that override folder logins.
    accounts: Vec<nook::accounts::Account>,
    selected: nook::accounts::Selected,
    overriding: Vec<String>,
    account_warnings: std::collections::HashSet<String>,
    /// This run (MINE_RUN: a pipeline room types only into panes of the run that started its task).
    run_id: String,
    home_focus: FocusHandle,
    _activation: Subscription,
    drawn: bool,
    /// The window's own title as last set (set again only when it changes).
    shown_title: String,
    rename: Option<strip::Rename>,
    tab_drag: Option<strip::TabDrag>,
    /// Where each tab in sight was drawn last (for dragging tabs), and the ▾ button.
    tab_boxes: Rc<RefCell<HashMap<u32, Bounds<Pixels>>>>,
    more_box: Rc<Cell<Option<Bounds<Pixels>>>>,
    find: Option<find::Find>,
    find_last: find::Last,
    /// A recount of the find bar's matches is on its way (output came).
    find_recount: bool,
    /// Usage readings (mine's S.usage: Headroom's list with the fresher Codex reads, usage.rs), the merged chip's
    /// list open and where that chip was drawn, and the account a usage chip's new tab uses (that tab alone).
    usage: Vec<serde_json::Value>,
    headroom_usage: Vec<serde_json::Value>,
    /// The last GPT reset read per Codex account, and the account one is being used for.
    resets: Vec<serde_json::Value>,
    resetting: Option<String>,
    /// A GPT reset attempt per account folder whose answer never came: tried again with the same key (counted once).
    reset_keys: HashMap<PathBuf, (String, std::time::Instant)>,
    readers: usage::Readers,
    /// The next Codex reset time the numbers are merged again at (a passed one reads 0), and its timer.
    usage_due: Option<i64>,
    usage_timer: Option<gpui::Task<()>>,
    /// What lies behind the chrome: glass's glow, the background picture (wallpaper.rs).
    backdrop: wallpaper::Backdrop,
    /// The palette (Ctrl+Shift+K / P) and the quick theme panel (Ctrl+Shift+,), and a slider's [theme] change still
    /// waiting to be saved (a settings reload meanwhile keeps it), with its timer's number.
    palette: Option<palette::Palette>,
    theme_panel: Option<theme_panel::ThemePanel>,
    sliders: theme_panel::Sliders,
    /// The settings window (Ctrl+, and the gear; settings_win.rs).
    settings_win: Option<settings_win::SettingsWin>,
    /// The side chat, once opened (chat.rs).
    chat: Option<chat::Chat>,
    /// The pipeline panel, once opened (pipeline.rs).
    pipe: Option<pipeline::Pipe>,
    /// The section it shows when opened again.
    settings_last: &'static str,
    pending_keys: std::collections::BTreeSet<&'static str>,
    theme_save_n: u64,
    /// Moves on with each change of the theme's colour: a picture's colour taken after another choice is dropped.
    colour_rev: u64,
    chip_list: bool,
    chip_list_at: Rc<Cell<Option<Bounds<Pixels>>>>,
    launch_account: Option<(nook::accounts::Vendor, String)>,
    menu: Option<overlays::Menu>,
    menu_generation: u64,
    modal: Option<overlays::Modal>,
    modal_focus: FocusHandle,
    /// The question box's button that Enter presses: OK (true) or 취소; Tab and the arrows move it.
    modal_at: overlays::Choice,
    /// The list of a pane's programs, open (programs.rs), and how many times one was read.
    programs: Option<programs::Programs>,
    programs_read: u64,
    /// Where each pane's CPU·memory chip was drawn last.
    stat_boxes: Rc<RefCell<HashMap<PaneId, Bounds<Pixels>>>>,
    /// The jobs of panes closed a moment ago, looked at once for what still runs there.
    closed_jobs: Vec<(std::time::Instant, Arc<nook::procmon::Job>)>,
    /// What closed panes left running, told in a notice and neither ended nor to be let be: the window says so again
    /// when it closes.
    unanswered: Vec<Arc<programs::Left>>,
    /// The programs the window leaves are being ended; it closes after them.
    closing_programs: bool,
    toasts: Vec<overlays::Toast>,
    next_toast: u32,
    /// The window may close without asking (answered yes).
    close_ok: bool,
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let loaded = nook::config::load(&nook::config::path(), None);
        for w in &loaded.warnings {
            crate::log(&format!("settings: {w}"));
        }
        let start_dir = nook::app::start_dir(&loaded.config);
        let (saved, ws_file_unreadable) = spaces::initial(start_dir.as_deref());
        let t0 = std::time::Instant::now();
        let fonts = Metrics::installed(window, &loaded.config.terminal.font_family);
        crate::log(&format!("fonts {fonts:?} in {} ms", t0.elapsed().as_millis()));
        let shell = nook::shell::default_shell();
        // Test runs type commands; keep them out of the user's PSReadLine history file (as mine does).
        let shell_setup = if crate::smoke::name().is_some() && nook::shell::is_powershell(&shell.program) {
            "Set-PSReadLineOption -HistorySaveStyle SaveNothing".to_string()
        } else {
            String::new()
        };
        let shell_follows = nook::shell::is_powershell(&shell.program)
            && !shell.args.iter().any(|a| ["-command", "-c", "-file", "-f", "-encodedcommand"].contains(&a.to_ascii_lowercase().as_str()));

        let account_list = accounts::account_list().or_else(|_| nook::accounts::parse(None)).unwrap_or_default();
        let readers = Self::start_readers(window, &account_list, cx);
        let (stat_tx, mut stat_rx) = futures::channel::mpsc::unbounded::<Vec<(u32, Shown)>>();
        let procmon = nook::procmon::Monitor::start(move |v| stat_tx.unbounded_send(v).is_ok());
        cx.spawn(async move |ws: WeakEntity<Workspace>, cx: &mut AsyncApp| {
            while let Some(v) = stat_rx.next().await {
                let alive = ws.update(cx, |ws, cx| {
                    for (id, shown) in v {
                        if let Some(p) = ws.panes.get_mut(&id) {
                            p.stat = shown;
                        }
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        let (git_tx, mut git_rx) = futures::channel::mpsc::unbounded::<Vec<(u32, Option<String>)>>();
        let git = nook::git::Watcher::start(move |v| git_tx.unbounded_send(v).is_ok());
        cx.spawn(async move |ws: WeakEntity<Workspace>, cx: &mut AsyncApp| {
            while let Some(v) = git_rx.next().await {
                let alive = ws.update(cx, |ws, cx| {
                    for (id, branch) in v {
                        if let Some(p) = ws.panes.get_mut(&id) {
                            p.branch = branch.clone();
                            let space = ws.tabs.iter().find(|t| t.id == p.tab).map(|t| t.ws.clone());
                            match (space, branch) {
                                (Some(s), Some(b)) => {
                                    ws.ws_branch.insert(s, b);
                                }
                                // .git went away: no branch to keep for it.
                                (Some(s), None) => {
                                    ws.ws_branch.remove(&s);
                                }
                                _ => {}
                            }
                        }
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();

        let activation = cx.observe_window_activation(window, |ws, window, cx| ws.activation_changed(window, cx));
        let mut ws = Workspace {
            tabs: Vec::new(),
            active: None,
            mru: Vec::new(),
            panes: HashMap::new(),
            next_id: 1,
            m: settings::metrics_for(&loaded.config.terminal, 0., &fonts, window),
            fonts: (loaded.config.terminal.font_family.clone(), fonts),
            keymap: Keymap::compile(&loaded.config.keys),
            font_delta: 0.,
            view_opts: Rc::new(Cell::new(settings::view_opts(&loaded.config.terminal))),
            term_opts: settings::term_opts(&loaded.config.terminal),
            blink: Rc::new(Blink { on: Cell::new(true), typed: Cell::new(None) }),
            blinking: false,
            front: false,
            flashed: None,
            opened_links: Vec::new(),
            body: Rc::new(Cell::new(None)),
            cards: Rc::default(),
            drag: None,
            stage: Cell::new(0),
            first_tab: Cell::new(0),
            reveal: Cell::new(true),
            procmon,
            git,
            start_dir: start_dir.clone(),
            cwd_override: None,
            spaces: saved.spaces,
            active_ws: saved.active,
            ws_tab: HashMap::new(),
            sidebar_wide: saved.sidebar_expanded,
            tracks: tracks::Panel::new(loaded.config.orchestration.show_tracks),
            orch: orchestration::Orch::new(&loaded.config.orchestration),
            save_pending: false,
            ws_file_unreadable,
            settings_seen: None,
            theme_on_disk: loaded.config.theme.clone(),
            picking: false,
            clock_running: false,
            clock_waiting: false,
            save_task: None,
            ws_branch: HashMap::new(),
            reconcile_branch_later: None,
            agent_due: None,
            elapsed_due: None,
            agent_timer: None,
            elapsed_timer: None,
            body_wide: Rc::default(),
            shell,
            shell_setup,
            shell_follows,
            switch: Default::default(),
            accounts: account_list,
            selected: nook::accounts::load_selected(),
            overriding: nook::accounts::overriding_keys(std::env::vars()),
            account_warnings: Default::default(),
            run_id: format!("{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis())),
            home_focus: cx.focus_handle(),
            _activation: activation,
            drawn: false,
            shown_title: String::new(),
            rename: None,
            tab_drag: None,
            tab_boxes: Rc::default(),
            more_box: Rc::default(),
            find: None,
            find_last: find::Last::default(),
            find_recount: false,
            usage: Vec::new(),
            // A test run's fake list (none is read in a test).
            headroom_usage: crate::smoke::name()
                .and(nook::paths::env("NOOK_SMOKE_USAGE"))
                .and_then(|v| serde_json::from_str(&v.to_string_lossy()).ok())
                .unwrap_or_default(),
            resets: Vec::new(),
            resetting: None,
            reset_keys: HashMap::new(),
            readers,
            usage_due: None,
            usage_timer: None,
            backdrop: Default::default(),
            palette: None,
            theme_panel: None,
            sliders: Default::default(),
            settings_win: None,
            chat: None,
            pipe: None,
            settings_last: "general",
            pending_keys: Default::default(),
            theme_save_n: 0,
            colour_rev: 0,
            chip_list: false,
            chip_list_at: Rc::new(Cell::new(None)),
            launch_account: None,
            menu: None,
            menu_generation: 0,
            modal: None,
            modal_focus: cx.focus_handle(),
            modal_at: overlays::Choice::Yes,
            programs: None,
            programs_read: 0,
            stat_boxes: Rc::default(),
            closed_jobs: Vec::new(),
            unanswered: Vec::new(),
            closing_programs: false,
            toasts: Vec::new(),
            next_toast: 1,
            close_ok: false,
            config: loaded.config.clone(),
        };
        ws.show_usage(cx);
        ws.apply_theme(window, cx);
        // mode = "system": Windows switching dark/light changes the colours at once.
        cx.observe_window_appearance(window, |ws, window, cx| ws.apply_theme(window, cx)).detach();
        ws.activation_changed(window, cx);
        // Settings that could not be used: up to four, in a notice (mine's app.js); saved again: applied at once.
        let problems: Vec<String> = loaded.warnings.iter().chain(&ws.keymap.problems).cloned().collect();
        ws.warn(&problems, cx);
        ws.watch_settings(window, cx);
        // A test run starts with a tab (mine's smokes do too); a normal start is the home screen (user 12/13).
        if crate::smoke::name().is_some() {
            ws.new_tab(window, cx);
        } else {
            window.focus(&ws.home_focus, cx);
        }
        ws
    }

    fn in_front(window: &Window) -> bool {
        window.is_window_active() || crate::smoke::name().is_some()
    }

    fn activation_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let front = Self::in_front(window);
        self.front = front;
        if front {
            // Back in front: the tab shown is seen (its bell mark goes, mine), and the cursor blinks again.
            if let Some(i) = self.active
                && std::mem::take(&mut self.tabs[i].bell)
            {
                cx.notify();
            }
            self.start_blink(window, cx);
            self.start_clock(window, cx);
            if let Some(id) = self.focused() {
                self.agent_seen(id, window, cx);
            }
        }
        // Minutes next to agents' states run only in front; back in front they catch up.
        self.schedule_elapsed(window, cx);
        if !front {
            self.stop_clock();
            // A menu or a tab being dragged does not outlive the window going to the back (mine's blur); nor a held
            // scrollbar slider.
            self.menu = None;
            self.tab_drag = None;
            for p in self.panes.values() {
                p.view.update(cx, |v, cx| v.window_left(cx));
            }
            cx.notify();
        }
        self.procmon.set_active(front);
        self.git.set_active(front);
        self.tracks_sync(cx);
        // The window going behind another (or back): the pane with the keyboard tells a program that asked (1004).
        if let Some(v) = self.focused().and_then(|id| self.view(id))
            && v.read(cx).focus_handle().is_focused(window)
        {
            let on = window.is_window_active();
            v.update(cx, |v, _| v.report_focus(on));
        }
        // The cursor dims when the window is not in front: the panes on screen draw again.
        self.notify_visible(cx);
    }

    fn notify_visible(&self, cx: &mut Context<Self>) {
        for p in self.panes.values().filter(|p| p.visible.load(Ordering::Acquire)) {
            p.view.update(cx, |_, cx| cx.notify());
        }
    }

    /// Where new shells start (the branch smoke points it at the repository it made).
    pub fn set_start_dir(&mut self, dir: PathBuf) {
        self.cwd_override = Some(dir);
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        self.active.and_then(|i| self.tabs.get(i))
    }

    pub fn focused(&self) -> Option<PaneId> {
        self.active_tab().map(|t| t.focus)
    }

    /// The panes of the tab shown, in its layout's order (a smoke looks at each).
    pub fn active_panes(&self) -> Vec<PaneId> {
        self.active_tab().map_or_else(Vec::new, |t| t.root.pane_ids())
    }

    pub fn engine(&self, id: PaneId) -> Option<Arc<Engine>> {
        self.panes.get(&id).map(|p| Arc::clone(&p.engine))
    }

    pub fn view(&self, id: PaneId) -> Option<Entity<TerminalView>> {
        self.panes.get(&id).map(|p| p.view.clone())
    }

    fn tab_index(&self, tab_id: u32) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == tab_id)
    }

    /// The grid a new shell gets in `r` (a share of the pane area): the console starts at its real size.
    fn spawn_size(&self, r: Rect, window: &Window) -> crate::term_engine::Size {
        // On home the pane area is not drawn, and after the sidebar changed width it was drawn at the old one: then the
        // window less the sidebar.
        let drawn = if self.active.is_some() && self.body_wide.get() == (self.sidebar_wide, self.right_open()) { self.body.get() } else { None };
        let (bw, bh) = match drawn {
            Some(b) => (f32::from(b.size.width), f32::from(b.size.height)),
            None => {
                // Not drawn yet: the window less the sidebar.
                let v = window.viewport_size();
                let side = if self.sidebar_wide { 276. } else { 40. };
                let right = self.right_width(f32::from(v.width));
                let right = if right > 0. { right + 8. } else { 0. };
                (f32::from(v.width) - 8. - side - right, f32::from(v.height) - crate::chrome::TITLE_H)
            }
        };
        self.m.grid_for(bw * r.w - 8., bh * r.h - 8. - HEAD_H)
    }

    fn create_pane(&mut self, tab_id: u32, r: Rect, kind: Kind, window: &mut Window, cx: &mut Context<Self>) -> Option<PaneId> {
        self.create_pane_resuming(tab_id, r, kind, None, window, cx)
    }

    /// A new pane; an agent with `resume` (a session id and its folder) picks that conversation up again.
    fn create_pane_resuming(&mut self, tab_id: u32, r: Rect, kind: Kind, resume: Option<(&str, &str)>, window: &mut Window, cx: &mut Context<Self>) -> Option<PaneId> {
        if self.panes.values().filter(|p| p.ended.is_none()).count() >= MAX_LIVE {
            crate::log(&format!("pane refused: {MAX_LIVE} open"));
            self.notice(format!("한 번에 {MAX_LIVE}개까지 열 수 있습니다"), cx);
            return None;
        }
        let id = self.next_id;
        self.next_id += 1;
        let visible = Arc::new(AtomicBool::new(false));
        let hidden_sent = Arc::new(AtomicBool::new(false));
        let title_slot: Arc<std::sync::Mutex<Option<String>>> = Arc::new(std::sync::Mutex::new(None));
        let pending = Arc::new(AtomicBool::new(false));
        let want_output = Arc::new(AtomicBool::new(kind != Kind::Shell));
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<Ev>();
        let sink: Sink = {
            let (visible, hidden_sent, pending, want) = (Arc::clone(&visible), Arc::clone(&hidden_sent), Arc::clone(&pending), Arc::clone(&want_output));
            let last_title: std::sync::Mutex<Option<(bool, String)>> = std::sync::Mutex::new(None);
            let slot = Arc::clone(&title_slot);
            Arc::new(move |ev| {
                let send = match ev {
                    Ev::Output if visible.load(Ordering::Acquire) => !pending.swap(true, Ordering::AcqRel),
                    // Off screen: only the first output (the tab's unread mark) wakes the UI thread, and an agent's
                    // output when its state needs to hear of it (a check to arm).
                    Ev::Output => !hidden_sent.swap(true, Ordering::AcqRel) | want.swap(false, Ordering::SeqCst),
                    // Off screen, a spinner turning (⠋ Working, ⠙ Working …) is not news: only a change of words or
                    // spinner on/off is sent.
                    Ev::Title(ref t) => {
                        // The slot first, then whether it shows (SeqCst with the tab switch, which sets it shown and
                        // then reads the slot): either the event goes out or the switch reads this title.
                        *slot.lock().unwrap() = t.clone();
                        let key = title_key(t.as_deref());
                        let mut last = last_title.lock().unwrap();
                        let send = visible.load(Ordering::SeqCst) || last.as_ref() != Some(&key);
                        *last = Some(key);
                        send
                    }
                    _ => true,
                };
                if send {
                    let _ = tx.unbounded_send(ev);
                }
            })
        };
        let size = self.spawn_size(r, window);
        let ws = self.tabs.iter().find(|t| t.id == tab_id).map_or_else(|| self.active_ws.clone(), |t| t.ws.clone());
        let dir = match resume {
            // The session's own folder (its transcript is kept under it), if it is still there.
            Some((_, cwd)) if !cwd.is_empty() && Path::new(cwd).is_dir() => Some(PathBuf::from(cwd)),
            _ => self.folder_for(&ws),
        };
        // An agent starts directly (no shell around it, its process tree ends with the pane); one that cannot be found
        // or started says so in its pane, which Enter closes (mine).
        let line = match kind {
            Kind::Shell => Ok(String::new()),
            // A test run starts only the fake agents its runner names (NOOK_AGENT_CMD_*), never the installed tools.
            _ if crate::smoke::name().is_some() && nook::paths::env(kind.override_var()).is_none() => Err(format!("시험 실행에서는 {}를 열지 않습니다", kind.label())),
            _ => nook::agents::command_line_with(kind, &resume.map(|(session, _)| format!("--resume {session}")).unwrap_or_default()),
        };
        let mut shown = accounts::PaneAccounts::default();
        let launch = line.map(|agent_line| {
            let (env, setup_follows, acc) = self.launch_for(id, &ws, kind, cx);
            shown = acc;
            if kind == Kind::Shell {
                // PowerShell: the test run's setup and the account hook in one -Command (mine's spawn).
                let mut sh = self.shell.clone();
                let setup: Vec<&str> = [self.shell_setup.as_str(), if setup_follows { nook::accounts::SHELL_SETUP } else { "" }].into_iter().filter(|s| !s.is_empty()).collect();
                if !setup.is_empty() {
                    sh.args.extend(["-NoExit".to_string(), "-Command".to_string(), setup.join("; ")]);
                }
                // A test run's shells end with it whatever happens (a plain quit could leave them running).
                Launch { command_line: sh.command_line(), cwd: dir.clone(), env: Some(env), kill_tree: crate::smoke::name().is_some() }
            } else {
                Launch { command_line: agent_line, cwd: dir.clone(), env: Some(env), kill_tree: true }
            }
        });
        let started = launch.and_then(|l| Engine::spawn(l, size, self.term_opts, sink).map_err(|e| e.to_string()));
        let (engine, failed) = match started {
            Ok(e) => (Arc::new(e), false),
            Err(e) => {
                crate::log(&format!("{kind:?} did not start: {e}"));
                let who = if kind == Kind::Shell { "셸을 " } else { "" };
                let text = format!("\x1b[31m{who}못 열었습니다: {e}\x1b[0m\r\n\x1b[90m[Enter로 닫기]\x1b[0m");
                (Arc::new(Engine::failed(&text, size, self.term_opts)), true)
            }
        };
        if crate::smoke::name().is_some() && !failed {
            crate::smoke::shell_pid(engine.pid());
        }
        let (opts, blink) = (Rc::clone(&self.view_opts), Rc::clone(&self.blink));
        let view = cx.new(|cx| TerminalView::new(Arc::clone(&engine), self.m.clone(), opts, blink, window, cx));
        let close = cx.subscribe_in(&view, window, move |ws, _, _: &CloseRequest, window, cx| ws.close_pane(id, window, cx));
        let menu = cx.subscribe_in(&view, window, move |ws, _, ev: &MenuRequest, window, cx| ws.pane_menu(id, ev.0, window, cx));
        let paste = cx.subscribe_in(&view, window, move |ws, _, ev: &PasteRequest, window, cx| ws.ask_paste(id, ev.0.clone(), window, cx));
        let link = cx.subscribe_in(&view, window, move |ws, _, ev: &OpenLink, _, cx| ws.open_link(&ev.0, cx));
        let typed = cx.subscribe_in(&view, window, move |ws, _, ev: &Typed, window, cx| ws.pane_typed(id, &ev.0, window, cx));
        // A selection made by hand while the find bar is on this pane: its count again (no longer "1/2").
        let selected = cx.subscribe_in(&view, window, move |ws, _, _: &crate::terminal_view::Selected, _, cx| {
            if ws.find.as_ref().is_some_and(|f| f.pane == id) {
                ws.recount_later(cx);
            }
        });
        cx.spawn_in(window, async move |ws: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
            while let Some(ev) = rx.next().await {
                // Through the window (a closed pane hands keyboard focus to the one left).
                let r = cx.update(|window, app| ws.update(app, |ws, cx| ws.pane_event(id, ev, window, cx)));
                if !matches!(r, Ok(Ok(()))) {
                    break;
                }
            }
        })
        .detach();
        let branch = dir.as_deref().and_then(nook::git::branch);
        if let Some(d) = &dir {
            self.git.add(id, d.clone(), branch.clone());
            match &branch {
                Some(b) => {
                    self.ws_branch.insert(ws.clone(), b.clone());
                }
                // Its folder has no branch now: the one remembered from earlier goes unless an open pane still has one.
                None => {
                    let others = self.tabs.iter().filter(|t| t.ws == ws).flat_map(|t| t.root.pane_ids()).any(|p| self.panes.get(&p).is_some_and(|p| p.branch.is_some()));
                    if !others {
                        self.ws_branch.remove(&ws);
                    }
                }
            }
        }
        self.panes.insert(
            id,
            Pane {
                id,
                tab: tab_id,
                view,
                engine,
                folder: dir.as_deref().and_then(titlebar::folder_name),
                dir: dir.as_ref().map(|d| d.display().to_string()),
                branch,
                stat: None,
                title: String::new(),
                ended: failed.then_some(1),
                kind,
                accounts: shown,
                agent: (kind != Kind::Shell).then(|| {
                    let mut a = AgentState::new(kind, crate::agent_state::now_ms());
                    if failed {
                        a.exited(crate::agent_state::now_ms());
                    }
                    a
                }),
                visible,
                hidden_sent,
                title_slot,
                seen_gen: 0,
                keys: 0,
                draft: false,
                agent_pid: None,
                note: None,
                session: None,
                note_looked: None,
                note_last: None,
                note_misses: 0,
                probed: None,
                enters: 0,
                probe_waiting: false,
                probe_soon: false,
                want_output,
                pending,
                _close: close,
                _menu: menu,
                _paste: paste,
                _link: link,
                _typed: typed,
                _selected: selected,
            },
        );
        Some(id)
    }

    fn pane_event(&mut self, id: PaneId, ev: Ev, window: &mut Window, cx: &mut Context<Self>) {
        // A Claude tab whose session just left for another account: it comes back in place under that one.
        if matches!(ev, Ev::Ended(_)) && self.switch.moving(id) && self.panes.get(&id).is_some_and(|p| p.kind == Kind::Claude) {
            return self.moved_out(id, window, cx);
        }
        // An agent's state hears of it first (agents.rs).
        match &ev {
            Ev::Output => self.agent_output(id, window, cx),
            // The state goes by each title in order (a spinner, then not: work done); the tab shows the latest (slot).
            Ev::Title(t) => {
                // A shell whose title changed may have started Claude Code (shell_agents.rs).
                self.probe_shell(id, window, cx);
                self.agent_title(id, t.as_deref().unwrap_or(""), window, cx)
            }
            // An agent's bell is a hint for its state only; a shell's marks the tab (mine's panes.js).
            Ev::Bell if self.panes.get(&id).is_some_and(|p| p.agent.is_some()) => return self.agent_bell(id, window, cx),
            Ev::Bell => {}
            // A shell that ended is no agent's any more (its Claude Code ended before it).
            Ev::Ended(_) if self.panes.get(&id).is_some_and(|p| p.agent_pid.is_some()) => self.drop_shell_agent(id, cx),
            Ev::Ended(_) => self.agent_exit(id, window, cx),
            Ev::Clipboard(_) => {}
        }
        let Some(p) = self.panes.get_mut(&id) else { return };
        match ev {
            Ev::Output => {
                p.pending.store(false, Ordering::Release);
                if p.visible.load(Ordering::Acquire) {
                    // A hidden-time report that crossed a tab switch: the next hidden period reports again.
                    p.hidden_sent.store(false, Ordering::Release);
                    p.view.update(cx, |v, cx| {
                        v.refresh_hover(window, cx);
                        cx.notify();
                    });
                    if self.find.as_ref().is_some_and(|f| f.pane == id) {
                        self.recount_later(cx);
                    }
                    return;
                }
                let tab = p.tab;
                if let Some(i) = self.tab_index(tab)
                    && !self.tabs[i].unread
                {
                    self.tabs[i].unread = true;
                    cx.notify();
                }
            }
            Ev::Title(_) => {
                p.title = p.title_slot.lock().unwrap().clone().unwrap_or_default();
                cx.notify();
            }
            Ev::Bell => {
                // Marks its tab when that is not the one in front, or the window is behind others (mine); with
                // bell_flash on, the taskbar button flashes while the window is behind (once in 3 s at most).
                let tab = p.tab;
                if (self.active_tab().is_none_or(|t| t.id != tab) || !window.is_window_active())
                    && let Some(i) = self.tab_index(tab)
                {
                    self.tabs[i].bell = true;
                    cx.notify();
                }
                let recent = self.flashed.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(3));
                if self.config.terminal.bell_flash && !window.is_window_active() && !recent {
                    self.flashed = Some(std::time::Instant::now());
                    window.request_attention();
                }
            }
            Ev::Clipboard(text) => {
                // OSC 52 from a program (tmux, vim ...), allowed by settings (the terminal drops it otherwise).
                if !text.is_empty() {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                }
            }
            Ev::Ended(code) => {
                let rule = self.config.terminal.close_on_exit.as_str();
                let close = rule == "always" || (rule != "never" && code == 0);
                if close {
                    self.close_pane(id, window, cx);
                    return;
                }
                p.ended = Some(code);
                p.stat = None;
                p.engine.print(&format!("\r\n\x1b[90m[종료됨 {code} · Enter로 닫기]\x1b[0m\r\n"));
                p.view.update(cx, |v, cx| {
                    v.end_composition();
                    cx.notify();
                });
                self.update_watchers();
                cx.notify();
            }
        }
    }

    /// Opens a tab with one shell and shows it.
    pub fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<PaneId> {
        self.new_tab_kind(Kind::Shell, window, cx)
    }

    /// Opens a tab running `kind` (a shell or an agent) and shows it.
    pub fn new_tab_kind(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) -> Option<PaneId> {
        if self.ws_indices().len() >= MAX_TABS {
            crate::log(&format!("tab refused: {MAX_TABS} open in the workspace"));
            self.notice(format!("한 작업 공간의 탭은 {MAX_TABS}개까지입니다"), cx);
            return None;
        }
        let tab_id = self.next_id;
        self.next_id += 1;
        let id = self.create_pane(tab_id, UNIT, kind, window, cx)?;
        let ws = self.active_ws.clone();
        self.tabs.push(Tab { id: tab_id, root: Node::Pane(id), focus: id, unread: false, bell: false, name: None, ws });
        self.activate(Some(self.tabs.len() - 1), window, cx);
        Some(id)
    }

    /// Splits the focused pane: a new shell after it (right for Row, below for Col).
    pub fn split_focused(&mut self, dir: Dir, window: &mut Window, cx: &mut Context<Self>) -> Option<PaneId> {
        let i = self.active?;
        let (tab_id, focus) = (self.tabs[i].id, self.tabs[i].focus);
        self.split_pane(tab_id, focus, dir, window, cx)
    }

    fn split_pane(&mut self, tab_id: u32, at: PaneId, dir: Dir, window: &mut Window, cx: &mut Context<Self>) -> Option<PaneId> {
        self.split_pane_kind(tab_id, at, dir, Kind::Shell, window, cx)
    }

    /// Splits pane `at`: a new `kind` after it (an agent beside the focused pane: Shift on a start button).
    pub fn split_pane_kind(&mut self, tab_id: u32, at: PaneId, dir: Dir, kind: Kind, window: &mut Window, cx: &mut Context<Self>) -> Option<PaneId> {
        let i = self.tab_index(tab_id)?;
        if self.tabs[i].root.pane_ids().len() >= MAX_PANES_PER_TAB {
            crate::log(&format!("split refused: {MAX_PANES_PER_TAB} panes in the tab"));
            self.notice(format!("한 탭의 칸은 {MAX_PANES_PER_TAB}개까지입니다"), cx);
            return None;
        }
        let r = self.tabs[i].root.rects(UNIT).into_iter().find(|(p, _)| *p == at)?.1;
        let half = match dir {
            Dir::Row => Rect { w: r.w / 2., ..r },
            Dir::Col => Rect { h: r.h / 2., ..r },
        };
        let id = self.create_pane(tab_id, half, kind, window, cx)?;
        let t = &mut self.tabs[i];
        t.root = t.root.split(at, dir, id);
        if self.active == Some(i) {
            self.panes[&id].visible.store(true, Ordering::Release);
        }
        self.focus_pane(id, window, cx);
        self.update_watchers();
        cx.notify();
        Some(id)
    }

    /// Shows tab `i` (its workspace comes to the front with it); None: the home screen of the workspace in front.
    pub fn activate(&mut self, i: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        // A shell's Claude Code that ended without a word on screen shows as a shell again when tabs change.
        self.sweep_shell_agents(window, cx);
        let i = i.filter(|&i| i < self.tabs.len());
        if let Some(i) = i
            && self.tabs[i].ws != self.active_ws
        {
            self.active_ws = self.tabs[i].ws.clone();
            self.save_soon(cx);
        }
        // Home keeps the tab remembered (back to it on returning to the workspace; mine).
        if let Some(i) = i {
            self.ws_tab.insert(self.active_ws.clone(), self.tabs[i].id);
            self.stop_clock();
        }
        let shown: Vec<PaneId> = i.map(|i| self.tabs[i].root.pane_ids()).unwrap_or_default();
        for p in self.panes.values() {
            let on = shown.contains(&p.id);
            let was = p.visible.swap(on, Ordering::SeqCst);
            if on != was {
                p.hidden_sent.store(false, Ordering::Release);
            }
            if on && !was {
                // Output that came while hidden is in the grid but not drawn: draw it now.
                p.view.update(cx, |v, cx| {
                    v.shown_again();
                    cx.notify();
                });
            }
        }
        for id in &shown {
            self.show_held_title(*id);
        }
        // The menu goes with a tab switch; the find bar too when its pane is not in the tab shown (mine).
        self.menu = None;
        self.programs = None;
        if self.find.as_ref().is_some_and(|f| !shown.contains(&f.pane)) {
            self.forget_find(cx);
        }
        self.active = i;
        self.drag = None;
        // A tab being dragged in the strip stays where it is (the strip now shows other tabs).
        self.tab_drag = None;
        self.reveal.set(true);
        if let Some(i) = i {
            let t = &mut self.tabs[i];
            (t.unread, t.bell) = (false, false);
            let id = t.id;
            self.mru.retain(|&x| x != id);
            self.mru.insert(0, id);
            self.focus_active(window, cx);
        } else {
            window.focus(&self.home_focus, cx);
            self.start_clock(window, cx);
        }
        self.update_watchers();
        cx.notify();
    }

    /// Shows the tab with id `tab_id` (gone already: nothing).
    pub fn activate_id(&mut self, tab_id: u32, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.tab_index(tab_id) {
            self.activate(Some(i), window, cx);
        }
    }

    pub fn focus_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The palette open: the keyboard stays in its box (a pane closing behind it must not take it).
        if let Some(h) = self.palette_focus(cx).or_else(|| self.settings_field_focus(window, cx)).or_else(|| self.settings_focus(cx)) {
            window.focus(&h, cx);
            // Home under it (its last tab closed): its clock still runs.
            if self.focused().is_none() {
                self.start_clock(window, cx);
            }
            return;
        }
        let focused = self.focused();
        match focused.and_then(|id| self.view(id)) {
            Some(view) => {
                let handle = view.read(cx).focus_handle().clone();
                window.focus(&handle, cx);
                // Looked at: an agent's "끝남" is read, its notice goes.
                if let Some(id) = focused {
                    self.agent_seen(id, window, cx);
                }
            }
            None => {
                window.focus(&self.home_focus, cx);
                // Home came up (its last tab closed): its clock.
                self.start_clock(window, cx);
            }
        }
        self.start_blink(window, cx);
    }

    /// The keyboard back to the active pane after something ended (a shell, a drag), unless a question box or a text
    /// box has it: what ends behind them must not take it (Astra 12/14).
    fn refocus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_none() && !self.typing(window, cx) && !self.pipe_list_focused(window) {
            self.focus_active(window, cx);
        } else if self.active.is_none() {
            // Home came up behind a box that keeps the keyboard: its clock runs all the same.
            self.start_clock(window, cx);
        }
    }

    pub fn focus_pane(&mut self, id: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        // A pane or tab already gone (a click on the frame before it closed): the tab in front keeps the focus.
        let Some(i) = self.panes.get(&id).and_then(|p| self.tab_index(p.tab)) else {
            return self.focus_active(window, cx);
        };
        if self.active != Some(i) {
            // A click on a tab that was just switched away from (its frame still on screen): gpui gave that
            // terminal the keyboard focus; the tab in front takes it back.
            self.focus_active(window, cx);
            return;
        }
        let before = self.tabs[i].focus;
        self.tabs[i].focus = id;
        self.focus_active(window, cx);
        for p in [before, id] {
            if let Some(v) = self.view(p) {
                v.update(cx, |_, cx| cx.notify());
            }
        }
        cx.notify();
    }

    /// Closes pane `id` (its shell with it); a tab without panes closes.
    pub fn close_pane(&mut self, id: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        let was_active = self.panes.get(&id).is_some_and(|p| self.active_tab().is_some_and(|t| t.id == p.tab));
        self.close_pane_quiet(id, cx);
        if was_active || self.active.is_none() {
            self.refocus(window, cx);
        }
    }

    /// Closes pane `id`; keyboard focus is the caller's to move.
    fn close_pane_quiet(&mut self, id: PaneId, cx: &mut Context<Self>) {
        if self.find.as_ref().is_some_and(|f| f.pane == id) {
            self.forget_find(cx);
        }
        self.drop_menu_of(id);
        self.note_programs(&[id]);
        let Some(p) = self.panes.remove(&id) else { return };
        p.engine.close();
        self.left_behind(&p, cx);
        self.git.remove(id);
        self.agent_gone(id, cx);
        self.switch_forget(id);
        let Some(i) = self.tab_index(p.tab) else { return };
        let ws = self.tabs[i].ws.clone();
        self.reconcile_branch_later = Some(ws);
        // The focus goes to a neighbour, left first, then up, right, down (mine's ui/panes.js).
        let old = &self.tabs[i].root;
        let next = (self.tabs[i].focus == id)
            .then(|| [Side::Left, Side::Up, Side::Right, Side::Down].into_iter().find_map(|s| old.neighbor(id, s)))
            .flatten();
        match self.tabs[i].root.remove(id) {
            Some(root) => {
                let t = &mut self.tabs[i];
                if t.focus == id {
                    t.focus = next.unwrap_or_else(|| root.pane_ids()[0]);
                }
                t.root = root;
                if self.active == Some(i) {
                    let focus = self.tabs[i].focus;
                    if let Some(v) = self.view(focus) {
                        v.update(cx, |_, cx| cx.notify());
                    }
                }
            }
            None => self.remove_tab(i, cx),
        }
        if let Some(ws) = self.reconcile_branch_later.take() {
            self.reconcile_branch(&ws);
        }
        self.update_watchers();
        cx.notify();
    }

    /// Closes tab `i` and every shell in it.
    pub fn close_tab(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.get(i) else { return };
        if self.find.as_ref().is_some_and(|f| t.root.pane_ids().contains(&f.pane)) {
            self.forget_find(cx);
        }
        let ids = self.tabs[i].root.pane_ids();
        self.note_programs(&ids);
        for id in ids {
            if let Some(p) = self.panes.remove(&id) {
                p.engine.close();
                self.left_behind(&p, cx);
                self.git.remove(id);
                self.agent_gone(id, cx);
                self.switch_forget(id);
            }
        }
        let ws = self.tabs[i].ws.clone();
        self.remove_tab(i, cx);
        self.reconcile_branch(&ws);
        // The keyboard back to the tab in front, unless a box elsewhere (side chat, find) has it.
        self.refocus(window, cx);
        self.update_watchers();
        cx.notify();
    }

    /// Takes tab `i` out of the strip; showing the one shown before it (or home when none is left).
    fn remove_tab(&mut self, i: usize, cx: &mut Context<Self>) {
        let gone = self.tabs.remove(i).id;
        self.mru.retain(|&x| x != gone);
        if self.rename.as_ref().is_some_and(|r| r.tab == gone) {
            self.rename = None;
        }
        if self.tab_drag.as_ref().is_some_and(|d| d.tab == gone) {
            self.tab_drag = None;
        }
        // A workspace that remembered this tab (closed from home, or in the background) remembers the one used before
        // it there (else the first would come back on returning to it).
        let owners: Vec<String> = self.ws_tab.iter().filter(|(_, t)| **t == gone).map(|(w, _)| w.clone()).collect();
        for w in owners {
            match self.mru.iter().copied().find(|id| self.tab_index(*id).is_some_and(|j| self.tabs[j].ws == w)) {
                Some(id) => {
                    self.ws_tab.insert(w, id);
                }
                None => {
                    self.ws_tab.remove(&w);
                }
            }
        }
        let Some(a) = self.active else { return };
        if a == i {
            // Another tab comes to the front: a menu opened over the old one goes (as on any tab switch).
            self.menu = None;
            // The tab shown before it in the same workspace, else a neighbour there, else that workspace's home.
            let ws = self.active_ws.clone();
            let in_ws = |j: &usize| self.tabs[*j].ws == ws;
            let back = self
                .mru
                .iter()
                .find_map(|&id| self.tab_index(id).filter(in_ws))
                .or_else(|| (0..i.min(self.tabs.len())).rev().find(in_ws))
                .or_else(|| (i..self.tabs.len()).find(in_ws));
            match back {
                Some(b) => {
                    let id = self.tabs[b].id;
                    self.ws_tab.insert(ws.clone(), id);
                }
                None => {
                    self.ws_tab.remove(&ws);
                }
            }
            self.active = back;
            self.reveal.set(true);
            if let Some(b) = back {
                let shown = self.tabs[b].root.pane_ids();
                let id = self.tabs[b].id;
                self.mru.retain(|&x| x != id);
                self.mru.insert(0, id);
                (self.tabs[b].unread, self.tabs[b].bell) = (false, false);
                for p in self.panes.values() {
                    if shown.contains(&p.id) {
                        if !p.visible.swap(true, Ordering::SeqCst) {
                            p.view.update(cx, |v, _| v.shown_again());
                        }
                        p.hidden_sent.store(false, Ordering::Release);
                    }
                }
                for id in shown {
                    self.show_held_title(id);
                }
            }
        } else if a > i {
            self.active = Some(a - 1);
        }
    }

    /// The CPU sampler watches the panes on screen; the branch reads every pane.
    fn update_watchers(&self) {
        let roots = self
            .active_tab()
            .map(|t| t.root.pane_ids())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|id| self.panes.get(&id))
            .filter(|p| p.ended.is_none())
            .filter_map(|p| p.engine.job().map(|j| (p.id, j)))
            .collect();
        self.procmon.set_roots(roots);
    }

    /// After every key/menu action: notify views whose focus ring may have changed. Used by smokes too.
    pub fn run(&mut self, a: Action, window: &mut Window, cx: &mut Context<Self>) {
        // Tab keys go round the workspace in front.
        let idx = self.ws_indices();
        let n = idx.len();
        let pos = self.active.and_then(|a| idx.iter().position(|&i| i == a));
        match a {
            Action::NewTab => {
                self.new_tab(window, cx);
            }
            Action::ClosePane => {
                if let Some(id) = self.focused() {
                    self.close_pane(id, window, cx);
                }
            }
            Action::NextTab if n > 0 => {
                // From home, the first tab; home is not in the cycle (mine).
                let next = pos.map_or(0, |p| (p + 1) % n);
                self.activate(Some(idx[next]), window, cx);
            }
            Action::PrevTab if n > 0 => {
                let prev = pos.map_or(n - 1, |p| (p + n - 1) % n);
                self.activate(Some(idx[prev]), window, cx);
            }
            Action::Tab(k) if n > 0 => {
                let p = if k == 9 { n - 1 } else { k - 1 };
                if p < n {
                    self.activate(Some(idx[p]), window, cx);
                }
            }
            Action::ToggleSidebar => self.toggle_sidebar(window, cx),
            Action::Theme => self.toggle_theme_panel(window, cx),
            Action::Palette(all) => self.toggle_palette(all, window, cx),
            Action::ToggleChat => self.toggle_chat(None, window, cx),
            Action::TogglePipeline => self.toggle_pipeline(None, window, cx),
            Action::ToggleTracks => self.toggle_tracks(window, cx),
            Action::NewAgent(kind) => {
                self.new_tab_kind(kind, window, cx);
            }
            Action::Settings => self.open_settings(None, window, cx),
            Action::SplitRight => {
                self.split_focused(Dir::Row, window, cx);
            }
            Action::SplitDown => {
                self.split_focused(Dir::Col, window, cx);
            }
            Action::Focus(side) => {
                if let Some(next) = self.active_tab().and_then(|t| t.root.neighbor(t.focus, side)) {
                    self.focus_pane(next, window, cx);
                }
            }
            Action::Resize(side) => {
                let min = self.pane_min();
                if let Some(i) = self.active {
                    let t = &mut self.tabs[i];
                    t.root = t.root.resize_within(t.focus, side, RESIZE_STEP, min);
                    cx.notify();
                }
            }
            Action::Home => self.activate(None, window, cx),
            Action::Find => {
                if let Some(id) = self.focused() {
                    self.open_find(id, window, cx);
                }
            }
            // mine: the shortcut list is the settings window's 단축키 (every action, each can be set there).
            Action::Shortcuts => self.open_settings(Some("keys"), window, cx),
            Action::Copy | Action::Paste => {
                if let Some(v) = self.focused().and_then(|id| self.view(id)) {
                    v.update(cx, |v, cx| if a == Action::Copy { v.copy(cx); } else { v.paste(cx); });
                }
            }
            Action::ScrollPageUp | Action::ScrollPageDown | Action::ScrollTop | Action::ScrollBottom => {
                use alacritty_terminal::grid::Scroll;
                let s = match a {
                    Action::ScrollPageUp => Scroll::PageUp,
                    Action::ScrollPageDown => Scroll::PageDown,
                    Action::ScrollTop => Scroll::Top,
                    _ => Scroll::Bottom,
                };
                if let Some(v) = self.focused().and_then(|id| self.view(id)) {
                    v.update(cx, |v, cx| v.scroll_by(s, window, cx));
                }
            }
            Action::FontBigger => self.set_font_delta(self.font_delta + 1., window, cx),
            Action::FontSmaller => self.set_font_delta(self.font_delta - 1., window, cx),
            Action::FontReset => self.set_font_delta(0., window, cx),
            Action::ResetTerminal => {
                if let Some(id) = self.focused() {
                    self.reset_pane(id, cx);
                }
            }
            _ => {}
        }
    }

    fn shortcut(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // The palette has the keys while it is open (its box types; ↑↓ Enter Tab Esc are its own); a question box
        // opened over it (closing the window) answers first.
        if self.palette.is_some() && self.modal.is_none() {
            if self.palette_key(ev, window, cx) {
                cx.stop_propagation();
            }
            return;
        }
        // The settings window the same: its fields type, its Esc and the shortcut recorder are its own.
        if self.settings_win.is_some() && self.modal.is_none() {
            if self.settings_key(ev, window, cx) {
                cx.stop_propagation();
            }
            return;
        }
        if self.theme_panel.is_some() && ev.keystroke.key == "escape" {
            cx.stop_propagation();
            return self.theme_panel_close(true, window, cx);
        }
        // Esc closes the menu, and goes no further (not to the shell; mine).
        if self.menu.is_some() && ev.keystroke.key == "escape" {
            cx.stop_propagation();
            return self.close_menu(window, cx);
        }
        if self.programs.is_some() && self.modal.is_none() && ev.keystroke.key == "escape" {
            cx.stop_propagation();
            return self.close_programs(cx);
        }
        if self.chip_list && ev.keystroke.key == "escape" {
            cx.stop_propagation();
            self.chip_list = false;
            cx.notify();
            return;
        }
        if self.modal.is_some() {
            return;
        }
        // A text box (tab name, find, the chat) has the keys: no shortcuts there but the chat's own toggle (mine's
        // app.js), and none while it composes a syllable.
        if self.typing(window, cx) {
            // Mid-syllable too: the box it leaves ends the syllable where it is (its blur).
            if self.keymap.find(&ev.keystroke) == Some(Action::ToggleChat) {
                cx.stop_propagation();
                self.toggle_chat(None, window, cx);
            }
            return;
        }
        let composing = self.focused().and_then(|id| self.view(id)).filter(|v| v.read(cx).is_composing());
        if let Some(view) = composing {
            // Mid-syllable: only a shortcut with Ctrl or Alt (the IME keeps the rest); the syllable goes to the shell
            // first.
            let k = &ev.keystroke;
            if !(k.modifiers.control || k.modifiers.alt) || self.keymap.find(k).is_none() {
                return;
            }
            view.update(cx, |v, cx| v.commit_composition(cx));
        }
        // Never in the middle of composing a syllable (the IME owns the keys then): checked above for the pane.
        if let Some(a) = self.keymap.find(&ev.keystroke) {
            cx.stop_propagation();
            self.run(a, window, cx);
        }
    }

    /// The keyboard is in one of the window's text boxes (a tab's name, the find bar).
    fn typing(&self, window: &Window, cx: &Context<Self>) -> bool {
        let r = self.rename.as_ref().is_some_and(|r| r.input.read(cx).focus_handle().is_focused(window));
        r || self.find.as_ref().is_some_and(|f| f.input.read(cx).focus_handle().is_focused(window)) || self.chat_typing(window, cx) || self.pipe_typing(window, cx)
    }

    /// Sets the ratio of the divider at `path` in the active tab (smokes drag through this too).
    pub fn set_ratio(&mut self, path: &[Step], ratio: f32, cx: &mut Context<Self>) {
        let min = self.pane_min();
        if let Some(i) = self.active {
            let t = &mut self.tabs[i];
            t.root = t.root.set_ratio_within(path, ratio, min);
            cx.notify();
        }
    }

    /// The least a pane keeps, as shares of the panes' area: its card's insets and head, and two rows of six
    /// columns (a divider drag or Alt+Shift+arrows stops there).
    fn pane_min(&self) -> (f32, f32) {
        let Some(b) = self.body.get() else { return (crate::layout::MIN_LEAF, crate::layout::MIN_LEAF) };
        let (w, h) = (f32::from(b.size.width).max(1.), f32::from(b.size.height).max(1.));
        let px_w = 8. + 6. * f32::from(self.m.cell_w);
        let px_h = 8. + HEAD_H + 2. * f32::from(self.m.line_h);
        ((px_w / w).clamp(crate::layout::MIN_LEAF, 0.45), (px_h / h).clamp(crate::layout::MIN_LEAF, 0.45))
    }

    /// A divider of tab `tab` pressed (a divider of a tab switched away from, still on screen, does nothing).
    fn divider_down(&mut self, tab: u32, d: &crate::layout::Divider, cx: &mut Context<Self>) {
        if self.active_tab().is_none_or(|t| t.id != tab) {
            return;
        }
        self.drag = Some(Drag { tab, path: d.path.clone(), dir: d.dir, bx: d.bx });
        cx.stop_propagation();
        cx.notify();
    }

    fn mouse_move(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.theme_drag_move(ev, window, cx) {
            return;
        }
        if self.tab_drag.is_some() {
            return self.tab_drag_move(ev, window, cx);
        }
        let Some(drag) = &self.drag else { return };
        if ev.pressed_button != Some(MouseButton::Left) || self.active_tab().is_none_or(|t| t.id != drag.tab) {
            // The button came up outside the window.
            return self.end_drag(window, cx);
        }
        let Some(b) = self.body.get() else { return };
        let (bx, by, bw, bh) = (f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height));
        let r = drag.bx;
        let ratio = match drag.dir {
            Dir::Row => (f32::from(ev.position.x) - bx - r.x * bw) / (r.w * bw),
            Dir::Col => (f32::from(ev.position.y) - by - r.y * bh) / (r.h * bh),
        };
        let path = drag.path.clone();
        self.set_ratio(&path, ratio, cx);
    }

    fn mouse_up(&mut self, _ev: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.theme_drag_end(window, cx);
        if self.tab_drag.is_some() {
            self.tab_drag_end(window, cx);
        }
        if self.drag.is_some() {
            self.end_drag(window, cx);
        }
    }

    fn end_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drag = None;
        self.refocus(window, cx);
        cx.notify();
    }

    fn tab_title(&self, t: &Tab) -> String {
        match &t.name {
            Some(n) => n.clone(),
            None => self.panes.get(&t.focus).map_or_else(|| titlebar::short_title(""), pane_title),
        }
    }

    fn strip_wheel(&mut self, ev: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.stage.get() < 4 {
            return;
        }
        let d = ev.delta.pixel_delta(px(20.));
        let dy = f32::from(d.y) + f32::from(d.x);
        let first = self.first_tab.get();
        // Scrolled by hand: the strip stays where it was put until the next tab switch.
        self.reveal.set(false);
        let next = if dy < 0. { first + 1 } else { first.saturating_sub(1) };
        self.first_tab.set(next.min(self.ws_indices().len().saturating_sub(1)));
        cx.notify();
    }
}

// ---- drawing ---------------------------------------------------------------------------------------------

/// A detail in a pane's head (folder, branch, account, CPU and memory): plain quiet text. As coloured pills, the same
/// in every pane, they stood out more than the title and the ring.
fn detail(text: String, color: u32) -> gpui::Div {
    // The one a narrow pane has room for only in part ends in …, not in half a letter.
    div()
        .flex_shrink(1.)
        .min_w_0()
        .h(px(20.))
        .px(px(3.))
        .line_height(px(20.))
        .text_size(px(12.))
        .text_color(hex(color))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(text)
}

/// The ring round the pane that takes the keys: clear while mine is in front, faint while another window is (where the
/// typing goes stays known). None with a single pane.
fn pane_ring(multi: bool, selected: bool, front: bool) -> Option<Hsla> {
    (multi && selected).then(|| hex(c().tile_accent).opacity(if front { 0.9 } else { 0.35 }))
}

/// What a button does, under a resting pointer (mine's title= on the same buttons, word for word).
pub(super) fn hint(text: &'static str) -> impl Fn(&mut Window, &mut gpui::App) -> gpui::AnyView + 'static {
    move |_, cx| cx.new(|_| Hint(text.into())).into()
}

/// `hint` with text made at the time (a title, a path, a key).
pub(super) fn hint_text(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut gpui::App) -> gpui::AnyView + 'static {
    let text: SharedString = text.into();
    move |_, cx| cx.new(|_| Hint(text.clone())).into()
}

/// The small card of `hint` (one line; passive, it never takes the mouse).
pub(super) struct Hint(pub SharedString);

impl Render for Hint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.))
            .py(px(4.))
            .rounded(px(7.))
            .bg(c().float())
            .shadow(overlays::raised())
            .font_family(ui_font())
            .text_size(px(12.))
            .text_color(hex(c().fg))
            .child(self.0.clone())
    }
}

fn icon_button(id: impl Into<gpui::ElementId>, glyph: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_none()
        .w(px(24.))
        .h(px(24.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(7.))
        .text_size(px(13.))
        .text_color(hex(c().tile_muted))
        .hover(|s| s.bg(c().tile_ink(0.08)).text_color(hex(c().tile_fg)))
        .child(glyph)
}

impl Workspace {
    /// `selected`: the tab's focused pane; `front`: mine is the window in front (it takes the keys then).
    fn render_card(&self, p: &Pane, multi: bool, selected: bool, front: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let id = p.id;
        let focused = selected && front;
        let ring = pane_ring(multi, selected, front);
        let cards = Rc::clone(&self.cards);
        let tab = p.tab;
        let group: SharedString = format!("card{id}").into();
        let title = pane_title(p);
        // In a narrow pane a chip that does not fit goes whole: the row wraps and only its first line shows (no chip cut
        // to a stub such as "M").
        let mut chips = div().flex().flex_wrap().h(px(20.)).flex_shrink(1.).min_w_0().gap(px(6.)).overflow_hidden();
        // An agent's state first (mine's STATE_CHIP): asking stands out, finished is green, ended dim. Beside the row, not
        // in it: a long title in a narrow pane squeezed the row, and "확인 대기" with it, to nothing.
        let mut state = None;
        if let Some((st, label)) = self.agent_shown(p.id) {
            use crate::agent_state::State;
            let (fg, bg, bold) = match st {
                State::Running => (c().tile_fg2, c().tile_ink(0.08), false),
                State::Waiting => (c().on_accent, hex(c().accent), true),
                State::Finished => (c().tile_fg2, hex(c().ok).opacity(0.16), false),
                State::Ended => (c().tile_muted, c().tile_ink(0.08), false),
                _ => (0, c().tile_ink(0.), false),
            };
            if !label.is_empty() {
                // 끝남: how long it took under a resting pointer (mine's state chip title).
                let took = (st == State::Finished).then(|| crate::agent_state::format_duration(p.agent.as_ref().and_then(|a| a.last_duration))).filter(|t| !t.is_empty());
                state = Some(
                    div()
                        .id(("chip-state", id))
                        .when_some(took, |d, t| d.tooltip(hint_text(t)))
                        .flex_none()
                        .h(px(20.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .rounded_full()
                        .text_size(px(12.))
                        .text_color(hex(fg))
                        .bg(bg)
                        .when(bold, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .when(st == State::Running || st == State::Finished, |d| d.children(glyph(st)))
                        .child(label),
                );
            }
        }
        // Accounts it started with that are not the default ones (mine's acct chip).
        // Each with mine's title under a resting pointer.
        if let Some(names) = self.pane_account_chip(p) {
            let name = |v| p.accounts.get(v).filter(|n| *n != "default").map_or_else(|| "기본".to_string(), accounts::display_name);
            let tip = format!("Claude {} · Codex {}", name(nook::accounts::Vendor::Claude), name(nook::accounts::Vendor::Codex));
            chips = chips.child(detail(names, c().tile_accent).id(("chip-acct", id)).tooltip(hint_text(tip)));
        }
        if let Some(f) = &p.folder {
            let tip = format!("시작 폴더 {}", p.dir.as_deref().unwrap_or(""));
            chips = chips.child(detail(f.clone(), c().tile_fg2).id(("chip-folder", id)).tooltip(hint_text(tip)));
        }
        if let Some(b) = &p.branch {
            chips = chips.child(detail(b.clone(), c().tile_fg2).id(("chip-branch", id)).tooltip(hint_text(format!("브랜치 {b}"))));
        }
        if let Some((cpu, mem)) = &p.stat {
            let text = match cpu {
                Some(c) => format!("{c} · {mem}"),
                None => mem.clone(),
            };
            let boxes = Rc::clone(&self.stat_boxes);
            let open = self.programs.as_ref().is_some_and(|l| l.pane() == id);
            chips = chips.child(
                detail(text, c().tile_muted)
                    .id(("chip-stat", id))
                    .relative()
                    .rounded(px(6.))
                    .when(open, |d| d.bg(c().tile_ink(0.1)).text_color(hex(c().tile_fg)))
                    .hover(|s| s.bg(c().tile_ink(0.1)).text_color(hex(c().tile_fg)))
                    .child(canvas(move |b, _, _| { boxes.borrow_mut().insert(id, b); }, |_, _, _, _| {}).absolute().top_0().left_0().size_full())
                    .tooltip(hint("누르면 이 칸의 프로그램이 보여요 (CPU는 PC 전체 기준)"))
                    .on_click(cx.listener(move |ws, _: &ClickEvent, _, cx| ws.toggle_programs(id, cx))),
            );
        }
        // No accent among these: a drop shadow is filled under the whole card, and a see-through terminal showed the
        // ring's colour as a haze over all of its text.
        let mut shadow = vec![
            BoxShadow { color: c().shadow_tile().0, offset: point(px(0.), px(1.)), blur_radius: px(2.), spread_radius: px(0.), inset: false },
            BoxShadow { color: c().shadow_tile().1, offset: point(px(0.), px(3.)), blur_radius: px(10.), spread_radius: px(0.), inset: false },
        ];
        if ring.is_none() {
            shadow.extend(c().rim());
        }
        div()
            .absolute()
            .top(px(4.))
            .left(px(4.))
            .right(px(4.))
            .bottom(px(4.))
            .flex()
            .flex_col()
            .rounded(px(CARD_R))
            // The terminal's background at [theme] terminal_opacity (the backdrop shows through below 1).
            .bg(hex(c().term_bg).opacity(c().term_opacity))
            .shadow(shadow)
            .overflow_hidden()
            .group(group.clone())
            // Any button: gpui moves the keyboard focus to a terminal on any click, so the workspace follows.
            .on_any_mouse_down(cx.listener(move |ws, _: &MouseDownEvent, window, cx| ws.focus_pane(id, window, cx)))
            // Where it was drawn (files dropped go to the pane the user saw there).
            .child(canvas(move |b, _, _| { cards.borrow_mut().insert(id, b); }, |_, _, _, _| {}).absolute().size_full())
            .child(
                div()
                    .relative()
                    .flex_none()
                    .h(px(HEAD_H))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    // The logo over the text's first column.
                    .pl(px(crate::terminal_view::PAD_L))
                    .pr(px(4.))
                    .min_w_0()
                    .font_family(ui_font())
                    .text_size(px(13.))
                    .text_color(if multi && !focused { hex(c().tile_fg2) } else { hex(c().tile_fg) })
                    // A bar of its own, lighter on the pane in use, and a line under it (inside HEAD_H: the terminal's
                    // rows stay where they are).
                    .rounded_t(px(CARD_R))
                    .bg(c().tile_ink(if multi && !focused { 0.04 } else { 0.08 }))
                    .child(div().absolute().left_0().right_0().bottom_0().h(px(1.)).bg(c().tile_ink(if multi && !focused { 0.08 } else { 0.14 })))
                    .child(crate::assets::logo_tile(p.face(), 15.))
                    .child(
                        div()
                            .flex_shrink(1.)
                            .min_w(px(24.))
                            .mr(px(4.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .when(!multi || focused, |d| d.font_weight(FontWeight::MEDIUM))
                            .child(title),
                    )
                    // The title and the details give way first; only then the state.
                    .children(state.map(|s| div().flex().min_w_0().flex_shrink(0.001).overflow_hidden().child(s)))
                    .child(chips)
                    .child(div().flex_1())
                    .child(
                        icon_button(("split", id), "◫")
                            .tooltip(hint("오른쪽으로 분할"))
                            .opacity(0.)
                            .group_hover(group, |s| s.opacity(1.))
                            .on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| {
                                ws.split_pane(tab, id, Dir::Row, window, cx);
                            })),
                    )
                    // Its press must not reach the card (that would make the pane being closed the focused one first).
                    .child(
                        icon_button(("close", id), "✕")
                            .tooltip(hint("칸 닫기"))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| ws.close_pane(id, window, cx))),
                    ),
            )
            .child(div().flex_1().min_h_0().child(p.view.clone().cached(StyleRefinement::default().size_full())))
            // Drawn over the card, not a border of it: that would take room and move the text of the pane picked. No
            // listener and no id, so the mouse goes through it.
            .children(ring.map(|color| div().absolute().inset_0().rounded(px(CARD_R)).border_2().border_color(color)))
    }

    fn render_body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Filled again by the cards drawn this frame (none on the home screen).
        self.cards.borrow_mut().clear();
        self.stat_boxes.borrow_mut().clear();
        let Some(t) = self.active_tab() else {
            // min_w_0: a long session title (cut with … in its row) must not widen home past the window and push its
            // right column out of sight.
            return div().flex_1().min_w_0().min_h_0().child(self.render_home(window, cx)).into_any_element();
        };
        let rects = t.root.rects(UNIT);
        let dividers = t.root.dividers(UNIT);
        let multi = rects.len() > 1;
        let focus = t.focus;
        let tab_id = t.id;
        let front = Self::in_front(window);
        let body = Rc::clone(&self.body);
        let (body_wide, wide) = (Rc::clone(&self.body_wide), (self.sidebar_wide, self.right_open()));
        let held = self.drag.as_ref().map(|d| d.path.clone());
        let mut inner = div()
            .absolute()
            .top(px(-4.))
            .left(px(4.))
            .right(px(4.))
            .bottom(px(4.))
            .child(canvas(move |b, _, _| {
                body.set(Some(b));
                body_wide.set(wide);
            }, |_, _, _, _| {}).absolute().size_full());
        for (id, r) in rects {
            let Some(p) = self.panes.get(&id) else { continue };
            inner = inner.child(
                div()
                    .absolute()
                    .left(relative(r.x))
                    .top(relative(r.y))
                    .w(relative(r.w))
                    .h(relative(r.h))
                    .child(self.render_card(p, multi, id == focus, front, cx)),
            );
        }
        for (k, d) in dividers.into_iter().enumerate() {
            let on = held.as_deref() == Some(d.path.as_slice());
            let line = div().absolute().rounded(px(1.)).when(on, |s| s.bg(hex(c().accent).opacity(0.55)));
            let el = match d.dir {
                Dir::Row => div()
                    .id(("divider", k))
                    .absolute()
                    .left(relative(d.x))
                    .ml(px(-4.))
                    .top(relative(d.y))
                    .h(relative(d.h))
                    .w(px(8.))
                    .cursor_col_resize()
                    .child(line.left(px(3.)).w(px(2.)).top(px(12.)).bottom(px(12.))),
                Dir::Col => div()
                    .id(("divider", k))
                    .absolute()
                    .top(relative(d.y))
                    .mt(px(-4.))
                    .left(relative(d.x))
                    .w(relative(d.w))
                    .h(px(8.))
                    .cursor_row_resize()
                    .child(line.top(px(3.)).h(px(2.)).left(px(12.)).right(px(12.))),
            };
            let el = el.hover(|s| s.bg(hex(c().accent).opacity(0.12))).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ws, _: &MouseDownEvent, _window, cx| ws.divider_down(tab_id, &d, cx)),
            );
            inner = inner.child(el);
        }
        div().relative().flex_1().min_h_0().child(inner).into_any_element()
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.drawn {
            self.drawn = true;
            crate::log("first render");
            nook::app::log(&format!("shown after {} ms", crate::STARTED.get().map_or(0, |t| t.elapsed().as_millis())));
        }
        let title = match self.active_tab() {
            Some(t) => self.tab_title(t),
            None => self.active_space().map_or_else(|| "mine".into(), |s| s.name.clone()),
        };
        if title != self.shown_title {
            window.set_window_title(&title);
            self.shown_title = title;
        }
        // Moves and releases for dragging a divider or a tab are taken for the whole window before anything else sees
        // them: over the find bar or a notice too (those block the ordinary listeners), and from the press on (a drag
        // armed in this frame; Astra 12/14).
        let me = cx.entity();
        let grab = canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let (a, b) = (me.clone(), me.clone());
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        a.update(cx, |ws, cx| ws.mouse_move(ev, window, cx));
                    }
                });
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && ev.button == MouseButton::Left {
                        b.update(cx, |ws, cx| ws.mouse_up(ev, window, cx));
                    }
                });
            },
        );
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            // Everything not set otherwise is in the UI font (mine's body): the side chat and the pipeline panel were in
            // Windows' own font (Malgun Gothic on a Korean Windows, which draws \ as ₩ in a path).
            .font_family(ui_font())
            // With a backdrop (glass, a picture, see-through terminals) it draws the background instead.
            .when(!self.backdrop_shown(), |d| d.bg(hex(c().bg)))
            .children(self.render_backdrop(window))
            .capture_key_down(cx.listener(Self::shortcut))
            .on_drop(cx.listener(|ws, paths: &gpui::ExternalPaths, window, cx| ws.drop_paths(paths, window, cx)))
            .child(grab.absolute().size_full())
            .child(self.render_strip(window, cx))
            // The sidebar (narrow or wide) beside the panes or the home screen.
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(self.render_side(window, cx))
                    .child(self.render_body(window, cx))
                    .children(self.render_chat(window, cx))
                    .children(self.render_pipeline(window, cx)),
            )
            .children(self.render_status(cx))
            .children(self.render_toasts(window, cx))
            .children(self.render_find(window, cx))
            .children(self.render_chip_list(window, cx))
            .children(self.render_programs(window, cx))
            .children(self.render_menu(window, cx))
            .children(self.render_theme_panel(window, cx))
            .children(self.render_palette(window, cx))
            .children(self.render_settings(window, cx))
            .children(self.render_modal(window, cx))
    }
}

impl Workspace {
    /// The latest title of a pane that now shows (one held back while it was hidden).
    fn show_held_title(&mut self, id: PaneId) {
        let Some(p) = self.panes.get_mut(&id) else { return };
        p.title = p.title_slot.lock().unwrap().clone().unwrap_or_default();
    }
}

/// What a hidden pane's title is compared by: a Braille spinner in front and the words after it.
fn title_key(t: Option<&str>) -> (bool, String) {
    let t = t.unwrap_or("");
    match t.chars().next() {
        Some(c) if ('\u{2800}'..='\u{28ff}').contains(&c) => (true, t[c.len_utf8()..].trim().to_string()),
        _ => (false, t.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ring_marks_only_the_picked_pane_of_several() {
        assert_eq!(pane_ring(false, true, true), None, "a single pane");
        assert_eq!(pane_ring(true, false, true), None, "another pane");
        let (front, behind) = (pane_ring(true, true, true).unwrap(), pane_ring(true, true, false).unwrap());
        assert!(front.a > 2. * behind.a && behind.a > 0.2, "{front:?} {behind:?}");
    }
}
