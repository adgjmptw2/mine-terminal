//! Claude Code (or Codex) started from a PowerShell tab gets what an agent tab has — its state (작업 중 · 확인 대기 · 끝남), the
//! notices, its mark on the tab, home and sidebar — for as long as it runs. It is looked for when the shell's title
//! changes (Claude Code sets its own), a moment after Enter in the shell (and once more a little later for a slow
//! start), and right after an earlier one ended (an account move starts the next at once): the one program started
//! from the shell that keeps an interactive Claude Code session note, or Codex. When that process ends (seen at the
//! next check after output, or at the minutes tick while it shows a number) the pane is a shell again.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::*;
use crate::agent_state::{AgentState, now_ms};
use nook::accounts::Vendor;

/// At most one look a second per pane (a working Claude turns its title many times a second).
const PROBE_GAP: Duration = Duration::from_secs(1);
/// After Enter: looks at these times (Claude Code has usually started by the first).
const AFTER_ENTER: [Duration; 2] = [Duration::from_millis(1500), Duration::from_millis(5000)];

impl Workspace {
    /// The agent started from shell pane `id` (its kind, pid and start time), if it is the one program started there:
    /// Claude Code keeping an interactive session's note (`claude -p` and the like ask nothing: not an agent), or
    /// Codex (codex.exe itself, or npm's node with codex.exe under it).
    fn agent_in_shell(&self, id: PaneId) -> Option<(Kind, u32, u64)> {
        let p = self.panes.get(&id)?;
        let job = p.engine.job()?;
        let top = p.engine.pid();
        let table = nook::procmon::process_table();
        let dirs: Vec<PathBuf> = self.accounts.iter().filter(|a| a.vendor == Vendor::Claude).map(|a| a.dir.clone()).collect();
        let pids = job.pids();
        let front: Vec<u32> = pids.iter().copied().filter(|&pid| pid != top && switch::in_front(pid, top, &table)).collect();
        let codex_image = codex_image();
        // Claude's note anywhere in front first (npm's claude runs under a cmd.exe too), then Codex.
        let claude = front.iter().copied().find_map(|pid| {
            let at = nook::procmon::started_at(pid)?;
            dirs.iter().any(|d| switch::read_note(d, pid, at).is_some()).then_some((Kind::Claude, pid, at))
        });
        let found = claude.or_else(|| {
            let c = codex_in(&pids, top, &table, &codex_image)?;
            Some((Kind::Codex, c, nook::procmon::started_at(c)?))
        })?;
        // Another program started from the shell (it could be the one in front): not taken as the agent's tab. Its own
        // shim above it and its own programs below it (in front through cmd.exe) are part of it.
        let own = switch::chain(found.1, top, &table);
        front.iter().all(|pid| own.contains(pid) || switch::chain(*pid, top, &table).contains(&found.1)).then_some(found)
    }

    /// Looks at shell pane `id` for Claude Code or Codex; found, it gets that agent's state from now on.
    pub(super) fn probe_shell(&mut self, id: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.panes.get_mut(&id) else { return };
        if p.kind != Kind::Shell || p.agent.is_some() || p.ended.is_some() || p.probed.is_some_and(|t| t.elapsed() < PROBE_GAP) {
            return;
        }
        p.probed = Some(Instant::now());
        let Some((kind, pid, at)) = self.agent_in_shell(id) else { return };
        let Some(p) = self.panes.get_mut(&id) else { return };
        p.agent = Some(AgentState::new(kind, now_ms()));
        p.agent_pid = Some((pid, at));
        p.want_output.store(true, Ordering::SeqCst);
        // A first check of what the screen shows now.
        self.agent_output(id, window, cx);
        cx.notify();
    }

    /// Enter in a shell (or an account move typed `claude --resume`): looks 1.5 s and 5 s after the latest one (Claude
    /// Code may set no title at all; a later Enter moves the looks later). One wait per pane at a time.
    pub(super) fn probe_shell_soon(&mut self, id: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.panes.get_mut(&id) else { return };
        if p.kind != Kind::Shell || p.agent.is_some() || p.ended.is_some() {
            return;
        }
        p.enters += 1;
        if p.probe_waiting {
            // A wait runs (an earlier command's): this Enter still gets its own look 1.5 s on, not at that wait's end
            // (one such look at a time: a paste of many lines is not many looks).
            if !p.probe_soon {
                p.probe_soon = true;
                cx.spawn_in(window, async move |ws: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
                    cx.background_executor().timer(AFTER_ENTER[0]).await;
                    let _ = cx.update(|window, app| {
                        ws.update(app, |ws, cx| {
                            if let Some(p) = ws.panes.get_mut(&id) {
                                p.probe_soon = false;
                                p.probed = None;
                            }
                            ws.probe_shell(id, window, cx);
                        })
                    });
                })
                .detach();
            }
            return;
        }
        p.probe_waiting = true;
        cx.spawn_in(window, async move |ws: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
            loop {
                let Some(enter) = ws.update(cx, |ws, _| ws.panes.get(&id).map(|p| p.enters)).ok().flatten() else { return };
                let mut found = true;
                for at in AFTER_ENTER {
                    let slept = if at == AFTER_ENTER[0] { Duration::ZERO } else { AFTER_ENTER[0] };
                    cx.background_executor().timer(at - slept).await;
                    found = cx
                        .update(|window, app| {
                            ws.update(app, |ws, cx| {
                                if let Some(p) = ws.panes.get_mut(&id) {
                                    p.probed = None;
                                }
                                ws.probe_shell(id, window, cx);
                                ws.panes.get(&id).is_none_or(|p| p.agent.is_some() || p.ended.is_some())
                            })
                        })
                        .ok()
                        .and_then(Result::ok)
                        .unwrap_or(true);
                    if found {
                        break;
                    }
                }
                // Another Enter came meanwhile: its own looks.
                let again = ws.update(cx, |ws, _| ws.panes.get(&id).is_some_and(|p| p.enters != enter)).unwrap_or(false);
                if found || !again {
                    break;
                }
            }
            let _ = ws.update(cx, |ws, _| {
                if let Some(p) = ws.panes.get_mut(&id) {
                    p.probe_waiting = false;
                }
            });
        })
        .detach();
    }

    /// A shell's Claude Code ended (its process is gone, or the pid now names another process): the pane is a shell
    /// again (true), and at once looked at for the next one (an account move has started it already).
    pub(super) fn shell_agent_ended(&mut self, id: PaneId, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(p) = self.panes.get_mut(&id) else { return false };
        let Some((pid, at)) = p.agent_pid else { return false };
        if nook::procmon::started_at(pid) == Some(at) {
            return false;
        }
        self.drop_shell_agent(id, cx);
        self.probe_shell(id, window, cx);
        // Not there yet (a new one still starting): its first title may look again at once.
        if let Some(p) = self.panes.get_mut(&id)
            && p.agent.is_none()
        {
            p.probed = None;
        }
        true
    }

    /// The pane is a plain shell again: no state, no notice, no timers for it.
    pub(super) fn drop_shell_agent(&mut self, id: PaneId, cx: &mut Context<Self>) {
        let Some(p) = self.panes.get_mut(&id) else { return };
        p.agent = None;
        p.agent_pid = None;
        p.note = None;
        p.session = None;
        p.note_looked = None;
        p.note_last = None;
        p.note_misses = 0;
        p.probed = None;
        p.want_output.store(false, Ordering::SeqCst);
        self.agent_gone(id, cx);
        cx.notify();
    }

    /// Shells whose Claude Code ended without a word on screen (the minutes tick looks).
    pub(super) fn sweep_shell_agents(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<PaneId> = self.panes.values().filter(|p| p.agent_pid.is_some()).map(|p| p.id).collect();
        for id in ids {
            self.shell_agent_ended(id, window, cx);
        }
    }
}

/// Codex's program file (a test run may name its fake's: NOOK_SMOKE_CODEX_IMAGE).
fn codex_image() -> String {
    crate::smoke::name().and(nook::paths::env("NOOK_SMOKE_CODEX_IMAGE")).map_or_else(|| "codex.exe".into(), |s| s.to_string_lossy().into_owned())
}

/// Codex run from the shell: a codex.exe of the pane's job in front of it (directly or through cmd.exe), or under
/// npm's node that is (codex.cmd: cmd.exe, node, codex.exe). Codex itself is what is followed (a `cmd /k` left
/// behind it is not Codex), and one run by another program (python, a script) is not.
fn codex_in(pids: &[u32], top: u32, table: &HashMap<u32, (u32, String)>, image: &str) -> Option<u32> {
    let named = |p: u32, n: &str| table.get(&p).is_some_and(|(_, exe)| exe.eq_ignore_ascii_case(n));
    pids.iter().copied().find(|&c| {
        named(c, image) && {
            let parent = table.get(&c).map_or(0, |(pp, _)| *pp);
            switch::in_front(c, top, table) || (parent != top && named(parent, "node.exe") && switch::in_front(parent, top, table))
        }
    })
}

impl Workspace {
    /// What pane `id` shows as (smokes).
    pub fn pane_face(&self, id: PaneId) -> Option<Kind> {
        self.panes.get(&id).map(Pane::face)
    }

    /// The Claude Code process a shell pane's state belongs to (smokes).
    pub fn pane_agent_pid(&self, id: PaneId) -> Option<u32> {
        self.panes.get(&id)?.agent_pid.map(|(pid, _)| pid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_is_found_as_itself_or_under_npm_node() {
        let t = |rows: &[(u32, u32, &str)]| -> HashMap<u32, (u32, String)> { rows.iter().map(|(k, p, n)| (*k, (*p, n.to_string()))).collect() };
        // codex.exe from the shell.
        assert_eq!(codex_in(&[10, 20], 10, &t(&[(10, 1, "pwsh.exe"), (20, 10, "codex.exe")]), "codex.exe"), Some(20));
        // npm's codex.cmd: cmd, node, codex.exe: codex.exe itself is followed.
        let npm = t(&[(10, 1, "pwsh.exe"), (30, 10, "cmd.exe"), (31, 30, "node.exe"), (32, 31, "codex.exe")]);
        assert_eq!(codex_in(&[10, 30, 31, 32], 10, &npm, "codex.exe"), Some(32));
        // `cmd /k codex`: codex.exe, not the cmd that stays.
        assert_eq!(codex_in(&[10, 20, 21], 10, &t(&[(10, 1, "pwsh.exe"), (20, 10, "cmd.exe"), (21, 20, "codex.exe")]), "codex.exe"), Some(21));
        // Run by another program (python): not Codex in front.
        assert_eq!(codex_in(&[10, 20, 21], 10, &t(&[(10, 1, "pwsh.exe"), (20, 10, "python.exe"), (21, 20, "codex.exe")]), "codex.exe"), None);
    }
}
