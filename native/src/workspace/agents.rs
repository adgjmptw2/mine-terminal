//! Agent panes at run time (mine's ui/agents.js): their state machines (agent_state.rs), the one timer that runs their
//! checks (only while a check is due: none while every agent is idle or waiting), the one timer for the minutes shown
//! next to "작업 중" / "확인 대기" (only while the window is in front), and what a change shows: the pane's chip, the
//! tab's glyph, the sidebar and home, and a notice with 보기 / 나중에 when the user is not looking at that pane.

use std::time::Duration;

use super::*;
use crate::agent_state::{self, State, now_ms, state_label};
use crate::workspace::overlays::ToastKind;

/// Waiting asks longer than finishing (mine: 15 s, 8 s).
const WAIT_TOAST: Duration = Duration::from_secs(15);
const DONE_TOAST: Duration = Duration::from_secs(8);

/// The order of strength among shown states (mine's ORDER).
fn rank(s: State) -> Option<u8> {
    match s {
        State::Waiting => Some(0),
        State::Finished => Some(1),
        State::Running => Some(2),
        _ => None,
    }
}

/// Which session a notice is about: its own title (Claude Code names its task there; pane_title drops the mark in
/// front), else the agent's name.
fn session_name(title: &str, label: &str) -> String {
    let t = title.trim();
    if t.is_empty() { label.to_string() } else { t.to_string() }
}

/// What a row shows for an agent: its state and "작업 중 3분" (끝남 carries how long it took: "끝남 · 3분 걸림").
pub struct Shown {
    pub state: State,
    pub label: String,
}

impl Workspace {
    /// On screen, in front, the window active: no notice needed.
    fn watched(&self, id: PaneId) -> bool {
        let Some(p) = self.panes.get(&id) else { return false };
        self.front && self.active_tab().is_some_and(|t| t.id == p.tab)
    }

    /// …and the keyboard is in it: finishing there is not news.
    fn attended(&self, id: PaneId) -> bool {
        self.watched(id) && self.active_tab().is_some_and(|t| t.focus == id)
    }

    pub(super) fn agent_typed(&mut self, id: PaneId, d: &str, window: &mut Window, cx: &mut Context<Self>) {
        let now = now_ms();
        let Some(p) = self.panes.get(&id) else { return };
        let Some(kind) = p.agent.as_ref().map(|a| a.kind) else { return };
        // Enter while the screen asks something is an answer, not a new request (a trust question accepted with
        // ↓ Enter before the first check saw it; mine).
        // A digit or y picks an option too (a trust question answered with 1 before the first check saw it).
        let asks = (d.ends_with('\r') || (d.len() == 1 && "123456789yYaA".contains(d)))
            && !d.starts_with('\x1b')
            && p.agent.as_ref().is_some_and(|a| !matches!(a.state, State::Waiting | State::Ended))
            && agent_state::classify(kind, &p.engine.tail_lines(16)) == Some(agent_state::Seen::Waiting);
        let Some(a) = self.panes.get_mut(&id).and_then(|p| p.agent.as_mut()) else { return };
        let mut changed = false;
        if asks {
            changed = a.ask(now);
        }
        if a.input(d, now) || changed {
            self.agent_changed(id, window, cx);
        }
        self.schedule_agents(window, cx);
    }

    pub(super) fn agent_output(&mut self, id: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.panes.get_mut(&id) else { return };
        let count = p.engine.output_gen.load(Ordering::SeqCst);
        let Some(a) = p.agent.as_mut() else { return };
        a.output(now_ms());
        // A check is armed: it reads the screen after this.
        p.seen_gen = count;
        self.schedule_agents(window, cx);
    }

    pub(super) fn agent_title(&mut self, id: PaneId, t: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = self.panes.get_mut(&id).and_then(|p| p.agent.as_mut()) else { return };
        if a.title(t, now_ms()) {
            self.agent_changed(id, window, cx);
        }
        self.schedule_agents(window, cx);
    }

    pub(super) fn agent_bell(&mut self, id: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = self.panes.get_mut(&id).and_then(|p| p.agent.as_mut()) else { return };
        a.bell(now_ms());
        self.schedule_agents(window, cx);
    }

    pub(super) fn agent_exit(&mut self, id: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = self.panes.get_mut(&id).and_then(|p| p.agent.as_mut()) else { return };
        if a.exited(now_ms()) {
            self.agent_changed(id, window, cx);
        }
    }

    /// The user looked at pane `id` (it has the keyboard with the window in front): "끝남" is read, its notice goes.
    pub(super) fn agent_seen(&mut self, id: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        if !self.front {
            return;
        }
        let seen = self.panes.get_mut(&id).and_then(|p| p.agent.as_mut()).is_some_and(|a| a.seen(now_ms()));
        if seen {
            self.agent_changed(id, window, cx);
        }
        self.dismiss_toast_of(id, cx);
    }

    /// A shown state changed: everything that draws it again, and a notice when nobody is looking.
    fn agent_changed(&mut self, id: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(st) = self.panes.get(&id).and_then(|p| p.agent.as_ref()).map(|a| a.shown()) else { return };
        if matches!(st, State::Waiting | State::Finished) && !self.watched(id) {
            self.agent_toast(id, st, window, cx);
        } else if !matches!(st, State::Waiting | State::Finished) {
            self.dismiss_toast_of(id, cx);
        }
        self.schedule_elapsed(window, cx);
        cx.notify();
    }

    fn agent_toast(&mut self, id: PaneId, st: State, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.panes.get(&id) else { return };
        let ws = self.tabs.iter().find(|t| t.id == p.tab).and_then(|t| self.space(&t.ws)).map(|s| s.name.clone());
        let name = session_name(&pane_title(p), p.face().label());
        let title = match ws {
            Some(w) => format!("{name} · {w}"),
            None => name,
        };
        let (kind, body, wait) = match st {
            State::Waiting => (ToastKind::Wait, "확인 대기", WAIT_TOAST),
            _ => (ToastKind::Done, "작업 끝", DONE_TOAST),
        };
        let agent = p.face();
        self.dismiss_toast_of(id, cx);
        self.toast(overlays::Toast::agent(agent, title, body.into(), kind, id), wait, cx);
        // Behind other windows: the taskbar button flashes (bell_flash, at most once in 3 s; mine).
        let recent = self.flashed.is_some_and(|t| t.elapsed() < Duration::from_secs(3));
        if self.config.terminal.bell_flash && !window.is_window_active() && !recent {
            self.flashed = Some(std::time::Instant::now());
            window.request_attention();
        }
    }

    /// 보기: the pane's tab (its workspace too) and the keyboard in it.
    pub fn go_to_pane(&mut self, id: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.panes.get(&id).map(|p| p.tab) else { return };
        self.activate_id(tab, window, cx);
        self.focus_pane(id, window, cx);
        self.agent_seen(id, window, cx);
    }

    /// The single check timer: set for the soonest due check; a later or no check leaves a timer already set, which
    /// finds nothing due and ends (so waiting timers never pile up).
    pub(super) fn schedule_agents(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A hidden agent's next output wakes the UI thread only when its state needs it (no check armed). Output that
        // came after the last check looked and before this (its report was held back): a check for it now. SeqCst
        // with the parser thread (term_engine.rs): either its report goes out or this sees its time.
        let now = now_ms();
        for p in self.panes.values_mut() {
            let Some(a) = p.agent.as_mut() else { continue };
            let want = a.deadline.is_none() && a.state != State::Ended;
            p.want_output.store(want, Ordering::SeqCst);
            if want && p.engine.output_gen.load(Ordering::SeqCst) > p.seen_gen {
                a.output(now);
                p.want_output.store(false, Ordering::SeqCst);
            }
        }
        let next = self.panes.values().filter_map(|p| p.agent.as_ref()?.deadline).reduce(f64::min);
        let Some(next) = next else { return };
        if self.agent_due.is_some_and(|due| due <= next) {
            return;
        }
        self.agent_due = Some(next);
        let delay = Duration::from_millis((next - now_ms()).max(0.) as u64);
        // Replacing the task drops the later one it replaces.
        self.agent_timer = Some(cx.spawn_in(window, async move |ws: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
            cx.background_executor().timer(delay).await;
            let _ = cx.update(|window, app| ws.update(app, |ws, cx| ws.run_agent_checks(next, window, cx)));
        }));
    }

    fn run_agent_checks(&mut self, due: f64, window: &mut Window, cx: &mut Context<Self>) {
        // An earlier timer replaced this one: that one runs the checks.
        if self.agent_due != Some(due) {
            return;
        }
        self.agent_due = None;
        let now = now_ms();
        let ids: Vec<PaneId> = self.panes.iter().filter(|(_, p)| p.agent.as_ref().is_some_and(|a| a.deadline.is_some_and(|d| d <= now))).map(|(id, _)| *id).collect();
        for id in ids {
            // A shell's Claude Code that ended: no state to check any more.
            if self.shell_agent_ended(id, window, cx) {
                continue;
            }
            let attended = self.attended(id);
            let Some(p) = self.panes.get_mut(&id) else { continue };
            // The time first, then the screen: the parser draws before it stamps, so this screen is at least as new
            // as `at`, and output after it has a later time (schedule_agents then arms a check for it).
            let count = p.engine.output_gen.load(Ordering::SeqCst);
            let at = p.engine.last_output.load(Ordering::SeqCst) as f64;
            let lines = p.engine.tail_lines(16);
            p.seen_gen = count;
            let note = self.claude_note(id);
            self.tracks_known(id, cx);
            let Some(a) = self.panes.get_mut(&id).and_then(|p| p.agent.as_mut()) else { continue };
            // Output it did not hear of (hidden): it was not quiet after all.
            a.saw_output_at(at);
            if a.scan_noted(&lines, note, attended, now) {
                self.agent_changed(id, window, cx);
            }
        }
        self.schedule_agents(window, cx);
    }

    /// Claude Code's own word on its turn, from its session note (`<config>\sessions\<pid>.json`): busy, and when that
    /// last changed. Found once (a look at the processes, at most once a second until found: it is written a moment
    /// after the program starts), then read directly. None: not Claude, or no clear word (an older Claude Code, a note
    /// not written yet, a status other than busy / idle).
    pub(super) fn claude_note(&mut self, id: PaneId) -> Option<(bool, Option<f64>)> {
        let p = self.panes.get(&id)?;
        if p.agent.as_ref()?.kind != Kind::Claude {
            return None;
        }
        if let Some((dir, pid, at)) = p.note.clone() {
            let read = super::switch::read_note(&dir, pid, at).map(|s| (s.busy.map(|b| (b, s.changed)), s.id));
            let p = self.panes.get_mut(&id)?;
            match read {
                Some((word, session)) => {
                    p.note_misses = 0;
                    p.session = Some(session);
                    p.note_last = word;
                    return word;
                }
                // Caught mid-write (or briefly locked): the last word, twice at most; then looked for again.
                None if p.note_misses < 2 => {
                    p.note_misses += 1;
                    return p.note_last;
                }
                None => {
                    p.note = None;
                    p.session = None;
                    p.note_last = None;
                    p.note_misses = 0;
                }
            }
        }
        let p = self.panes.get_mut(&id)?;
        if p.note_looked.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) {
            return None;
        }
        p.note_looked = Some(std::time::Instant::now());
        let shell_agent = p.agent_pid;
        let dirs: Vec<std::path::PathBuf> = self.accounts.iter().filter(|a| a.vendor == nook::accounts::Vendor::Claude).map(|a| a.dir.clone()).collect();
        let (s, at) = match shell_agent {
            Some((pid, at)) => (dirs.iter().find_map(|d| super::switch::read_note(d, pid, at))?, at),
            None => {
                let s = self.front_session(id, &dirs)?;
                let at = nook::procmon::started_at(s.pid)?;
                (s, at)
            }
        };
        let word = s.busy.map(|b| (b, s.changed));
        let p = self.panes.get_mut(&id)?;
        p.note = Some((s.dir.clone(), s.pid, at));
        p.session = Some(s.id);
        p.note_last = word;
        p.note_misses = 0;
        word
    }

    /// A new tab running `kind`, or (Shift) beside the focused pane (mine's launch).
    pub fn launch(&mut self, kind: Kind, split: bool, window: &mut Window, cx: &mut Context<Self>) {
        match (split, self.active_tab().map(|t| (t.id, t.focus))) {
            (true, Some((tab, at))) => {
                self.split_pane_kind(tab, at, Dir::Row, kind, window, cx);
            }
            _ => {
                self.new_tab_kind(kind, window, cx);
            }
        }
    }

    /// Whether a check is set (tests: nothing runs while every agent rests).
    pub fn agent_check_pending(&self) -> bool {
        self.agent_due.is_some()
    }

    /// The minutes timer: one, for the next minute any running or waiting agent's number changes; none while the
    /// window is behind others or no agent shows a number.
    pub(super) fn schedule_elapsed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Behind other windows: a timer already set stays (it finds the window behind and ends), so going away
        // and back does not start more of them (gpui keeps a dropped timer's platform wake-up).
        if !self.front {
            return;
        }
        let now = now_ms();
        let delay = agent_state::next_minute_delay(self.panes.values().filter_map(|p| p.agent.as_ref()), now);
        let Some(delay) = delay else {
            self.elapsed_due = None;
            self.elapsed_timer = None;
            return;
        };
        let at = now + delay;
        if self.elapsed_due.is_some_and(|due| due <= at) {
            return;
        }
        self.elapsed_due = Some(at);
        self.elapsed_timer = Some(cx.spawn_in(window, async move |ws: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
            cx.background_executor().timer(Duration::from_millis(delay as u64)).await;
            let _ = cx.update(|window, app| {
                ws.update(app, |ws, cx| {
                    if ws.elapsed_due == Some(at) {
                        ws.elapsed_due = None;
                        if ws.front {
                            // A shell's Claude Code that ended without output since (still counting minutes here).
                            ws.sweep_shell_agents(window, cx);
                            cx.notify();
                            ws.schedule_elapsed(window, cx);
                        }
                    }
                })
            });
        }));
    }

    /// Whether the minutes timer is set (tests).
    pub fn elapsed_pending(&self) -> bool {
        self.elapsed_due.is_some()
    }

    /// The strongest agent state among `panes` (waiting > finished > running; the longest at it first), with its
    /// text. An ended agent is not counted (a workspace with one is not "ended"; tabs: `tab_shown`).
    pub(super) fn shown_state(&self, panes: &[PaneId]) -> Option<Shown> {
        let now = now_ms();
        let agents = panes.iter().filter_map(|id| self.panes.get(id)?.agent.as_ref());
        let best = agents.filter(|a| rank(a.shown()).is_some()).min_by(|a, b| {
            let (ra, rb) = (rank(a.shown()), rank(b.shown()));
            ra.cmp(&rb).then(a.elapsed_from().unwrap_or(f64::INFINITY).total_cmp(&b.elapsed_from().unwrap_or(f64::INFINITY)))
        });
        match best {
            Some(a) => {
                let took = if a.shown() == State::Finished { agent_state::format_duration(a.last_duration) } else { String::new() };
                let label = state_label(a, now);
                Some(Shown { state: a.shown(), label: if took.is_empty() { label } else { format!("{label} · {took}") } })
            }
            None => None,
        }
    }

    /// A tab's state: its strongest agent's, else 종료됨 when the pane in focus is an agent that ended (mine's tabState).
    pub(super) fn tab_shown(&self, t: &Tab) -> Option<Shown> {
        self.shown_state(&t.root.pane_ids()).or_else(|| {
            let a = self.panes.get(&t.focus)?.agent.as_ref()?;
            (a.shown() == State::Ended).then(|| Shown { state: State::Ended, label: "종료됨".into() })
        })
    }

    /// Pane `id` is gone: its notice goes, and timers nobody needs any more stop.
    pub(super) fn agent_gone(&mut self, id: PaneId, cx: &mut Context<Self>) {
        self.dismiss_toast_of(id, cx);
        if !self.panes.values().any(|p| p.agent.as_ref().is_some_and(|a| a.deadline.is_some())) {
            self.agent_due = None;
            self.agent_timer = None;
        }
        if agent_state::next_minute_delay(self.panes.values().filter_map(|p| p.agent.as_ref()), now_ms()).is_none() {
            self.elapsed_due = None;
            self.elapsed_timer = None;
        }
    }

    /// Pane `id`'s agent state and its text (the pane's chip), if it runs an agent.
    pub fn agent_shown(&self, id: PaneId) -> Option<(State, String)> {
        let a = self.panes.get(&id)?.agent.as_ref()?;
        Some((a.shown(), state_label(a, now_ms())))
    }
}

#[cfg(test)]
mod tests {
    use super::session_name;

    #[test]
    fn a_notice_names_the_session_by_its_title() {
        assert_eq!(session_name(&crate::titlebar::short_title_for("✳ Fix the login bug", Some("Claude")), "Claude"), "Fix the login bug");
        assert_eq!(session_name(&crate::titlebar::short_title_for("", Some("Codex")), "Codex"), "Codex");
        assert_eq!(session_name("", "Claude"), "Claude");
    }
}
