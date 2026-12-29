//! A Claude account picked while Claude Code runs in the workspace's tabs: each of those sessions goes over to it the
//! way the user did by hand — /exit, then `claude --resume <id>` under the new account. Every account folder shares
//! the transcripts (mine links projects/ to the default folder's), so the conversation goes on where it was.
//!
//! A session goes once Claude Code says it is idle, its input box shows on screen, nothing typed in the tab is still
//! unsent and nothing went in for a moment; one at work goes when its turn is over (a 1 s check runs only while one
//! waits). It leaves with Ctrl+C twice (Claude Code's own way out on an empty box, nothing left behind in the box if
//! the user types in between); anything else sent to the tab in between stops it. In a PowerShell tab it must be the
//! one program started there. Sign-in files are never opened: an account without one (just added, signed out) takes
//! nothing, and neither does a session whose transcript the new account could not see.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::*;
use crate::agent_state::{Seen, State, classify, is_reply};
use nook::accounts::Vendor;

/// How long a session at work (or done and not looked at yet) is waited for before it stays where it is.
const PATIENCE: Duration = Duration::from_secs(3 * 60 * 60);
/// The check runs every second for the first minute after a pick, then every five.
const TICK_FAST: Duration = Duration::from_secs(1);
const TICK_SLOW: Duration = Duration::from_secs(5);
/// How long /exit may take, and PowerShell's prompt after it.
const EXIT_WAIT: Duration = Duration::from_secs(15);
const PROMPT_WAIT: Duration = Duration::from_secs(5);
/// Nothing sent to the tab for this long before a session is touched (keys, a paste, the pipeline panel: a prompt just
/// sent may not show as work yet).
const QUIET: Duration = Duration::from_secs(2);
/// A Claude tab told to exit that has not yet: its end still brings it back in place for this long.
const SLOW_END: Duration = Duration::from_secs(120);
/// A Claude starting (no session note yet) is waited for this long after a pick.
const BOOT: Duration = Duration::from_secs(10);

#[derive(Default)]
pub(super) struct Switches {
    /// Panes whose session should move, since when.
    waiting: HashMap<PaneId, Instant>,
    /// Panes whose session is leaving now.
    moving: HashMap<PaneId, Moving>,
    /// The 1 s check runs.
    ticking: bool,
}

/// A session on its way: what it picks up again, and the account it was checked against when it left.
#[derive(Clone)]
struct Moving {
    session: Session,
    to: String,
}

impl Switches {
    pub fn moving(&self, id: PaneId) -> bool {
        self.moving.contains_key(&id)
    }
}

/// Claude Code's own note of a running session (`<config folder>\sessions\<pid>.json`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Session {
    pub pid: u32,
    pub id: String,
    pub cwd: String,
    pub dir: PathBuf,
    pub idle: bool,
    /// Its status said outright: busy (true) or idle (false); None for anything else or none.
    pub busy: Option<bool>,
    /// When `status` last changed, on the agents' clock (agent_state::now_ms).
    pub changed: Option<f64>,
    /// The name its user gave it (`/rename`); None: Claude Code's own title, or none.
    pub name: Option<String>,
}

/// The note process `pid` (started at `started`, a FILETIME) keeps in config folder `dir`.
pub(super) fn read_note(dir: &Path, pid: u32, started: u64) -> Option<Session> {
    let text = std::fs::read_to_string(dir.join("sessions").join(format!("{pid}.json"))).ok()?;
    // A test run's fake Claude cannot tell its own start time.
    parse_note(&text, dir, pid, started, crate::smoke::name().is_none())
}

/// An interactive session's note, of that very process: its start time must match (a pid is reused; a note left by a
/// process that died names another start). `need_start` false (fakes): a note without one is taken.
pub(crate) fn parse_note(text: &str, dir: &Path, pid: u32, started: u64, need_start: bool) -> Option<Session> {
    let v: Value = serde_json::from_str(text).ok()?;
    if v.get("pid").and_then(Value::as_u64) != Some(u64::from(pid)) {
        return None;
    }
    if v.get("kind").and_then(Value::as_str).is_some_and(|k| k != "interactive") {
        return None;
    }
    match v.get("procStart") {
        Some(s) if s.as_str() != Some(started.to_string().as_str()) => return None,
        None if need_start => return None,
        _ => {}
    }
    let id = v.get("sessionId").and_then(Value::as_str).filter(|s| session_id_ok(s))?.to_string();
    Some(Session {
        pid,
        id,
        cwd: v.get("cwd").and_then(Value::as_str).unwrap_or_default().to_string(),
        dir: dir.to_path_buf(),
        idle: v.get("status").and_then(Value::as_str) == Some("idle"),
        busy: match v.get("status").and_then(Value::as_str) {
            Some("busy") => Some(true),
            Some("idle") => Some(false),
            _ => None,
        },
        changed: v.get("statusUpdatedAt").and_then(Value::as_f64).and_then(|t| {
            let epoch = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as f64;
            Some(crate::agent_state::now_ms() - (epoch - t))
        }),
        name: v.get("name").filter(|_| v.get("nameSource").and_then(Value::as_str) == Some("user")).and_then(Value::as_str).map(str::to_string),
    })
}

/// A session id goes on a command line: a uuid's characters only.
fn session_id_ok(s: &str) -> bool {
    (8..=64).contains(&s.len()) && s.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

/// Claude Code's folder name for a project: every character but ASCII letters and digits as '-'.
pub(super) fn project_key(cwd: &str) -> String {
    cwd.encode_utf16().map(|u| if (u as u8 as u16) == u && (u as u8).is_ascii_alphanumeric() { u as u8 as char } else { '-' }).collect()
}

/// Whether account folder `dir` sees session `s`'s transcript (projects/ is shared, so normally yes).
fn transcript_in(dir: &Path, s: &Session) -> bool {
    transcript_visible(dir, &s.id, &s.cwd)
}

/// Whether account folder `dir` sees the transcript of session `id` started in folder `cwd`.
pub(super) fn transcript_visible(dir: &Path, id: &str, cwd: &str) -> bool {
    let projects = dir.join("projects");
    let file = format!("{id}.jsonl");
    if projects.join(project_key(cwd)).join(&file).is_file() {
        return true;
    }
    // A long folder name is shortened by Claude Code: any project folder holding it.
    std::fs::read_dir(&projects).is_ok_and(|rd| rd.flatten().any(|e| e.path().join(&file).is_file()))
}

/// The program in front of a tab: the tab's own (an agent), or one started from its shell, directly or through a
/// batch shim (npm's claude.cmd: cmd.exe, then node). Not one inside another shell or program.
pub(super) fn in_front(pid: u32, top: u32, table: &HashMap<u32, (u32, String)>) -> bool {
    let mut at = pid;
    for _ in 0..3 {
        if at == top {
            return true;
        }
        let Some((parent, _)) = table.get(&at) else { return false };
        if *parent == top {
            return true;
        }
        // Up through cmd.exe only.
        match table.get(parent) {
            Some((_, exe)) if exe.eq_ignore_ascii_case("cmd.exe") => at = *parent,
            _ => return false,
        }
    }
    false
}

/// `pid` and the processes between it and `top` (a batch shim).
pub(super) fn chain(pid: u32, top: u32, table: &HashMap<u32, (u32, String)>) -> HashSet<u32> {
    let mut out = HashSet::from([pid]);
    let mut at = pid;
    while at != top && out.len() < 4 {
        match table.get(&at) {
            Some((parent, _)) if *parent != top => {
                at = *parent;
                out.insert(at);
            }
            _ => break,
        }
    }
    out
}

/// Signed in there (the file is looked for, never opened).
fn signed_in(dir: &Path) -> bool {
    dir.join(".credentials.json").is_file()
}

/// A key in mine's environment makes every Claude ignore its folder's login: moving would change nothing.
fn key_overrides() -> bool {
    nook::accounts::overriding_keys(std::env::vars()).iter().any(|k| !k.eq_ignore_ascii_case("OPENAI_API_KEY"))
}

/// What a PowerShell tab types to start Claude again (a test run: its fake, by path, never what a profile defines).
fn claude_command() -> String {
    match crate::smoke::name().and(nook::paths::env("NOOK_SMOKE_CLAUDE_CMD")) {
        Some(c) => format!("& '{}'", c.to_string_lossy().replace('\'', "''")),
        None => "claude".into(),
    }
}

enum Ready {
    /// Nothing to move (gone, no session, already there, cannot): forget it.
    Drop,
    /// A Claude starting there has no session note yet: waited for a little (BOOT).
    Soon,
    Wait,
    Go(Session, String),
}

impl Workspace {
    /// Everything typed or pasted into pane `id` (the agent state hears of it next): whether a prompt is unsent.
    pub(super) fn pane_typed(&mut self, id: PaneId, d: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !is_reply(d)
            && let Some(p) = self.panes.get_mut(&id)
        {
            p.keys += 1;
            // Enter sends it (Alt+Enter is a new line); Ctrl+C clears the box (Claude Code) or the line (PowerShell).
            let sent = d == "\r" || d == "\x03" || (d.ends_with('\r') && !d.starts_with('\x1b'));
            // Text (typed, pasted, or a prompt brought back with ↑↓) is something unsent; other keys change nothing,
            // and an answer to a question on screen (1, y, Esc) is not a prompt.
            // (Ctrl+V with a picture on the clipboard sends ^V: an attachment waiting to go.)
            let text = (!d.starts_with('\x1b') && d.chars().any(|c| !c.is_control()))
                || d.starts_with("\x1b[200~")
                || d == "\x16"
                || ["\x1b[A", "\x1b[B", "\x1bOA", "\x1bOB"].contains(&d);
            // A question on screen, even before the state has caught up with it.
            let answering = p.agent.as_ref().is_some_and(|a| a.state == State::Waiting) || classify(Kind::Claude, &p.engine.tail_lines(12)) == Some(Seen::Waiting);
            if sent {
                p.draft = false;
            } else if text && !answering {
                p.draft = true;
            }
        }
        // A command went into a shell: Claude Code may be starting there (one that just ended lets go first).
        if d.ends_with('\r') {
            self.shell_agent_ended(id, window, cx);
            self.probe_shell_soon(id, window, cx);
        }
        self.agent_typed(id, d, window, cx);
    }

    /// Claude was picked for workspace `ws`: its running sessions move over (now, or when free). `shells`: the
    /// PowerShell tabs were told (else their next claude would start with the old account: they stay).
    pub(super) fn move_sessions(&mut self, ws: &str, shells: bool, window: &mut Window, cx: &mut Context<Self>) {
        if key_overrides() {
            return;
        }
        // The side chat's Claude in this workspace follows too (its program goes; the next message resumes).
        self.chat_follow_pick(ws);
        self.chat_cards_gone(window, cx);
        let tabs: Vec<u32> = self.tabs.iter().filter(|t| t.ws == ws).map(|t| t.id).collect();
        let now = Instant::now();
        let ids: Vec<PaneId> = self
            .panes
            .values()
            .filter(|p| tabs.contains(&p.tab) && p.ended.is_none())
            .filter(|p| match p.kind {
                // PowerShell tabs that go by the workspace's pick; Claude tabs not opened with an account of their own.
                Kind::Shell => shells && p.accounts.follows,
                Kind::Claude => !p.accounts.pinned,
                _ => false,
            })
            .map(|p| p.id)
            .collect();
        for id in ids {
            self.switch.waiting.insert(id, now);
        }
        // Shells that could not be told keep their session where it is, also ones still waiting from an earlier pick
        // (their next claude would read the old account).
        if !shells {
            let shell_panes: Vec<PaneId> = self.panes.values().filter(|p| tabs.contains(&p.tab) && p.kind == Kind::Shell).map(|p| p.id).collect();
            for id in shell_panes {
                self.switch.waiting.remove(&id);
            }
        }
        self.switch_tick(window, cx);
    }

    /// Where workspace `ws`'s Claude sessions go now: its pick, if signed in.
    pub(super) fn destination(&self, ws: &str) -> Option<(String, PathBuf)> {
        let name = self.selected_name(Vendor::Claude, ws)?;
        let a = self.accounts.iter().find(|a| a.vendor == Vendor::Claude && a.name == name)?;
        signed_in(&a.dir).then(|| (a.name.clone(), a.dir.clone()))
    }

    /// Moves the sessions that can go now; the 1 s check keeps running while some still wait.
    fn switch_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dirs: Vec<PathBuf> = self.accounts.iter().filter(|a| a.vendor == Vendor::Claude).map(|a| a.dir.clone()).collect();
        let waiting: Vec<(PaneId, Instant)> = self.switch.waiting.iter().map(|(k, v)| (*k, *v)).collect();
        for (id, since) in waiting {
            match self.ready_to_move(id, &dirs, cx) {
                Ready::Drop => {
                    self.switch.waiting.remove(&id);
                }
                Ready::Soon if since.elapsed() > BOOT => {
                    self.switch.waiting.remove(&id);
                }
                Ready::Soon => {}
                Ready::Wait if since.elapsed() > PATIENCE => {
                    self.switch.waiting.remove(&id);
                }
                Ready::Wait => {}
                Ready::Go(s, to) => {
                    self.switch.waiting.remove(&id);
                    self.leave(id, s, to, window, cx);
                }
            }
        }
        if self.switch.waiting.is_empty() || self.switch.ticking {
            return;
        }
        // One check a second while some wait (each check arms the next), every five once all have waited a minute.
        self.switch.ticking = true;
        let fresh = self.switch.waiting.values().any(|since| since.elapsed() < Duration::from_secs(60));
        let gap = if fresh { TICK_FAST } else { TICK_SLOW };
        cx.spawn_in(window, async move |ws: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
            cx.background_executor().timer(gap).await;
            let _ = cx.update(|window, app| {
                ws.update(app, |ws, cx| {
                    ws.switch.ticking = false;
                    ws.switch_tick(window, cx);
                })
            });
        })
        .detach();
    }

    /// The session of pane `id`: a Claude tab's own program (or the one its batch shim runs; its children are its
    /// helpers, MCP servers); in a PowerShell tab, the one program started from it (another could have the keyboard).
    /// Its note must be the only one found.
    pub(super) fn front_session(&self, id: PaneId, dirs: &[PathBuf]) -> Option<Session> {
        let p = self.panes.get(&id)?;
        let job = p.engine.job()?;
        let top = p.engine.pid();
        let table = nook::procmon::process_table();
        let pids = job.pids();
        let shim = table.get(&top).is_some_and(|(_, exe)| exe.eq_ignore_ascii_case("cmd.exe"));
        let candidates: Vec<u32> = match p.kind {
            Kind::Claude => pids.iter().copied().filter(|&pid| pid == top || (shim && table.get(&pid).is_some_and(|(pp, _)| *pp == top))).collect(),
            _ => pids.iter().copied().filter(|&pid| pid != top && in_front(pid, top, &table)).collect(),
        };
        let mut notes: Vec<Session> = Vec::new();
        for &pid in &candidates {
            let Some(at) = nook::procmon::started_at(pid) else { continue };
            notes.extend(dirs.iter().filter_map(|d| read_note(d, pid, at)));
        }
        let [s] = notes.as_slice() else { return None };
        if p.kind == Kind::Shell {
            let own = chain(s.pid, top, &table);
            if !candidates.iter().all(|pid| own.contains(pid)) {
                return None;
            }
        }
        Some(s.clone())
    }

    /// Nothing typed and unsent, no key just now, no IME syllable being made, Claude Code's input box on screen.
    fn free_for_keys(&self, id: PaneId, cx: &gpui::App) -> bool {
        let Some(p) = self.panes.get(&id) else { return false };
        // 끝남 not seen yet counts too: moving now would take its notice and mark away before the user saw them.
        let busy = p.agent.as_ref().is_some_and(|a| matches!(a.shown(), State::Running | State::Waiting | State::Finished));
        let quiet = crate::agent_state::now_ms() - p.engine.last_write.load(Ordering::SeqCst) as f64 >= QUIET.as_millis() as f64;
        let composing = p.view.read(cx).is_composing();
        let ready = classify(Kind::Claude, &p.engine.tail_lines(16)) == Some(Seen::Ready);
        ready && quiet && !busy && !p.draft && !composing && p.ended.is_none()
    }

    fn ready_to_move(&self, id: PaneId, dirs: &[PathBuf], cx: &gpui::App) -> Ready {
        let Some(p) = self.panes.get(&id) else { return Ready::Drop };
        if p.ended.is_some() || self.switch.moving(id) {
            return Ready::Drop;
        }
        let Some(ws) = self.tab_index(p.tab).map(|i| self.tabs[i].ws.clone()) else { return Ready::Drop };
        let Some((to, target)) = self.destination(&ws) else { return Ready::Drop };
        let Some(s) = self.front_session(id, dirs) else {
            // A Claude tab, or a shell where a command just went in (a Claude starting, a resume typed): a moment.
            return if p.kind == Kind::Claude || p.probe_waiting { Ready::Soon } else { Ready::Drop };
        };
        if nook::accounts::same_folder(&s.dir, &target) || !transcript_in(&target, &s) {
            return Ready::Drop;
        }
        if s.idle && self.free_for_keys(id, cx) { Ready::Go(s, to) } else { Ready::Wait }
    }

    /// Session `s` in pane `id` leaves for account `to`: Ctrl+C on its empty box (Claude Code: "press again to exit"),
    /// then again once nothing else went into the tab and it is still idle. A Claude tab comes back in place when its
    /// program ends (moved_out); in a PowerShell tab `claude --resume` is typed once PowerShell itself asks for a
    /// command again (no program started after Claude, nothing else sent meanwhile; its hook gives it the account).
    /// The task never keeps the pane's engine across a wait (a closing window must be able to drop it).
    fn leave(&mut self, id: PaneId, s: Session, to: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.panes.get(&id) else { return };
        let (shell, keys) = (p.kind == Kind::Shell, p.keys);
        // The first one now, on this thread, right after the checks (nothing can go in between).
        if !p.engine.write(b"\x03") {
            return;
        }
        let first = p.engine.writes.load(Ordering::SeqCst);
        self.switch.moving.insert(id, Moving { session: s.clone(), to });
        cx.spawn_in(window, async move |ws: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
            let timer = |ms: u64, cx: &AsyncWindowContext| cx.background_executor().timer(Duration::from_millis(ms));
            // Still there, still moving, nothing typed or being composed, and nothing else sent to it since `writes`.
            let fine = |cx: &mut AsyncWindowContext, writes: u64| {
                ws.update(cx, |ws, cx| {
                    ws.switch.moving(id)
                        && ws.panes.get(&id).is_some_and(|p| {
                            p.ended.is_none() && p.keys == keys && !p.view.read(cx).is_composing() && p.engine.writes.load(Ordering::SeqCst) == writes
                        })
                })
                .unwrap_or(false)
            };
            // Writes `bytes` to the pane if it is still there; the count of writes after it.
            let send = |cx: &mut AsyncWindowContext, bytes: &[u8]| {
                ws.update(cx, |ws, _| ws.engine(id).filter(|e| e.write(bytes)).map(|e| e.writes.load(Ordering::SeqCst))).ok().flatten()
            };
            timer(150, cx).await;
            // Still idle: the second. Else the first did nothing (an empty box) and it is tried again once the tab
            // is free. (A program that took the first Ctrl+C as an end of its own is gone already.)
            let alive = nook::procmon::started_at(s.pid);
            let idle = alive.and_then(|at| read_note(&s.dir, s.pid, at)).is_some_and(|n| n.idle);
            let second = if alive.is_none() {
                // Gone at the first: only if nothing else was sent meanwhile (it would be waiting for PowerShell now).
                let now = ws.update(cx, |ws, _| ws.engine(id).map(|e| e.writes.load(Ordering::SeqCst))).ok().flatten();
                now.filter(|w| *w == first)
            } else if fine(cx, first) && idle {
                send(cx, b"\x03")
            } else {
                None
            };
            let sent = second.is_some();
            let mut ok = sent;
            // Gone within the wait? (A Claude tab's end goes to moved_out, which takes the entry.)
            let until = Instant::now() + EXIT_WAIT;
            while ok && nook::procmon::started_at(s.pid).is_some() {
                if Instant::now() >= until || !ws.update(cx, |ws, _| ws.switch.moving(id)).unwrap_or(false) {
                    ok = false;
                    break;
                }
                timer(100, cx).await;
            }
            if ok && shell {
                let writes = second.unwrap_or_default();
                // PowerShell itself asking for a command: its prompt right before the cursor, and no program started
                // from it (a `claude; python` would have python asking now).
                let asks = |cx: &mut AsyncWindowContext| {
                    ws.update(cx, |ws, _| ws.engine(id).is_some_and(|e| e.before_cursor().trim_end().ends_with('>')) && ws.shell_is_bare(id)).unwrap_or(false)
                };
                let until = Instant::now() + PROMPT_WAIT;
                while !asks(cx) && Instant::now() < until && fine(cx, writes) {
                    timer(50, cx).await;
                }
                // The account picked since must still be one to go to (else the session stays ended, said below).
                let can = ws.update(cx, |ws, _| ws.panes.get(&id).and_then(|p| ws.tab_index(p.tab)).map(|i| ws.tabs[i].ws.clone()).and_then(|w| ws.destination(&w))).ok().flatten();
                let can = can.is_some_and(|(_, dir)| transcript_in(&dir, &s));
                ok = can && fine(cx, writes) && asks(cx) && send(cx, format!("{} --resume {}\r", claude_command(), s.id).as_bytes()).is_some();
                // The resumed Claude Code gets its state again (it is not typed, so no Enter tells).
                if ok {
                    let _ = cx.update(|window, app| {
                        ws.update(app, |ws, cx| {
                            // The old one's state goes now (it has ended), so the new one can be found.
                            ws.shell_agent_ended(id, window, cx);
                            ws.probe_shell_soon(id, window, cx);
                        })
                    });
                }
            }
            let _ = cx.update(|window, app| {
                ws.update(app, |ws, cx| {
                    if ok {
                        if shell {
                            ws.switch.moving.remove(&id);
                        }
                        // A Claude tab's entry stays until its end reaches moved_out (it may come after this).
                        return;
                    }
                    if !sent {
                        // Stopped before the second Ctrl+C (the user typed, something was sent, work began): tried
                        // again once the tab is free.
                        if ws.switch.moving.remove(&id).is_some() {
                            ws.switch.waiting.insert(id, Instant::now());
                            ws.switch_tick(window, cx);
                        }
                        return;
                    }
                    // Told to exit but not gone in time: a Claude tab still running keeps its entry for a while, so that
                    // a slow end still brings it back in place rather than closing it; after that its end is its own.
                    let running = !shell && nook::procmon::started_at(s.pid).is_some();
                    let had = if running { ws.switch.moving(id) } else { ws.switch.moving.remove(&id).is_some() };
                    if had {
                        ws.notice("열린 탭에는 계정을 못 넘겼어요. 새 탭부터 바뀌어요".to_string(), cx);
                    }
                    if running && had {
                        cx.spawn_in(window, async move |ws: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
                            cx.background_executor().timer(SLOW_END).await;
                            let _ = ws.update(cx, |ws, _| ws.switch.moving.remove(&id));
                        })
                        .detach();
                    }
                })
            });
        })
        .detach();
    }

    /// No program runs in front of shell pane `id` (PowerShell itself has the keyboard).
    fn shell_is_bare(&self, id: PaneId) -> bool {
        let Some(p) = self.panes.get(&id) else { return false };
        let Some(job) = p.engine.job() else { return false };
        let top = p.engine.pid();
        let table = nook::procmon::process_table();
        !job.pids().into_iter().any(|pid| pid != top && in_front(pid, top, &table))
    }

    /// Pane `id`'s session is leaving for another account right now.
    pub(super) fn switch_moving(&self, id: PaneId) -> bool {
        self.switch.moving(id)
    }

    /// Pane `id` closed: nothing of it waits or moves any more.
    pub(super) fn switch_forget(&mut self, id: PaneId) {
        self.switch.waiting.remove(&id);
        self.switch.moving.remove(&id);
    }

    /// A Claude tab's session ended to move: a new Claude pane takes its place (same tab, size and focus), picking
    /// the conversation up under the account the workspace uses now if it can, else the one checked when it left.
    pub(super) fn moved_out(&mut self, id: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.switch.moving.remove(&id) else { return };
        let Some(tab_id) = self.panes.get(&id).map(|p| p.tab) else { return };
        let Some(i) = self.tab_index(tab_id) else { return };
        let Some(r) = self.tabs[i].root.rects(UNIT).into_iter().find(|(p, _)| *p == id).map(|(_, r)| r) else { return };
        let ws = self.tabs[i].ws.clone();
        // The pick now, else the one checked when it left, else where it came from: the first still signed in that
        // sees the conversation; none: the pick (its sign-in shows).
        let usable = |name: &str| {
            self.accounts.iter().find(|a| a.vendor == Vendor::Claude && a.name == name).is_some_and(|a| signed_in(&a.dir) && transcript_in(&a.dir, &m.session))
        };
        let pick = self.selected_name(Vendor::Claude, &ws);
        let from = self.accounts.iter().find(|a| a.vendor == Vendor::Claude && nook::accounts::same_folder(&a.dir, &m.session.dir)).map(|a| a.name.clone());
        let account = [pick.clone(), Some(m.to.clone()), from].into_iter().flatten().find(|n| usable(n)).or(pick).unwrap_or_else(|| m.to.clone());
        // Whether a box elsewhere (side chat, find, a question) has the keyboard: asked before find closes below.
        let elsewhere = self.modal.is_some() || self.typing(window, cx);
        // The old pane goes first (its place stays in the layout until the new one takes it): with every pane in use
        // there is still room for this one.
        if self.find.as_ref().is_some_and(|f| f.pane == id) {
            self.forget_find(cx);
        }
        self.drop_menu_of(id);
        if let Some(old) = self.panes.remove(&id) {
            old.engine.close();
        }
        self.git.remove(id);
        self.agent_gone(id, cx);
        // That account for this pane (as a usage chip's tab is started), yet later picks still move it.
        self.launch_account = Some((Vendor::Claude, account));
        let new = self.create_pane_resuming(tab_id, r, Kind::Claude, Some((&m.session.id, &m.session.cwd)), window, cx);
        self.launch_account = None;
        if let Some(p) = new.and_then(|n| self.panes.get_mut(&n)) {
            p.accounts.pinned = false;
        }
        let Some(i) = self.tab_index(tab_id) else { return };
        match new {
            Some(new) => {
                let t = &mut self.tabs[i];
                t.root = t.root.replace(id, new);
                if t.focus == id {
                    t.focus = new;
                }
                if self.active == Some(i) {
                    if let Some(p) = self.panes.get(&new) {
                        p.visible.store(true, Ordering::Release);
                    }
                    // The keyboard to it unless a box elsewhere (side chat, find, a question) had it.
                    if self.tabs[i].focus == new && !elsewhere {
                        self.focus_active(window, cx);
                    }
                }
            }
            // Not started at all: the place goes, as a closed pane's would.
            None => match self.tabs[i].root.remove(id) {
                Some(root) => {
                    if self.tabs[i].focus == id {
                        self.tabs[i].focus = root.pane_ids()[0];
                    }
                    self.tabs[i].root = root;
                }
                None => self.remove_tab(i, cx),
            },
        }
        self.update_watchers();
        cx.notify();
    }

    /// The tab pane `id` is in, and the panes of tab `tab`. For smokes.
    pub fn pane_tab(&self, id: PaneId) -> Option<u32> {
        self.panes.get(&id).map(|p| p.tab)
    }

    pub fn tab_panes(&self, tab: u32) -> Vec<PaneId> {
        self.tab_index(tab).map(|i| self.tabs[i].root.pane_ids()).unwrap_or_default()
    }

    /// Panes whose session waits to move, and ones moving now. For smokes.
    pub fn switch_state(&self) -> (Vec<PaneId>, Vec<PaneId>) {
        let mut w: Vec<PaneId> = self.switch.waiting.keys().copied().collect();
        let mut m: Vec<PaneId> = self.switch.moving.keys().copied().collect();
        w.sort_unstable();
        m.sort_unstable();
        (w, m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTE: &str = r#"{"pid":35428,"sessionId":"39a0376f-7eb6-4a7b-b380-4f0dfd6f04e5","cwd":"C:\\Users\\MINE","procStart":"134417808842886238","kind":"interactive","status":"idle"}"#;
    const AT: u64 = 134417808842886238;

    #[test]
    fn a_note_names_its_own_process_only() {
        let d = Path::new(r"D:\a");
        let s = parse_note(NOTE, d, 35428, AT, true).unwrap();
        assert_eq!((s.id.as_str(), s.cwd.as_str(), s.idle), ("39a0376f-7eb6-4a7b-b380-4f0dfd6f04e5", r"C:\Users\MINE", true));
        assert_eq!(parse_note(NOTE, d, 35428, 1, true), None, "a pid reused by a later process");
        assert_eq!(parse_note(NOTE, d, 1, AT, true), None, "another pid's file");
        let busy = NOTE.replace("\"idle\"", "\"busy\"");
        assert!(!parse_note(&busy, d, 35428, AT, true).unwrap().idle);
        assert_eq!(parse_note(&busy, d, 35428, AT, true).unwrap().busy, Some(true));
        // Claude Code 2.1.347's note as it writes it (more fields, status and when it changed in ms since 1970).
        let real = r#"{"pid":35428,"sessionId":"39a0376f-7eb6-4a7b-b380-4f0dfd6f04e5","cwd":"D:\\x","startedAt":1797325233694,"procStart":"134417808842886238","version":"2.1.347","peerProtocol":1,"peerFeatures":["notify_idle"],"kind":"interactive","entrypoint":"cli","name":"a","nameSource":"user","status":"busy","updatedAt":1797368342242,"statusUpdatedAt":1797368342242}"#;
        let n = parse_note(real, d, 35428, AT, true).unwrap();
        assert_eq!((n.busy, n.idle), (Some(true), false));
        assert!(n.changed.is_some(), "statusUpdatedAt read");
        assert_eq!((n.name.as_deref(), &s.name), (Some("a"), &None));
        assert_eq!(parse_note(&real.replace(r#""nameSource":"user""#, r#""nameSource":"auto""#), d, 35428, AT, true).unwrap().name, None, "not the user's");
        // No status (an older Claude Code): no word on its turn.
        let none = NOTE.replace(r#","status":"idle""#, "");
        assert_eq!(parse_note(&none, d, 35428, AT, true).unwrap().busy, None);
        let print = NOTE.replace("interactive", "print");
        assert_eq!(parse_note(&print, d, 35428, AT, true), None);
        // No start time in the note: never for real (a stale note of a reused pid); a fake's, in a test run.
        let old = NOTE.replace(r#""procStart":"134417808842886238","#, "");
        assert_eq!(parse_note(&old, d, 35428, 5, true), None);
        assert!(parse_note(&old, d, 35428, 5, false).is_some());
        let number = NOTE.replace(r#""134417808842886238""#, "134417808842886238");
        assert_eq!(parse_note(&number, d, 35428, AT, false), None, "a start time not as Claude Code writes it");
    }

    #[test]
    fn a_session_id_never_carries_a_command() {
        let d = Path::new(r"D:\a");
        let bad = NOTE.replace("39a0376f-7eb6-4a7b-b380-4f0dfd6f04e5", "x; rm -rf");
        assert_eq!(parse_note(&bad, d, 35428, AT, true), None);
        assert!(!session_id_ok("abc"));
        assert!(session_id_ok("39a0376f-7eb6-4a7b-b380-4f0dfd6f04e5"));
    }

    fn table() -> HashMap<u32, (u32, String)> {
        [
            (10, (1, "pwsh.exe")),
            (11, (10, "claude.exe")),
            (12, (10, "cmd.exe")),
            (13, (12, "node.exe")),
            (14, (10, "pwsh.exe")),
            (15, (14, "claude.exe")),
            (16, (11, "node.exe")),
        ]
        .into_iter()
        .map(|(k, (p, n))| (k, (p, n.to_string())))
        .collect()
    }

    #[test]
    fn only_the_program_in_front_of_a_tab_counts() {
        let t = table();
        assert!(in_front(10, 10, &t), "the tab's own program");
        assert!(in_front(11, 10, &t), "started from the shell");
        assert!(in_front(13, 10, &t), "through a batch shim");
        assert!(!in_front(15, 10, &t), "inside another shell");
        assert!(!in_front(16, 10, &t), "a helper of the program");
        assert_eq!(chain(13, 10, &t), HashSet::from([13, 12]), "the shim belongs to it");
        assert_eq!(chain(11, 10, &t), HashSet::from([11]));
    }

    #[test]
    fn project_folders_are_named_as_claude_code_does() {
        assert_eq!(project_key(r"C:\Users\MINE"), "C--Users-MINE");
        assert_eq!(project_key(r"D:\nook\native"), "D--nook-native");
        assert_eq!(project_key("D:\\작업"), "D----");
    }
}
