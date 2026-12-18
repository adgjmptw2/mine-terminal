//! What an agent pane is doing (mine's ui/agent-state.js, its tests too), read only from what it writes and what the
//! user types: running, waiting (asking the user), finished (done while nobody was looking), idle, ended.
//!
//! The screen decides: a check runs once output has been quiet a moment (1.2 s, again at 2.5 s and 8 s while still
//! unsure) and reads the bottom of the screen for the tool's own words. Titles and bells are extra hints. Nothing
//! runs while every agent is idle or waiting. Times are milliseconds from any fixed start (`now` is passed in).

use std::sync::LazyLock;

use nook::agents::Kind;
use regex::Regex;

pub const QUIET: [f64; 3] = [1200., 2500., 8000.];

/// The agents' clock: milliseconds since the first call (any fixed start will do).
pub fn now_ms() -> f64 {
    static EPOCH: LazyLock<std::time::Instant> = LazyLock::new(std::time::Instant::now);
    EPOCH.elapsed().as_secs_f64() * 1000.
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seen {
    Waiting,
    Working,
    Ready,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Starting,
    Idle,
    Running,
    Waiting,
    Finished,
    Ended,
}

impl State {
    /// mine's STATE_TEXT (nothing for idle).
    pub fn text(self) -> &'static str {
        match self {
            State::Running => "작업 중",
            State::Waiting => "확인 대기",
            State::Finished => "끝남",
            State::Ended => "종료됨",
            State::Starting | State::Idle => "",
        }
    }
}

struct Words {
    waiting: Vec<Regex>,
    working: Vec<Regex>,
    ready: Vec<Regex>,
}

fn words(waiting: &[&str], working: &[&str], ready: &[&str]) -> Words {
    // JavaScript's \b only knows ASCII word characters (mine's patterns): "권한Permission" still starts a word.
    let all = |v: &[&str]| v.iter().map(|p| Regex::new(&p.replace(r"\b", r"(?-u:\b)")).expect("agent pattern")).collect();
    Words { waiting: all(waiting), working: all(working), ready: all(ready) }
}

/// Each tool's words: asking the user, working, and ready for input (mine's PATTERNS).
static CLAUDE: LazyLock<Words> = LazyLock::new(|| {
    words(
        &[
            r"(?i)Enter to confirm\s*[·•]\s*Esc to cancel",
            r"(?i)Yes,\s*I trust this folder",
            r"(?i)Do you want to (?:proceed|make this edit|create|run|allow|continue|overwrite)\b",
            r"(?m)^\s*[❯>]\s*1\.\s*Yes\b",
        ],
        // On the status line, in brackets ("✻ Thinking… (12s · esc to interrupt)"): the words in an answer are not work.
        // (Claude Code 2.1.3xx no longer shows them: its session note says busy; workspace/agents.rs.)
        &[r"(?im)\([^()\n]*\besc to interrupt\b[^()\n]*\)\s*$"],
        &[r"(?i)\?\s*for shortcuts", r"(?i)shift\+tab to cycle", r#"(?m)^\s*[❯>]\s*(?:Try\s+"|$)"#],
    )
});
static CODEX: LazyLock<Words> = LazyLock::new(|| {
    words(
        &[
            r"(?i)enter\s+continue\s*[·•]\s*esc\s+back",
            r"(?i)›\s*1\.\s*Trust and continue",
            r"(?i)Would you like to (?:run|apply|make|allow)",
            r"(?i)Press enter to confirm or esc to cancel",
            r"(?i)›\s*1\.\s*(?:Yes|Approve|Allow|Run)\b",
        ],
        &[r"(?im)\([^()\n]*\besc to interrupt\b[^()\n]*\)\s*$"],
        &[r"(?i)›\s*Ask Codex to do anything", r"(?m)^\s*\?\s*for shortcuts\s*$", r"(?i)%\s*context left"],
    )
});
static OPENCODE: LazyLock<Words> = LazyLock::new(|| {
    words(
        &[r"\bPermission required\b", r"(?s)\bAllow once\b.*\bReject\b", r"\bAlways allow\b"],
        &[r"(?i)\besc\s+(?:again to\s+)?interrupt\b"],
        &[r"(?i)\bctrl\+p\s+commands\b", r"(?i)\btab\s+agents?\b"],
    )
});
static AGY: LazyLock<Words> = LazyLock::new(|| {
    words(
        &[r"(?i)↑/↓\s*Navigate\s*[·•]\s*enter\s*Confirm", r"(?i)Choose your color scheme:", r"(?i)\bAllow (?:once|always)\b"],
        &[r"(?m)^\s*[⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏⣷⣯⣟⡿⢿⣻⣽⣾]\s+\S", r"(?i)\b(?:esc|ctrl\+c) to (?:interrupt|cancel|stop)\b"],
        &[r"(?m)^\s*[>❯›]\s*$"],
    )
});
/// Claude Code's idle footer (the screen's last lines): shown only with its input box, never under one of its questions.
static SHORTCUTS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?im)^\s*\?\s*for shortcuts|shift\+tab to cycle\)?\s*$").unwrap());
static AGAIN_TO_EXIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)press ctrl\+c again to exit").unwrap());

fn words_of(kind: Kind) -> Option<&'static Words> {
    match kind {
        Kind::Claude => Some(&CLAUDE),
        Kind::Codex => Some(&CODEX),
        Kind::Opencode => Some(&OPENCODE),
        Kind::Agy => Some(&AGY),
        Kind::Shell => None,
    }
}

/// What the bottom lines of the screen say (last line last).
pub fn classify(kind: Kind, lines: &[String]) -> Option<Seen> {
    let w = words_of(kind)?;
    let tail = |n: usize| lines[lines.len().saturating_sub(n)..].join("\n");
    let any = |list: &[Regex], text: &str| list.iter().any(|re| re.is_match(text));
    let bottom = tail(6);
    // Claude's footer under its input box: a question's words above it are in an answer ("Do you want to proceed with
    // step 2?") or an old question already answered.
    let claude_idle = kind == Kind::Claude && SHORTCUTS.is_match(&tail(2));
    if !claude_idle && any(&w.waiting, &tail(12)) {
        return Some(Seen::Waiting);
    }
    // "press ctrl+c again to exit" is not work.
    if any(&w.working, &AGAIN_TO_EXIT.replace_all(&bottom, "")) {
        return Some(Seen::Working);
    }
    any(&w.ready, &bottom).then_some(Seen::Ready)
}

/// Replies the terminal sends for the program (focus, mouse, cursor/device reports, OSC/DCS) are not typing.
pub fn is_reply(d: &str) -> bool {
    static REPLY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\x1b\[(?:[IO]|<[\d;]+[mM]|\??[\d;]*[cRnt])$").unwrap());
    REPLY.is_match(d) || d.starts_with("\x1b]") || d.starts_with("\x1bP")
}

pub struct AgentState {
    pub kind: Kind,
    pub state: State,
    has_work: bool,
    dirty: bool,
    inputs: u64,
    cancelled: bool,
    /// When the next check is due (ms), or None.
    pub deadline: Option<f64>,
    last_output: f64,
    since: f64,
    /// When the current request started (kept across a question in between).
    pub work_started: Option<f64>,
    /// How long the last finished request took.
    pub last_duration: Option<f64>,
}

impl AgentState {
    pub fn new(kind: Kind, now: f64) -> AgentState {
        AgentState { kind, state: State::Starting, has_work: false, dirty: false, inputs: 0, cancelled: false, deadline: None, last_output: now, since: now, work_started: None, last_duration: None }
    }

    fn work(&mut self, now: f64) {
        self.has_work = true;
        if self.work_started.is_none() {
            self.work_started = Some(now);
            self.last_duration = None;
        }
    }

    /// How many times the user has typed into it (anything, Enter too).
    pub fn inputs(&self) -> u64 {
        self.inputs
    }

    /// Where the shown time counts from: the request's start while running, the question's while waiting.
    pub fn elapsed_from(&self) -> Option<f64> {
        match self.state {
            State::Running => Some(self.work_started.unwrap_or(self.since)),
            State::Waiting => Some(self.since),
            _ => None,
        }
    }

    /// What to show (starting shows as idle).
    pub fn shown(&self) -> State {
        if self.state == State::Starting { State::Idle } else { self.state }
    }

    fn set(&mut self, state: State, now: f64) -> bool {
        if self.state == state {
            return false;
        }
        self.state = state;
        self.since = now;
        true
    }

    /// The screen asks something (seen before the check did): waiting.
    pub fn ask(&mut self, now: f64) -> bool {
        self.set(State::Waiting, now)
    }

    fn check(&mut self, after: f64, now: f64) {
        self.deadline = Some(now + after);
    }

    /// Something the user typed or pasted. True when the shown state changed.
    pub fn input(&mut self, d: &str, now: f64) -> bool {
        if self.state == State::Ended || is_reply(d) {
            return false;
        }
        self.inputs += 1;
        // A chunk with Enter at the end (a paste, or text sent in one go): the text, then each Enter (one at a time,
        // not one call inside another: a paste of a million line ends must not run out of stack).
        if d.len() > 1 && !d.starts_with('\x1b') && d.ends_with('\r') {
            let before = self.shown();
            let text = d.trim_end_matches('\r');
            if !text.is_empty() {
                self.input(text, now);
            }
            for _ in 0..d.len() - text.len() {
                self.input("\r", now);
            }
            return before != self.shown();
        }
        let before = self.shown();
        let one = |set: &str| d.chars().count() == 1 && d.chars().all(|c| set.contains(c));
        if self.state == State::Waiting {
            if d == "\r" || one("123456789yYaA") {
                let next = if self.has_work { State::Running } else { State::Starting };
                self.set(next, now);
                // Answered (a "no" typed out as feedback ends with this Enter too): the request goes on.
                self.cancelled = false;
                self.check(QUIET[0], now);
            } else if d == "\x1b" || d == "\x03" || one("nN") {
                self.cancelled = true;
                self.check(QUIET[0], now);
            }
            return before != self.shown();
        }
        if d == "\r" {
            if self.dirty {
                self.dirty = false;
                self.work(now);
                self.cancelled = false;
                self.set(State::Running, now);
            }
            self.check(QUIET[0], now);
        } else if d == "\x03" || d == "\x1b" {
            if self.state == State::Running {
                self.cancelled = true;
                self.check(QUIET[0], now);
            } else if d == "\x03" {
                // Ctrl+C clears the tool's input box: nothing left to send.
                self.dirty = false;
            }
        } else if !d.starts_with('\x1b') || d.starts_with("\x1b[200~") || matches!(d, "\x1b[A" | "\x1b[B" | "\x1bOA" | "\x1bOB") {
            // Typing, a paste, or history up/down: there is something to send.
            self.dirty = true;
            if self.state == State::Finished {
                self.set(State::Idle, now);
            }
        }
        before != self.shown()
    }

    /// Output arrived: check again once it has been quiet (a check already due stays due: a tool that repaints all
    /// the time must not push a question or the end off forever).
    pub fn output(&mut self, now: f64) {
        if self.state == State::Ended {
            return;
        }
        self.last_output = self.last_output.max(now);
        if self.deadline.is_none() {
            self.check(QUIET[0], now);
        }
    }

    /// Output parsed at `at` that this state did not hear about (a hidden pane's output wakes nobody).
    pub fn saw_output_at(&mut self, at: f64) {
        self.last_output = self.last_output.max(at);
    }

    /// OSC 0/2 title: a Braille spinner in front means working.
    pub fn title(&mut self, t: &str, now: f64) -> bool {
        if self.state == State::Ended {
            return false;
        }
        if t.chars().next().is_some_and(|c| ('\u{2800}'..='\u{28ff}').contains(&c)) {
            // A question on screen stays one (the spinner goes on behind it); answering or the screen ends it.
            if self.state == State::Waiting {
                return false;
            }
            self.work(now);
            return self.set(State::Running, now);
        }
        if self.state == State::Running {
            self.deadline = Some(self.deadline.unwrap_or(f64::INFINITY).min(now + 250.));
        }
        false
    }

    pub fn bell(&mut self, now: f64) {
        if self.state != State::Ended {
            self.deadline = Some(self.deadline.unwrap_or(f64::INFINITY).min(now + 200.));
        }
    }

    /// The check: `lines` are the bottom of the screen; `attended` = the user is looking at this pane.
    #[cfg(test)]
    pub fn scan(&mut self, lines: &[String], attended: bool, now: f64) -> bool {
        self.scan_noted(lines, None, attended, now)
    }

    /// The check, with Claude Code's own word on its turn when there is one (its session note: busy, and when that
    /// last changed on this clock). A question on screen still comes first.
    pub fn scan_noted(&mut self, lines: &[String], note: Option<(bool, Option<f64>)>, attended: bool, now: f64) -> bool {
        if self.state == State::Ended {
            return false;
        }
        let before = self.shown();
        self.deadline = None;
        let mut seen = classify(self.kind, lines);
        if seen != Some(Seen::Waiting)
            && let Some((busy, changed)) = note
        {
            if busy {
                seen = Some(Seen::Working);
            } else if self.state == State::Running && changed.is_some_and(|c| self.work_started.is_some_and(|w| c >= w)) {
                // Idle since after this request started: it ended (not 8 s of silence later).
                seen = Some(Seen::Ready);
            } else if seen == Some(Seen::Working) {
                // Idle by its own word: work words on screen are in its output.
                seen = None;
            }
        }
        match seen {
            Some(Seen::Waiting) => {
                self.set(State::Waiting, now);
            }
            Some(Seen::Working) => {
                if self.state != State::Running {
                    self.work(now);
                    self.cancelled = false;
                    self.set(State::Running, now);
                }
                // Busy by its note: looked at again now and then (its end may come with no output after it).
                if note.is_some_and(|(busy, _)| busy) {
                    self.check(5000., now);
                }
            }
            Some(Seen::Ready) => {
                if matches!(self.state, State::Running | State::Waiting) {
                    self.done(attended, now);
                } else if self.state == State::Starting {
                    self.set(State::Idle, now);
                }
            }
            None if matches!(self.state, State::Running | State::Starting) => {
                // Unsure: look again later; without any words, only real silence (8 s) ends it.
                let quiet = now - self.last_output;
                if quiet < QUIET[2] {
                    let next = QUIET.iter().copied().find(|&q| q > quiet).unwrap_or(QUIET[2]);
                    self.deadline = Some(now + (next - quiet).max(200.));
                } else if self.state == State::Running {
                    self.done(attended, now);
                } else {
                    self.set(State::Idle, now);
                }
            }
            None if self.state == State::Waiting => {
                // The question went away without an answer from here (answered by mouse, or the tool moved on).
                let next = if self.has_work { State::Running } else { State::Idle };
                self.set(next, now);
                if self.state == State::Running {
                    self.check(QUIET[1], now);
                }
            }
            None => {}
        }
        before != self.shown()
    }

    fn done(&mut self, attended: bool, now: f64) {
        let real = self.has_work && !self.cancelled;
        self.last_duration = if real { self.work_started.map(|s| now - s) } else { None };
        self.work_started = None;
        self.set(if real && !attended { State::Finished } else { State::Idle }, now);
        self.has_work = false;
        self.cancelled = false;
    }

    pub fn exited(&mut self, now: f64) -> bool {
        self.deadline = None;
        self.work_started = None;
        self.set(State::Ended, now)
    }

    /// The user looked at the pane: "finished" is read.
    pub fn seen(&mut self, now: f64) -> bool {
        self.state == State::Finished && self.set(State::Idle, now)
    }
}

/// Whole minutes as "3분" / "1시간" / "1시간 5분"; nothing under a minute.
pub fn format_elapsed(ms: f64) -> String {
    let m = (ms.max(0.) / 60000.).floor() as u64;
    match m {
        0 => String::new(),
        1..=59 => format!("{m}분"),
        _ if m.is_multiple_of(60) => format!("{}시간", m / 60),
        _ => format!("{}시간 {}분", m / 60, m % 60),
    }
}

/// How long a finished request took, for a tooltip: "24초 걸림" / "3분 걸림", or "".
pub fn format_duration(ms: Option<f64>) -> String {
    match ms {
        None => String::new(),
        Some(ms) if ms < 59500. => format!("{}초 걸림", (ms / 1000.).round().max(1.)),
        Some(ms) if ms < 60000. => format!("{} 걸림", format_elapsed(60000.)),
        Some(ms) => format!("{} 걸림", format_elapsed(ms)),
    }
}

/// "작업 중 3분" / "확인 대기" / "끝남" for an agent at `now`.
pub fn state_label(a: &AgentState, now: f64) -> String {
    let text = a.shown().text();
    match a.elapsed_from().map(|f| format_elapsed(now - f)).filter(|e| !e.is_empty()) {
        Some(e) => format!("{text} {e}"),
        None => text.to_string(),
    }
}

/// Milliseconds until the next shown minute changes for any agent (+50 ms), or None when none shows one.
pub fn next_minute_delay<'a>(agents: impl IntoIterator<Item = &'a AgentState>, now: f64) -> Option<f64> {
    agents.into_iter().filter_map(|a| a.elapsed_from()).map(|from| 60000. - (now - from).rem_euclid(60000.) + 50.).reduce(f64::min)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_edges_are_ascii_like_javascript() {
        // A Korean letter right before the English words does not hide them (JavaScript's \b; Rust's is Unicode).
        assert_eq!(classify(Kind::Opencode, &l(&["권한Permission required", "tab agents"])), Some(Seen::Waiting));
    }

    #[test]
    fn many_line_ends_in_one_paste() {
        let mut a = AgentState::new(Kind::Claude, 0.);
        a.state = State::Idle;
        let paste = format!("x{}", "\r".repeat(200_000));
        a.input(&paste, 1.);
        assert_eq!(a.state, State::Running);
    }

    #[test]
    fn history_recall_in_application_cursor_mode() {
        let mut a = AgentState::new(Kind::Claude, 0.);
        a.state = State::Idle;
        a.input("\x1bOA", 1.);
        a.input("\r", 2.);
        assert_eq!(a.state, State::Running);
    }

    fn l(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn words_from_each_tool() {
        assert_eq!(classify(Kind::Claude, &l(&["✻ Thinking… (12s · esc to interrupt)"])), Some(Seen::Working));
        assert_eq!(classify(Kind::Claude, &l(&["Do you want to proceed?", "❯ 1. Yes", "  2. No"])), Some(Seen::Waiting));
        assert_eq!(classify(Kind::Claude, &l(&["╭──╮", "│ >  │", "╰──╯", "  ? for shortcuts"])), Some(Seen::Ready));
        assert_eq!(classify(Kind::Codex, &l(&["• Working (3s • esc to interrupt)"])), Some(Seen::Working));
        assert_eq!(classify(Kind::Codex, &l(&["› Ask Codex to do anything", "", "  ? for shortcuts"])), Some(Seen::Ready));
        assert_eq!(classify(Kind::Agy, &l(&["⣷  Working..."])), Some(Seen::Working));
        assert_eq!(classify(Kind::Agy, &l(&["press ctrl+c again to exit"])), None);
        assert_eq!(classify(Kind::Shell, &l(&["PS> "])), None);
    }

    #[test]
    fn terminal_replies_are_not_typing() {
        for d in ["\x1b[I", "\x1b[O", "\x1b[<0;10;5M", "\x1b[?1;2c", "\x1b[12;40R", "\x1b]11;rgb:0000/0000/0000\x07"] {
            assert!(is_reply(d), "{d:?}");
        }
        for d in ["a", "\r", "\x1b[A", "\x1b[200~x\x1b[201~"] {
            assert!(!is_reply(d), "{d:?}");
        }
    }

    #[test]
    fn a_fresh_agent_settles_to_idle_without_ever_finishing() {
        let mut now = 0.;
        let mut a = AgentState::new(Kind::Codex, now);
        a.output(now);
        now += QUIET[0];
        a.scan(&l(&["› 1. Trust and continue", "enter continue · esc back"]), false, now);
        assert_eq!(a.shown(), State::Waiting);
        a.input("\r", now);
        a.output(now);
        now += QUIET[0];
        a.scan(&l(&["› Ask Codex to do anything", "? for shortcuts"]), false, now);
        assert_eq!(a.shown(), State::Idle, "accepting the trust question is not work");
    }

    #[test]
    fn work_while_away_ends_as_finished_while_watching_as_idle() {
        for (attended, end) in [(false, State::Finished), (true, State::Idle)] {
            let mut now = 0.;
            let mut a = AgentState::new(Kind::Claude, now);
            a.scan(&l(&["? for shortcuts"]), attended, now);
            for ch in ["f", "i", "x"] {
                a.input(ch, now);
            }
            assert!(a.input("\r", now));
            assert_eq!(a.shown(), State::Running);
            a.output(now);
            now += QUIET[0];
            a.scan(&l(&["✻ Working (2s · esc to interrupt)"]), attended, now);
            assert_eq!(a.shown(), State::Running);
            assert_eq!(a.deadline, None, "no timer while the tool says it works");
            a.output(now);
            now += QUIET[0];
            a.scan(&l(&["? for shortcuts"]), attended, now);
            assert_eq!(a.shown(), end);
            if end == State::Finished {
                assert!(a.seen(now));
                assert_eq!(a.shown(), State::Idle);
            }
        }
    }

    #[test]
    fn a_question_answered_then_done_and_cancelled_work_is_not_finished() {
        let mut now = 0.;
        let mut a = AgentState::new(Kind::Claude, now);
        a.input("x", now);
        a.input("\r", now);
        a.output(now);
        now += QUIET[0];
        a.scan(&l(&["Do you want to proceed?", "❯ 1. Yes", "Enter to confirm · Esc to cancel"]), false, now);
        assert_eq!(a.shown(), State::Waiting);
        a.input("1", now);
        assert_eq!(a.shown(), State::Running);
        a.output(now);
        now += QUIET[0];
        a.scan(&l(&["? for shortcuts"]), false, now);
        assert_eq!(a.shown(), State::Finished);
        let mut b = AgentState::new(Kind::Codex, now);
        b.input("y", now);
        b.input("\r", now);
        b.input("\x1b", now);
        b.output(now);
        now += QUIET[0];
        b.scan(&l(&["› Ask Codex to do anything"]), false, now);
        assert_eq!(b.shown(), State::Idle);
    }

    #[test]
    fn no_words_unsure_checks_then_8_s_of_silence_ends_it() {
        let mut now = 0.;
        let mut a = AgentState::new(Kind::Agy, now);
        a.input("go", now);
        a.input("\r", now);
        a.output(now);
        now += QUIET[0];
        a.scan(&l(&["some text"]), false, now);
        assert_eq!(a.shown(), State::Running);
        assert_eq!(a.deadline, Some(now + (QUIET[1] - QUIET[0])));
        now += QUIET[1] - QUIET[0];
        a.scan(&l(&["some text"]), false, now);
        assert_eq!(a.shown(), State::Running);
        now += QUIET[2] - QUIET[1];
        a.scan(&l(&["some text"]), false, now);
        assert_eq!(a.shown(), State::Finished);
        assert_eq!(a.deadline, None, "nothing left to check");
    }

    #[test]
    fn a_repainting_tool_cannot_hide_a_question_or_run_forever() {
        let mut now = 0.;
        let mut a = AgentState::new(Kind::Codex, now);
        a.input("x", now);
        a.input("\r", now);
        a.output(now);
        let due = a.deadline.unwrap();
        for _ in 0..10 {
            now += 100.;
            a.output(now);
        }
        assert_eq!(a.deadline, Some(due), "repaints do not push the check");
        now = due;
        a.scan(&l(&["Would you like to run the following command?", "› 1. Yes, proceed", "enter continue · esc back"]), false, now);
        assert_eq!(a.shown(), State::Waiting);
        let mut b = AgentState::new(Kind::Agy, now);
        b.input("x", now);
        b.input("\r", now);
        let mut t = 0.;
        while t < 12000. {
            b.output(now);
            now += 500.;
            t += 500.;
            if b.deadline.is_some_and(|d| d <= now) {
                b.scan(&l(&["streaming…"]), false, now);
            }
        }
        assert_eq!(b.shown(), State::Running, "no fallback while output continues");
    }

    #[test]
    fn titles_bells_exit_and_text_sent_in_one_chunk() {
        let now = 0.;
        let mut a = AgentState::new(Kind::Claude, now);
        assert!(a.title("⠋ Working", now));
        assert_eq!(a.shown(), State::Running);
        a.bell(now);
        assert_eq!(a.deadline, Some(now + 200.));
        assert!(a.exited(now));
        assert_eq!(a.shown(), State::Ended);
        assert!(!a.input("\r", now));
        let mut b = AgentState::new(Kind::Claude, now);
        assert!(b.input("fix the tests\r", now));
        assert_eq!(b.shown(), State::Running);
        let mut c = AgentState::new(Kind::Claude, now);
        c.state = State::Waiting;
        c.input("1\r", now);
        assert_ne!(c.shown(), State::Waiting);
    }

    #[test]
    fn minutes_and_durations() {
        assert_eq!(format_elapsed(0.), "");
        assert_eq!(format_elapsed(59_999.), "");
        assert_eq!(format_elapsed(60_000.), "1분");
        assert_eq!(format_elapsed(59. * 60_000. + 59_000.), "59분");
        assert_eq!(format_elapsed(60. * 60_000.), "1시간");
        assert_eq!(format_elapsed(65. * 60_000.), "1시간 5분");
        assert_eq!(format_duration(None), "");
        assert_eq!(format_duration(Some(200.)), "1초 걸림");
        assert_eq!(format_duration(Some(24_000.)), "24초 걸림");
        assert_eq!(format_duration(Some(3. * 60_000. + 10_000.)), "3분 걸림");
    }

    #[test]
    fn running_counts_from_the_request_waiting_from_the_question() {
        let mut now = 0.;
        let mut a = AgentState::new(Kind::Claude, now);
        a.scan(&l(&["? for shortcuts"]), false, now);
        assert_eq!(state_label(&a, now), "");
        a.input("g", now);
        a.input("o", now);
        a.input("\r", now);
        assert_eq!(state_label(&a, now), "작업 중");
        now += 3. * 60_000.;
        a.output(now);
        now += QUIET[0];
        a.scan(&l(&["✻ Working (3m · esc to interrupt)"]), false, now);
        assert_eq!(state_label(&a, now), "작업 중 3분");
        a.output(now);
        now += QUIET[0];
        a.scan(&l(&["Do you want to proceed?", "❯ 1. Yes"]), false, now);
        assert_eq!(a.shown(), State::Waiting);
        now += 2. * 60_000.;
        assert_eq!(state_label(&a, now), "확인 대기 2분");
        a.input("\r", now);
        assert_eq!(state_label(&a, now), "작업 중 5분");
        a.output(now);
        now += QUIET[0];
        a.scan(&l(&["? for shortcuts"]), false, now);
        assert_eq!(state_label(&a, now), "끝남");
        assert_eq!(format_duration(a.last_duration), "5분 걸림");
        a.seen(now);
        a.input("x", now);
        a.input("\r", now);
        assert_eq!(state_label(&a, now), "작업 중");
        assert_eq!(a.last_duration, None);
    }

    #[test]
    fn one_timer_for_the_soonest_minute_change() {
        let mk = |state: State, from: f64| {
            let mut a = AgentState::new(Kind::Claude, from);
            a.state = state;
            a.since = from;
            a.work_started = Some(from);
            a
        };
        assert_eq!(next_minute_delay([], 0.), None);
        assert_eq!(next_minute_delay([&mk(State::Idle, 0.)], 0.), None);
        assert_eq!(next_minute_delay([&mk(State::Running, 0.)], 10_000.), Some(50_050.));
        let (a, b) = (mk(State::Running, 0.), mk(State::Waiting, 30_000.));
        assert_eq!(next_minute_delay([&a, &b], 60_000.), Some(30_050.));
    }

    /// A Claude request started at 0 (typed, Enter), seen idle first.
    fn claude_running() -> AgentState {
        let mut a = AgentState::new(Kind::Claude, 0.);
        a.scan(&l(&["? for shortcuts"]), false, 0.);
        a.input("x", 0.);
        a.input("\r", 0.);
        assert_eq!(a.shown(), State::Running);
        a
    }

    #[test]
    fn claude_code_s_note_says_when_it_works_and_when_it_stopped() {
        // Its input box shows while it works (2.1.3xx has no "esc to interrupt"): busy keeps it working, with a look
        // now and then.
        let mut a = claude_running();
        a.scan_noted(&l(&["⏺ Reading…", "❯ ", "  ⏵⏵ accept edits on"]), Some((true, Some(1.))), false, 1200.);
        assert_eq!(a.shown(), State::Running);
        assert_eq!(a.deadline, Some(6200.));
        // Quiet for long while busy: not an end.
        a.scan_noted(&l(&["⏺ Reading…"]), Some((true, Some(1.))), false, 20_000.);
        assert_eq!(a.shown(), State::Running);
        // Idle since before this request (not yet started on its side): the screen decides, nothing ends early.
        let mut b = claude_running();
        b.scan_noted(&l(&["⏺ Reading…"]), Some((false, Some(-5.))), false, 1200.);
        assert_eq!(b.shown(), State::Running);
        // Idle since after it started: ended, without 8 s of silence.
        a.scan_noted(&l(&["⏺ Done."]), Some((false, Some(21_000.))), false, 21_200.);
        assert_eq!(a.shown(), State::Finished);
        assert_eq!(format_duration(a.last_duration), "21초 걸림");
        // A question on screen comes before the note.
        let mut c = claude_running();
        c.scan_noted(&l(&["Do you want to proceed?", "❯ 1. Yes", "  2. No"]), Some((true, None)), false, 1200.);
        assert_eq!(c.shown(), State::Waiting);
    }

    #[test]
    fn words_in_an_answer_are_not_a_question_or_work() {
        let idle = l(&["Do you want to proceed with step 2?", "", "╭──╮", "│ >  │", "╰──╯", "  ? for shortcuts"]);
        assert_eq!(classify(Kind::Claude, &idle), Some(Seen::Ready));
        let codex = l(&["Pressing esc to interrupt stops the turn.", "", "› Ask Codex to do anything", "  ? for shortcuts"]);
        assert_eq!(classify(Kind::Codex, &codex), Some(Seen::Ready));
    }

    #[test]
    fn a_spinner_title_does_not_end_a_question() {
        let mut a = claude_running();
        a.scan(&l(&["Do you want to proceed?", "❯ 1. Yes"]), false, 1200.);
        assert_eq!(a.shown(), State::Waiting);
        assert!(!a.title("⠂ Fix the parser", 1300.));
        assert_eq!(a.shown(), State::Waiting);
        assert_eq!(a.since, 1200., "the wait keeps its start");
    }

    #[test]
    fn a_no_typed_as_feedback_still_ends_as_finished() {
        let mut a = claude_running();
        a.scan(&l(&["Do you want to proceed?", "❯ 1. Yes"]), false, 1200.);
        for ch in ["n", "o", ",", " ", "k"] {
            a.input(ch, 1300.);
        }
        a.input("\r", 1400.);
        assert_eq!(a.shown(), State::Running);
        a.scan(&l(&["? for shortcuts"]), false, 9000.);
        assert_eq!(a.shown(), State::Finished);
    }

    #[test]
    fn ctrl_c_clears_what_was_typed() {
        let mut a = AgentState::new(Kind::Claude, 0.);
        a.scan(&l(&["? for shortcuts"]), false, 0.);
        a.input("x", 0.);
        a.input("\x03", 0.);
        a.input("\r", 0.);
        assert_eq!(a.shown(), State::Idle, "an Enter on the emptied box sends nothing");
    }

    #[test]
    fn just_under_a_minute_reads_as_a_minute() {
        assert_eq!(format_duration(Some(59_400.)), "59초 걸림");
        assert_eq!(format_duration(Some(59_600.)), "1분 걸림");
    }

    #[test]
    fn an_idle_note_outweighs_work_words_in_the_output() {
        let mut a = AgentState::new(Kind::Claude, 0.);
        a.scan(&l(&["? for shortcuts"]), false, 0.);
        a.scan_noted(&l(&["  ✻ Thinking… (12s · esc to interrupt)", "  ⎿ done"]), Some((false, Some(-1.))), false, 100.);
        assert_eq!(a.shown(), State::Idle);
        assert_eq!(a.deadline, None, "no looking again every 5 s");
    }

    #[test]
    fn a_question_under_output_that_mentions_the_footer_is_a_question() {
        let lines = l(&["- shows ? for shortcuts", "Do you want to proceed?", "❯ 1. Yes", "  2. No", "Enter to confirm · Esc to cancel"]);
        assert_eq!(classify(Kind::Claude, &lines), Some(Seen::Waiting));
        // Work words inside a line of code are not the status line.
        let codex = l(&[r#"  "• Working (3s • esc to interrupt)\r\n","#, "› Ask Codex to do anything", "  ? for shortcuts"]);
        assert_eq!(classify(Kind::Codex, &codex), Some(Seen::Ready));
    }
}
