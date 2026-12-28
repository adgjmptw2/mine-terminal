//! The programs of one pane, for the list its CPU·memory chip opens and for what is left when a pane closes: who
//! started whom, their memory, the ports they listen on, and which of them must not be ended by a slip (the shell, the
//! agent itself, another mine window). Read only when asked for. Command lines are never read: they may hold secrets.
//!
//! Known limit: what a program that came and went between two looks started outside the pane's job is not found (its
//! starter is no longer there to tell); in the job it always is.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows_sys::Win32::Foundation::CloseHandle;

use crate::procmon::{Job, Table, image_name, private_ws, process_table, started_at, times_of};

/// This many of one name are a pile: one row, marked.
pub const PILE: usize = 5;
/// A program whose starter ended is marked as left over once it has run this long (a server started a moment ago is not).
pub const LEFT_OVER: Duration = Duration::from_secs(10 * 60);
/// node's only child started this soon after it is the agent itself (npm's cmd.exe, then node, then codex.exe).
const LAUNCHED: u64 = 5 * 10_000_000;
/// Agents known by name, started by the pane's shell or as the pane's own program, directly or through a launcher.
const AGENTS: [&str; 4] = ["claude.exe", "codex.exe", "agy.exe", "opencode.exe"];

/// Why a program is not offered to be ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    /// The pane's shell.
    Shell,
    /// The agent the pane runs.
    Agent,
    /// Another mine window started from the pane (what runs in it is its own and not listed).
    Mine,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Proc {
    pub pid: u32,
    /// Its start (FILETIME): with the pid it names this one process.
    pub started: u64,
    pub parent: u32,
    pub name: String,
    pub mem: u64,
    /// The TCP ports it listens on.
    pub ports: Vec<u16>,
    pub held: Option<Held>,
    /// It has a window on screen.
    pub window: bool,
    /// It, or the program it was started by, has one.
    pub windowed: bool,
    /// The program that started it has ended.
    pub orphan: bool,
    /// It runs on when the pane's console closes, as far as can be told: outside the pane's job, on a console of its
    /// own, or its starter ended.
    pub apart: bool,
    /// Outside the pane's job.
    pub stray: bool,
}

impl Proc {
    pub fn age(&self) -> Duration {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos() / 100 + 116_444_736_000_000_000;
        Duration::from_nanos((now as u64).saturating_sub(self.started).saturating_mul(100))
    }

    pub fn left_over(&self) -> bool {
        self.orphan && self.held.is_none() && self.age() >= LEFT_OVER
    }
}

/// A row of the list.
#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    One(Proc),
    /// `PILE` or more of one name, the largest first.
    Pile(String, Vec<Proc>),
}

impl Line {
    pub fn mem(&self) -> u64 {
        match self {
            Line::One(p) => p.mem,
            Line::Pile(_, all) => all.iter().map(|p| p.mem).sum(),
        }
    }
}

/// The whole PC at one moment: read once for several panes.
pub struct Look {
    table: Table,
    ports: HashMap<u32, Vec<u16>>,
    windows: HashSet<u32>,
}

impl Look {
    pub fn now() -> Look {
        Look { table: process_table(), ports: ports(), windows: windows() }
    }
}

/// Whose programs: a pane's job, the program it started (its shell or agent), and an agent running in that shell.
pub struct Of {
    pub job: std::sync::Arc<Job>,
    pub root: u32,
    /// The pane was opened as an agent's.
    pub agent_pane: bool,
    /// An agent started from the pane's shell.
    pub agent: Option<u32>,
}

/// The pane's programs (console hosts, which are part of the terminal, left out).
pub fn list(look: &Look, of: &Of) -> Vec<Proc> {
    let raws = of
        .job
        .members(Some(&look.table))
        .into_iter()
        .filter_map(|m| {
            // Its name asked of itself too: the table's may be of an earlier program with that pid.
            let name = image_name(m.pid).filter(|_| started_at(m.pid) == Some(m.started))?;
            let (parent, started) = (m.parent, m.started);
            // A parent that cannot be opened still runs; one started later is another program with its pid.
            let orphan = !look.table.contains_key(&parent) || started_at(parent).is_some_and(|p| p > started);
            Some(Raw { pid: m.pid, parent, name, started, orphan, stray: m.stray })
        })
        .collect();
    let mut out = arrange(raws, of, &look.windows);
    for p in &mut out {
        p.mem = private_ws(p.pid).unwrap_or(0);
        p.ports = look.ports.get(&p.pid).cloned().unwrap_or_default();
    }
    out
}

struct Raw {
    pid: u32,
    parent: u32,
    name: String,
    started: u64,
    orphan: bool,
    stray: bool,
}

fn is_host(name: &str) -> bool {
    ["conhost.exe", "openconsole.exe"].iter().any(|h| name.eq_ignore_ascii_case(h))
}

fn is_mine(name: &str) -> bool {
    ["mine-native.exe", "nook.exe"].iter().any(|m| name.eq_ignore_ascii_case(m))
}

fn arrange(raws: Vec<Raw>, of: &Of, windows: &HashSet<u32>) -> Vec<Proc> {
    // A console host is started by the program whose console it is.
    let own_console: HashSet<u32> = raws.iter().filter(|r| is_host(&r.name)).map(|r| r.parent).collect();
    let mut all: Vec<Proc> = raws
        .into_iter()
        .filter(|r| !is_host(&r.name))
        .map(|r| Proc {
            held: (r.pid != of.root && is_mine(&r.name)).then_some(Held::Mine),
            window: windows.contains(&r.pid),
            windowed: windows.contains(&r.pid),
            apart: r.pid != of.root && (r.stray || r.orphan || own_console.contains(&r.pid)),
            pid: r.pid,
            started: r.started,
            parent: r.parent,
            name: r.name,
            mem: 0,
            ports: Vec::new(),
            orphan: r.orphan && r.pid != of.root,
            stray: r.stray,
        })
        .collect();
    // Parents before their children.
    all.sort_by_key(|p| (p.started, p.pid));
    let mut kids: HashMap<u32, Vec<usize>> = HashMap::new();
    for (i, p) in all.iter().enumerate() {
        if !p.orphan && p.pid != of.root {
            kids.entry(p.parent).or_default().push(i);
        }
    }
    let at: HashMap<u32, usize> = all.iter().enumerate().map(|(i, p)| (p.pid, i)).collect();

    let launcher = |i: usize| ["cmd.exe", "node.exe"].iter().any(|l| all[i].name.eq_ignore_ascii_case(l));
    let below = |i: usize| kids.get(&all[i].pid).into_iter().flatten().copied();

    // The agent: the one found in the shell, or known by name in front there, with what is between; and an agent
    // pane's own program, down through the launchers it came by.
    let mut agents: Vec<usize> = Vec::new();
    let mut found: Vec<usize> = of.agent.and_then(|a| at.get(&a).copied()).into_iter().collect();
    // (An agent that is the pane's own program is it; another one it runs is a tool.)
    if let Some(&root) = at.get(&of.root).filter(|&&r| !of.agent_pane || launcher(r)) {
        let (mut look, mut been) = (vec![root], HashSet::new());
        while let Some(i) = look.pop().filter(|i| been.insert(*i)) {
            for k in below(i) {
                if AGENTS.iter().any(|a| all[k].name.eq_ignore_ascii_case(a)) {
                    found.push(k);
                } else if launcher(k) {
                    look.push(k);
                }
            }
        }
    }
    for mut i in found {
        // Up to the shell: each parent is older than its child.
        while !agents.contains(&i) {
            if all[i].pid == of.root {
                break;
            }
            agents.push(i);
            match at.get(&all[i].parent) {
                Some(&up) if !all[i].orphan => i = up,
                _ => break,
            }
        }
    }
    if let Some(&root) = at.get(&of.root) {
        if of.agent_pane {
            let mut i = root;
            agents.push(i);
            while launcher(i) {
                // cmd.exe is there for the agent alone; node may be the agent itself, running a tool.
                let cmd = all[i].name.eq_ignore_ascii_case("cmd.exe");
                match kids.get(&all[i].pid).map(Vec::as_slice) {
                    Some(&[only]) if cmd || all[only].started - all[i].started <= LAUNCHED => {
                        agents.push(only);
                        i = only;
                    }
                    _ => break,
                }
            }
        }
    }
    // An agent's second process of the same name is the agent too.
    for i in agents.clone() {
        agents.extend(below(i).filter(|&k| all[k].name.eq_ignore_ascii_case(&all[i].name) && !launcher(k)));
    }
    if let Some(&root) = at.get(&of.root).filter(|_| !of.agent_pane) {
        all[root].held = Some(Held::Shell);
    }
    for i in agents {
        all[i].held.get_or_insert(Held::Agent);
    }

    // What a program passes on to what it started; under another mine window nothing is listed.
    let mut gone = HashSet::new();
    for i in 0..all.len() {
        if all[i].orphan || all[i].pid == of.root {
            continue;
        }
        if let Some(&up) = at.get(&all[i].parent).filter(|&&up| up < i) {
            if gone.contains(&up) || all[up].held == Some(Held::Mine) {
                gone.insert(i);
            }
            all[i].windowed |= all[up].windowed;
            all[i].apart |= all[up].apart;
        }
    }
    all.into_iter().enumerate().filter(|(i, _)| !gone.contains(i)).map(|(_, p)| p).collect()
}

/// The rows as shown: the shell and the agent first, then the largest first, many of one name as one.
pub fn lines(procs: Vec<Proc>) -> Vec<Line> {
    let (held, free): (Vec<Proc>, Vec<Proc>) = procs.into_iter().partition(|p| matches!(p.held, Some(Held::Shell | Held::Agent)));
    let mut count: HashMap<String, usize> = HashMap::new();
    for p in free.iter().filter(|p| p.held.is_none()) {
        *count.entry(p.name.to_lowercase()).or_default() += 1;
    }
    let mut piles: HashMap<String, Vec<Proc>> = HashMap::new();
    let mut rest: Vec<Line> = Vec::new();
    for p in free {
        let key = p.name.to_lowercase();
        if p.held.is_none() && count[&key] >= PILE {
            piles.entry(key).or_default().push(p);
        } else {
            rest.push(Line::One(p));
        }
    }
    rest.extend(piles.into_values().map(|mut all| {
        all.sort_by(|a, b| b.mem.cmp(&a.mem).then(a.pid.cmp(&b.pid)));
        Line::Pile(all[0].name.clone(), all)
    }));
    let first = |l: &Line| match l {
        Line::One(p) => p.pid,
        Line::Pile(_, all) => all[0].pid,
    };
    rest.sort_by(|a, b| b.mem().cmp(&a.mem()).then(first(a).cmp(&first(b))));
    held.into_iter().map(Line::One).chain(rest).collect()
}

/// `pids` and everything they started that is still listed, without what is held; a program with a window of its own
/// stays unless it was picked (a browser a server opened, an editor started from another).
pub fn with_children<'a>(procs: &'a [Proc], pids: &[u32]) -> Vec<&'a Proc> {
    let mut have: HashSet<u32> = pids.iter().copied().collect();
    loop {
        let more: Vec<u32> = procs.iter().filter(|p| !p.orphan && !have.contains(&p.pid) && p.held.is_none() && have.contains(&p.parent) && !p.window).map(|p| p.pid).collect();
        if more.is_empty() {
            break;
        }
        have.extend(more);
    }
    procs.iter().filter(|p| have.contains(&p.pid) && p.held.is_none()).collect()
}

/// Those that would run on, unseen, after the pane closes; `all_end`: closing it ends its whole job (an agent's pane).
/// An agent's process outside the job too: held while its pane is there, not after.
pub fn stay(procs: &[Proc], all_end: bool) -> Vec<&Proc> {
    let apart = |p: &Proc| match p.held {
        None if !all_end => p.apart,
        None | Some(Held::Agent) => p.stray,
        Some(Held::Shell | Held::Mine) => false,
    };
    procs.iter().filter(|p| !p.windowed && apart(p)).collect()
}

/// "node.exe :3000, cmd.exe 12개": every name (what is ended is said), each with its ports.
pub fn names(procs: &[&Proc]) -> String {
    let mut seen: Vec<(&str, usize, Vec<u16>)> = Vec::new();
    for p in procs {
        match seen.iter_mut().find(|s| s.0.eq_ignore_ascii_case(&p.name)) {
            Some(s) => {
                s.1 += 1;
                s.2.extend(&p.ports);
            }
            None => seen.push((&p.name, 1, p.ports.clone())),
        }
    }
    let part = |(name, n, ports): &(&str, usize, Vec<u16>)| {
        let mut s = name.to_string();
        if *n > 1 {
            s += &format!(" {n}개");
        }
        for port in ports {
            s += &format!(" :{port}");
        }
        s
    };
    seen.iter().map(part).collect::<Vec<_>>().join(", ")
}

/// A program someone agreed to end: this very process, whether it (or what started it) had a window then, and whether
/// it was an agent's (only when its window closes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pick {
    pub pid: u32,
    pub started: u64,
    pub windowed: bool,
    pub agent: bool,
}

impl From<&Proc> for Pick {
    fn from(p: &Proc) -> Pick {
        Pick { pid: p.pid, started: p.started, windowed: p.windowed, agent: p.held == Some(Held::Agent) }
    }
}

/// Ends `picked`, as far as those panes still have them, none has come to be held and none has opened a window since (or
/// belongs to one that did). Nothing else: what they started meanwhile was not asked about. Waits a moment for them to
/// go. Returns how many still run.
pub fn end_picked(panes: &[Of], picked: &[Pick]) -> usize {
    let look = Look::now();
    let mut targets: Vec<(u32, u64)> = Vec::new();
    for of in panes {
        let ok = |p: &&Proc| {
            let Some(k) = picked.iter().find(|k| (k.pid, k.started) == (p.pid, p.started)) else { return false };
            (p.held.is_none() || (k.agent && p.held == Some(Held::Agent))) && (k.windowed || !p.windowed)
        };
        targets.extend(list(&look, of).iter().filter(ok).map(|p| (p.pid, p.started)));
    }
    end(&targets);
    let left = || targets.iter().filter(|&&(pid, at)| started_at(pid) == Some(at)).count();
    for _ in 0..40 {
        if left() == 0 {
            return 0;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    left()
}

/// Ends these very processes (pid and start), and nothing that has taken a pid since.
fn end(targets: &[(u32, u64)]) {
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, TerminateProcess};
    for &(pid, started) in targets {
        unsafe {
            let h = OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            // (None: ended already, or not ours to end.)
            if !h.is_null() {
                // Asked of the handle that is ended: no other process can come between.
                if times_of(h).is_some_and(|t| t.0 == started) {
                    TerminateProcess(h, 1);
                }
                CloseHandle(h);
            }
        }
    }
}

/// The TCP ports each process listens on (IPv4 and IPv6).
fn ports() -> HashMap<u32, Vec<u16>> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID};
    const AF_INET: u32 = 2;
    const AF_INET6: u32 = 23;
    let mut out: HashMap<u32, Vec<u16>> = HashMap::new();
    let mut add = |pid: u32, port: u32| out.entry(pid).or_default().push(u16::from_be(port as u16));
    for r in listeners::<MIB_TCPROW_OWNER_PID>(AF_INET) {
        add(r.dwOwningPid, r.dwLocalPort);
    }
    for r in listeners::<MIB_TCP6ROW_OWNER_PID>(AF_INET6) {
        add(r.dwOwningPid, r.dwLocalPort);
    }
    for p in out.values_mut() {
        p.sort_unstable();
        p.dedup();
    }
    out
}

/// The rows of one family's table of listening sockets. `R` is that family's row (4-byte aligned, as the table is: a
/// u32 count, then the rows).
fn listeners<R: Copy>(family: u32) -> Vec<R> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{GetExtendedTcpTable, TCP_TABLE_OWNER_PID_LISTENER};
    const MORE: u32 = 122; // ERROR_INSUFFICIENT_BUFFER
    let mut size = 0u32;
    let mut buf: Vec<u32> = Vec::new();
    // The table may grow between asking its size and reading it.
    for _ in 0..4 {
        let got = unsafe { GetExtendedTcpTable(if buf.is_empty() { std::ptr::null_mut() } else { buf.as_mut_ptr().cast() }, &mut size, 0, family, TCP_TABLE_OWNER_PID_LISTENER, 0) };
        match got {
            0 if !buf.is_empty() => {
                let room = (buf.len() * 4 - 4) / size_of::<R>();
                let n = (buf[0] as usize).min(room);
                return (0..n).map(|i| unsafe { std::ptr::read_unaligned(buf.as_ptr().add(1).cast::<R>().add(i)) }).collect();
            }
            0 | MORE => buf = vec![0u32; (size as usize).div_ceil(4) + 256],
            _ => break,
        }
        size = (buf.len() * 4) as u32;
    }
    Vec::new()
}

/// The processes with a window on screen, but this one.
fn windows() -> HashSet<u32> {
    use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible};
    unsafe extern "system" fn one(h: HWND, out: LPARAM) -> windows_sys::core::BOOL {
        unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(h, &mut pid);
            let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            // (Some programs keep a "visible" window of no size.)
            let seen = IsWindowVisible(h) != 0 && GetWindowRect(h, &mut r) != 0 && r.right > r.left && r.bottom > r.top;
            if pid != std::process::id() && seen {
                (*(out as *mut HashSet<u32>)).insert(pid);
            }
        }
        1
    }
    let mut out = HashSet::new();
    unsafe { EnumWindows(Some(one), (&raw mut out) as LPARAM) };
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEC: u64 = 10_000_000;

    fn raw(pid: u32, parent: u32, name: &str, sec: u64) -> Raw {
        Raw { pid, parent, name: name.into(), started: sec * SEC, orphan: false, stray: false }
    }

    fn of(root: u32, agent_pane: bool, agent: Option<u32>) -> Of {
        Of { job: Job::new(false).unwrap(), root, agent_pane, agent }
    }

    fn held(all: &[Proc]) -> Vec<(u32, Held)> {
        all.iter().filter_map(|p| Some((p.pid, p.held?))).collect()
    }

    fn proc(pid: u32, parent: u32, name: &str, mem: u64) -> Proc {
        Proc { pid, started: 1, parent, name: name.into(), mem, ports: vec![], held: None, window: false, windowed: false, orphan: false, apart: false, stray: false }
    }

    #[test]
    fn the_shell_and_the_agent_in_it_are_held() {
        // powershell → cmd (npm's shim) → claude → its helper, a tool's bash with a console of its own.
        let raws = vec![
            raw(10, 1, "powershell.exe", 0),
            raw(20, 10, "cmd.exe", 5),
            raw(21, 20, "claude.exe", 5),
            raw(22, 21, "claude.exe", 9),
            raw(23, 21, "bash.exe", 60),
            raw(24, 23, "conhost.exe", 60),
            raw(25, 23, "node.exe", 61),
            raw(26, 21, "powershell.exe", 61),
        ];
        let all = arrange(raws, &of(10, false, Some(21)), &HashSet::new());
        assert_eq!(held(&all), [(10, Held::Shell), (20, Held::Agent), (21, Held::Agent), (22, Held::Agent)]);
        assert!(all.iter().all(|p| p.name != "conhost.exe"));
        // The tool and its child have a console apart from the pane's; the helper does not.
        assert_eq!(all.iter().filter(|p| p.apart).map(|p| p.pid).collect::<Vec<_>>(), [23, 25]);
        assert_eq!(stay(&all, false).iter().map(|p| p.pid).collect::<Vec<_>>(), [23, 25]);
        assert!(stay(&all, true).is_empty());
    }

    #[test]
    fn an_agent_pane_holds_its_launchers_only() {
        let npm = || vec![raw(10, 1, "cmd.exe", 0), raw(11, 10, "node.exe", 0), raw(12, 11, "codex.exe", 1)];
        let mut raws = npm();
        raws.push(raw(13, 12, "node.exe", 2));
        assert_eq!(held(&arrange(raws, &of(10, true, None), &HashSet::new())), [(10, Held::Agent), (11, Held::Agent), (12, Held::Agent)]);
        // The agent itself is held however late it came and whatever else its launcher runs.
        let mut raws = npm();
        (raws[1].started, raws[2].started) = (9 * SEC, 30 * SEC);
        raws.push(raw(14, 11, "git.exe", 31));
        assert_eq!(held(&arrange(raws, &of(10, true, None), &HashSet::new())), [(10, Held::Agent), (11, Held::Agent), (12, Held::Agent)]);
        let raws = vec![raw(10, 1, "claude.exe", 0), raw(11, 10, "codex.exe", 1)];
        assert_eq!(held(&arrange(raws, &of(10, true, None), &HashSet::new())), [(10, Held::Agent)]);
        // An agent that is node itself: the one tool it runs later is not it.
        let raws = vec![raw(10, 1, "node.exe", 0), raw(11, 10, "bash.exe", 40)];
        assert_eq!(held(&arrange(raws, &of(10, true, None), &HashSet::new())), [(10, Held::Agent)]);
    }

    #[test]
    fn an_agent_typed_in_a_shell_is_held_by_its_name() {
        // codex through npm's shim; agy run by a tool of claude's is a tool, not the agent in front.
        let raws = vec![
            raw(10, 1, "pwsh.exe", 0),
            raw(11, 10, "cmd.exe", 50),
            raw(12, 11, "node.exe", 50),
            raw(13, 12, "codex.exe", 51),
            raw(14, 10, "claude.exe", 90),
            raw(15, 14, "bash.exe", 95),
            raw(16, 15, "agy.exe", 95),
            raw(17, 10, "node.exe", 99),
        ];
        let all = arrange(raws, &of(10, false, None), &HashSet::new());
        let got: Vec<u32> = held(&all).iter().map(|h| h.0).collect();
        assert_eq!(got, [10, 11, 12, 13, 14]);
        // However many launchers it came by.
        let raws = vec![raw(10, 1, "pwsh.exe", 0), raw(11, 10, "cmd.exe", 1), raw(12, 11, "node.exe", 1), raw(13, 12, "cmd.exe", 1), raw(14, 13, "node.exe", 2), raw(15, 14, "codex.exe", 2)];
        assert_eq!(held(&arrange(raws, &of(10, false, None), &HashSet::new())).len(), 6);
    }

    #[test]
    fn another_mine_window_is_one_row() {
        let raws = vec![raw(10, 1, "powershell.exe", 0), raw(11, 10, "mine-native.exe", 5), raw(12, 11, "powershell.exe", 6), raw(13, 12, "node.exe", 7), raw(14, 10, "node.exe", 8)];
        let all = arrange(raws, &of(10, false, None), &HashSet::new());
        assert_eq!(all.iter().map(|p| p.pid).collect::<Vec<_>>(), [10, 11, 14]);
        assert_eq!(held(&all), [(10, Held::Shell), (11, Held::Mine)]);
    }

    #[test]
    fn programs_with_a_window_are_not_left_behind_unseen() {
        let mut code = raw(11, 10, "Code.exe", 5);
        code.stray = true;
        let mut lost = raw(13, 99, "cmd.exe", 5);
        lost.orphan = true;
        let raws = vec![raw(10, 1, "powershell.exe", 0), code, raw(12, 11, "Code.exe", 6), lost];
        let all = arrange(raws, &of(10, false, None), &HashSet::from([11]));
        assert_eq!(all.iter().filter(|p| p.windowed).map(|p| p.pid).collect::<Vec<_>>(), [11, 12]);
        assert_eq!(stay(&all, false).iter().map(|p| p.pid).collect::<Vec<_>>(), [13]);
        assert!(all.iter().find(|p| p.pid == 13).unwrap().left_over());
        // An agent's own process outside the job outlives its pane.
        let mut second = raw(12, 11, "agy.exe", 6);
        second.stray = true;
        let all = arrange(vec![raw(10, 1, "powershell.exe", 0), raw(11, 10, "agy.exe", 5), second], &of(10, false, None), &HashSet::new());
        assert_eq!(held(&all).len(), 3);
        assert_eq!(stay(&all, false).iter().map(|p| (p.pid, Pick::from(*p).agent)).collect::<Vec<_>>(), [(12, true)]);
    }

    #[test]
    fn many_of_one_name_are_one_row() {
        let mut all: Vec<Proc> = (0..PILE as u32).map(|i| proc(100 + i, 10, if i == 0 { "CMD.exe" } else { "cmd.exe" }, 2)).collect();
        all.push(proc(50, 10, "node.exe", 7));
        all.push(proc(51, 10, "python.exe", 90));
        let mut shell = proc(10, 1, "powershell.exe", 1);
        shell.held = Some(Held::Shell);
        all.push(shell);
        let got: Vec<(u64, usize)> = lines(all.clone()).iter().map(|l| (l.mem(), if let Line::Pile(_, p) = l { p.len() } else { 1 })).collect();
        assert_eq!(got, [(1, 1), (90, 1), (10, PILE), (7, 1)]);
        all.remove(0);
        assert!(lines(all).iter().all(|l| matches!(l, Line::One(_))));
    }

    #[test]
    fn ending_one_takes_what_it_started_but_nothing_held() {
        let mut other = proc(4, 2, "mine-native.exe", 1);
        other.held = Some(Held::Mine);
        let all = [proc(1, 0, "cmd.exe", 1), proc(2, 1, "node.exe", 1), proc(3, 2, "esbuild.exe", 1), other, proc(5, 0, "node.exe", 1)];
        assert_eq!(with_children(&all, &[1]).iter().map(|p| p.pid).collect::<Vec<_>>(), [1, 2, 3]);
        assert!(with_children(&all, &[4]).is_empty());
        // What has a window of its own stays, unless picked (its own helpers with it).
        let mut all = [proc(1, 0, "node.exe", 1), proc(2, 1, "chrome.exe", 1), proc(3, 2, "chrome.exe", 1)];
        (all[1].window, all[1].windowed, all[2].windowed) = (true, true, true);
        assert_eq!(with_children(&all, &[1]).len(), 1);
        assert_eq!(with_children(&all, &[2]).len(), 2);
        (all[0].window, all[2].window) = (true, true);
        assert_eq!(with_children(&all, &[1]).len(), 1);
        assert_eq!(with_children(&all, &[2]).len(), 1);
    }

    #[test]
    fn names_are_all_said() {
        let mut a = proc(1, 0, "node.exe", 1);
        a.ports = vec![3000, 5173];
        let (b, c, d, e, f) = (proc(2, 0, "cmd.exe", 1), proc(3, 0, "cmd.exe", 1), proc(4, 0, "a.exe", 1), proc(5, 0, "b.exe", 1), proc(6, 0, "c.exe", 1));
        assert_eq!(names(&[&a, &b, &c]), "node.exe :3000 :5173, cmd.exe 2개");
        assert_eq!(names(&[&a, &b, &c, &d, &e, &f]), "node.exe :3000 :5173, cmd.exe 2개, a.exe, b.exe, c.exe");
    }

    #[test]
    fn a_listening_port_is_found() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let six = std::net::TcpListener::bind("[::1]:0");
        let mine = ports().remove(&std::process::id()).unwrap_or_default();
        assert!(mine.contains(&l.local_addr().unwrap().port()), "{mine:?}");
        if let Ok(six) = six {
            assert!(mine.contains(&six.local_addr().unwrap().port()), "{mine:?}");
        }
    }

    fn until(what: impl Fn() -> bool) -> bool {
        let t = std::time::Instant::now();
        while !what() {
            if t.elapsed() > Duration::from_secs(10) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        true
    }

    /// Not a test: what `what_broke_away…` runs inside the job. Starts a ping outside it, and ends.
    #[test]
    #[ignore]
    fn starts_one_outside_the_job() {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::{CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW};
        if std::env::var_os("NOOK_TEST_BREAKAWAY").is_none() {
            return;
        }
        std::process::Command::new("ping.exe").args(["-n", "30", "127.0.0.1"]).creation_flags(CREATE_BREAKAWAY_FROM_JOB | CREATE_NO_WINDOW).spawn().unwrap();
        std::thread::sleep(Duration::from_secs(3));
    }

    #[test]
    fn what_broke_away_is_found_kept_and_ended_by_its_start() {
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
        let job = Job::new(true).unwrap();
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
        cmd.args(["--exact", "procs::tests::starts_one_outside_the_job", "--ignored"]).env("NOOK_TEST_BREAKAWAY", "1").stdout(std::process::Stdio::null());
        let mut starter = job.start(&mut cmd, CREATE_NO_WINDOW).unwrap();
        let ping = || {
            let table = process_table();
            job.members(Some(&table)).into_iter().find(|p| table.get(&p.pid).is_some_and(|t| t.1.eq_ignore_ascii_case("ping.exe")))
        };
        assert!(until(|| ping().is_some()), "never found");
        let found = ping().unwrap();
        let pid = found.pid;
        assert!(found.stray && found.parent == starter.id() && !job.pids().contains(&pid));
        // Still the pane's after its starter ended, which leaves it an orphan; its memory counts, alone by then.
        starter.wait().unwrap();
        assert_eq!(ping(), Some(found));
        assert!(until(|| job.pids().is_empty()), "{:?}", job.pids());
        assert!(job.usage(None).unwrap().1 > 100 << 10);
        let of = Of { job, root: 0, agent_pane: false, agent: None };
        let all = list(&Look::now(), &of);
        let p = all.iter().find(|p| p.pid == pid).unwrap();
        assert!(p.stray && p.orphan && p.apart && p.mem > 0, "{p:?}");
        assert_eq!(stay(&all, true).len(), 1);
        // Another start is another process, left alone.
        end(&[(pid, p.started - 1)]);
        assert_eq!(started_at(pid), Some(p.started));
        let of = [of];
        assert_eq!(end_picked(&of, &[Pick { started: p.started - 1, ..Pick::from(p) }]), 0);
        assert_eq!(started_at(pid), Some(p.started));
        assert_eq!(end_picked(&of, &[Pick::from(p)]), 0);
        assert!(until(|| started_at(pid) != Some(p.started)), "still runs");
        assert!(list(&Look::now(), &of[0]).is_empty());
    }
}
