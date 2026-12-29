//! The group chat talks by itself: while the pipeline panel is open, the Claude Code sessions in this mine's panes are
//! followed through their own logs (`talk_model`), what happens is written into the panel's log (`events.jsonl`), and
//! OpenCode puts it into the words of Claude, ChatGPT and Gemini. Only while OpenCode is installed and signed in (the
//! user, 12/28); nothing is written, asked or run otherwise, nor once the panel closes. No script or Python needed.
//!
//! OpenCode runs in a folder of its own with an agent that has no tool (`talk_model::agent_file`): words that came
//! from a file or a web page into the conversation cannot make it read or run anything. If it uses one all the same,
//! the answer is dropped and it is not asked again. Its own server (`--standalone`) ends with it.
//!
//! A session whose room other scripts write (their lines name it) is left to them.

use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use nook::pipeline::{FIRST_TAIL, Tail, append, events_path, local_now, look};
use serde_json::{Value, json};

use crate::talk_model::{self as tm, Act, Session, Step, Told};

/// How often the logs are looked at (one metadata call each), and while lines wait for their turn to appear.
const TICK: Duration = Duration::from_secs(1);
const TICK_SAYING: Duration = Duration::from_millis(250);
/// What happens within this long after a moment worth talking about goes into the same talk.
const GATHER: Duration = Duration::from_secs(3);
/// Claude's turn over, no more is coming.
const GATHER_OVER: Duration = Duration::from_secs(1);
/// Between two talks of one room while Claude is at work there, and of any two.
const ROOM_GAP: Duration = Duration::from_secs(15);
const ANY_GAP: Duration = Duration::from_secs(5);
/// A test run waits a tenth of all these.
fn paced(d: Duration) -> Duration {
    if crate::smoke::name().is_some() { d / 10 } else { d }
}
/// A long turn is talked about on the way, this often at most.
const MIDWAY: Duration = Duration::from_secs(4 * 60);
const MIDWAY_TOOLS: u32 = 3;
/// At most this many talks in an hour, and in one run of mine.
const PER_HOUR: usize = 60;
const PER_RUN: u32 = 400;
/// A session's last turn is still talked about when the panel opens this long after it (ms).
const FRESH_MS: i64 = 30 * 60 * 1000;
const ANSWER_WAIT: Duration = Duration::from_secs(40);
/// Asked to think little it takes 2 to 4 s, where it thought for up to 23 s over a hundred words.
const LOW: &str = "#low";
const LOW_WAIT: Duration = Duration::from_secs(25);
const CHECK_WAIT: Duration = Duration::from_secs(25);
/// After this many answers in a row that did not come: a rest.
const FAILS: u32 = 3;
const REST: Duration = Duration::from_secs(5 * 60);
/// A sign-in seen this recently is not checked again, when the panel opens or before asking.
const STILL_GOOD: Duration = Duration::from_secs(10 * 60);
const MAX_OUT: usize = 1024 * 1024;
/// A session missing from the panes this long is over (its note may only have been caught mid-write).
const GONE: Duration = Duration::from_secs(8);
/// A session's log not in its usual place is looked for in the other projects' folders this often.
const LOOK_AGAIN: Duration = Duration::from_secs(20);

/// A Claude Code session running in one of the panes.
#[derive(Clone, Debug, PartialEq)]
pub struct Live {
    pub session: String,
    /// Its log is `<dir>\projects\<folder>\<session>.jsonl` (or in another folder there, when it moved).
    pub dir: PathBuf,
    pub folder: String,
    pub pane: String,
    pub pid: u32,
    pub cwd: String,
    /// The name its user gave it (`/rename`), as it may be shown; "" for none.
    pub name: String,
}

/// What the panel is told.
#[derive(Clone, Debug)]
pub enum Heard {
    State(State),
    /// OpenCode is writing this session's lines now; None: no one's.
    Asking(Option<String>),
}

/// Why the three talk or not: what the panel says.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum State {
    /// Turned off in the settings (or a run that must not ask anyone).
    #[default]
    Off,
    Checking,
    NoCli,
    NoLogin,
    /// Signed in, but none of its models is one to pick unasked.
    NoModel,
    /// OpenCode with this model writes the lines.
    Ready(String),
    /// Several answers did not come: asked again later.
    Resting,
    /// It used a tool it must not have.
    Unsafe,
}

#[derive(Debug, PartialEq)]
enum Fail {
    /// Closed while asking.
    Stopped,
    Tool,
    SignIn,
    Late,
    Other(String),
}

type Lines = Vec<(&'static str, String)>;

enum Cmd {
    Live(Vec<Live>),
    Checked(State),
    Answer(String, Result<Lines, Fail>),
    Retry,
    Stop,
}

/// Running until dropped.
pub struct Talk {
    tx: Sender<Cmd>,
    stop: Arc<AtomicBool>,
    pub model: String,
}

impl Talk {
    /// `model`: the user's pick, "" for mine's; `run`: this mine's run id; `send` hears of every change.
    pub fn start(model: String, run: String, send: impl Fn(Heard) -> bool + Send + 'static) -> Talk {
        let (tx, rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let r = Room {
            path: events_path(),
            run,
            model: model.clone(),
            state: State::Checking,
            send: Box::new(send),
            tx: tx.clone(),
            stop: Arc::clone(&stop),
            told: HashMap::new(),
            tail: Tail::default(),
            follow: HashMap::new(),
            asking: false,
            checking: false,
            sweep: Some(Instant::now() + GONE),
        };
        let _ = std::thread::Builder::new().name("talk".into()).spawn(move || r.run(rx));
        Talk { tx, stop, model }
    }

    /// The sessions in the panes now.
    pub fn live(&self, v: Vec<Live>) {
        let _ = self.tx.send(Cmd::Live(v));
    }

    /// Looks for OpenCode again.
    pub fn retry(&self) {
        let _ = self.tx.send(Cmd::Retry);
    }
}

impl Drop for Talk {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.tx.send(Cmd::Stop);
    }
}

/// A session being followed.
struct Follow {
    live: Live,
    /// Its log, once found; and when all of the projects were last looked through for it.
    log: Option<PathBuf>,
    looked: Option<Instant>,
    /// Not in the panes since then.
    gone: Option<Instant>,
    tail: Tail,
    s: Session,
    /// How it stood when OpenCode was asked: the turn, and Claude at work.
    asked: (String, bool),
    /// An answer had nothing to show, and it stood like this: asked once more, not again and again.
    again: (String, bool),
    /// Its log so far has been read.
    primed: bool,
    /// When to talk about what is new.
    due: Option<Instant>,
    /// When it was last talked about, and that or when it was first seen.
    talked: Option<Instant>,
    since: Instant,
    /// Its room as written: a request is in it, and it shows as over.
    begun: bool,
    over: bool,
    out: VecDeque<(&'static str, String)>,
    next_out: Instant,
}

impl Follow {
    /// What was said about it is not true any more: another turn, or this one ended meanwhile ("아직 보고 있어").
    fn late(&self) -> bool {
        self.asked.0 != self.s.turn || self.asked.1 && !self.s.open
    }
}

struct Room {
    path: PathBuf,
    run: String,
    model: String,
    state: State,
    send: Box<dyn Fn(Heard) -> bool + Send>,
    tx: Sender<Cmd>,
    stop: Arc<AtomicBool>,
    told: HashMap<String, Told>,
    tail: Tail,
    follow: HashMap<String, Follow>,
    asking: bool,
    checking: bool,
    /// Rooms an ended Claude Code left "at work" are looked for once, a while after the start.
    sweep: Option<Instant>,
}

/// What holds for as long as mine runs, however often the panel opens and closes.
struct Kept {
    /// The last good look at OpenCode: (the model asked for, what came, when).
    good: Option<(String, State, Instant)>,
    /// It used a tool: never asked again.
    stopped: bool,
    /// The last look that came to anything found it signed in (a rest does not change it).
    connected: bool,
    last_asked: Option<Instant>,
    asked: VecDeque<Instant>,
    count: u32,
    fails: u32,
    rest_until: Option<Instant>,
    /// Models that cannot be asked to think little.
    no_low: Vec<String>,
}

static KEPT: Mutex<Kept> = Mutex::new(Kept { good: None, stopped: false, connected: false, last_asked: None, asked: VecDeque::new(), count: 0, fails: 0, rest_until: None, no_low: Vec::new() });

fn kept() -> std::sync::MutexGuard<'static, Kept> {
    KEPT.lock().unwrap_or_else(|e| e.into_inner())
}

fn now_utc() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

impl Room {
    fn run(mut self, rx: Receiver<Cmd>) {
        self.read_log();
        let known = {
            let k = kept();
            match &k.good {
                _ if k.stopped => Some(State::Unsafe),
                _ if k.rest_until.is_some_and(|t| t > Instant::now()) => Some(State::Resting),
                Some((m, st, at)) if *m == self.model && at.elapsed() < STILL_GOOD => Some(st.clone()),
                _ => None,
            }
        };
        match known {
            Some(st) => self.set(st),
            None => self.check(),
        }
        loop {
            let saying = self.follow.values().any(|f| !f.out.is_empty());
            match rx.recv_timeout(if saying { TICK_SAYING } else { TICK }) {
                Ok(Cmd::Stop) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(Cmd::Live(v)) => self.live(v),
                Ok(Cmd::Checked(st)) => {
                    self.checking = false;
                    {
                        let mut k = kept();
                        k.connected = matches!(st, State::Ready(_)) || st == State::Resting && k.connected;
                        k.good = matches!(st, State::Ready(_)).then(|| (self.model.clone(), st.clone(), Instant::now()));
                        k.rest_until = (st == State::Resting).then(|| Instant::now() + REST);
                    }
                    if self.state != State::Unsafe {
                        self.set(st);
                    }
                }
                Ok(Cmd::Answer(session, r)) => {
                    // Judged by how things stand now.
                    self.read_log();
                    if self.on() {
                        self.follow_all();
                    }
                    self.answer(&session, r);
                }
                Ok(Cmd::Retry) => {
                    if !matches!(self.state, State::Checking | State::Unsafe) {
                        kept().fails = 0;
                        self.check();
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            if self.stop.load(Ordering::Acquire) {
                break;
            }
            self.step();
        }
        // Lines still waiting are dropped: nothing is written once the panel is closed.
    }

    /// OpenCode is connected: only then is anything written. Resting, it is all the same: the room goes on, only the
    /// talk waits.
    fn on(&self) -> bool {
        matches!(self.state, State::Ready(_)) || self.state == State::Resting && kept().connected
    }

    fn set(&mut self, st: State) {
        self.state = st.clone();
        let _ = (self.send)(Heard::State(st));
    }

    fn check(&mut self) {
        self.set(State::Checking);
        self.look_again();
    }

    /// Asks OpenCode whether it is still signed in; what the panel says stays until the answer.
    fn look_again(&mut self) {
        if std::mem::replace(&mut self.checking, true) {
            return;
        }
        let (tx, model, stop) = (self.tx.clone(), self.model.clone(), Arc::clone(&self.stop));
        let _ = std::thread::Builder::new().name("talk-check".into()).spawn(move || {
            let _ = tx.send(Cmd::Checked(check(&model, &stop)));
        });
    }

    /// The panel's log, as far as it was written: what other scripts say, and this room's own lines.
    fn read_log(&mut self) {
        if let Some((reset, lines, _)) = look(&self.path, &mut self.tail, FIRST_TAIL) {
            if reset {
                self.told.clear();
            }
            for v in lines.iter().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
                tm::told(&mut self.told, &v);
            }
        }
    }

    fn live(&mut self, v: Vec<Live>) {
        let mut gone = Vec::new();
        for (id, f) in &mut self.follow {
            if v.iter().any(|l| l.session == *id) {
                f.gone = None;
            } else if f.gone.get_or_insert_with(Instant::now).elapsed() >= paced(GONE) {
                gone.push(id.clone());
            }
        }
        for id in gone {
            // Its Claude Code ended: the room is not left "at work".
            let Some(mut f) = self.follow.remove(&id) else { continue };
            if !self.on() {
                // Nothing is written now: closed when it is connected again.
                self.sweep = Some(Instant::now());
                continue;
            }
            if !self.mine(&id) {
                continue;
            }
            // Its last words first, wherever its log is by now.
            f.looked = None;
            self.follow_one(&mut f);
            if f.begun && !f.over {
                for s in &f.s.steps {
                    self.write(&f.live, json!({"actor": s.who, "kind": s.kind, "step_id": s.id, "status": "skipped", "summary": {"reason": "Claude가 먼저 끝났어요"}}));
                }
                self.done_line(&mut f);
            }
        }
        for l in v {
            match self.follow.get_mut(&l.session) {
                Some(f) => {
                    if (&f.live.dir, &f.live.folder) != (&l.dir, &l.folder) {
                        f.log = None;
                    }
                    f.live = l;
                }
                None => {
                    let f = Follow {
                        live: l.clone(),
                        log: None,
                        looked: None,
                        gone: None,
                        asked: Default::default(),
                        again: Default::default(),
                        tail: Tail::default(),
                        s: Session::default(),
                        primed: false,
                        due: None,
                        talked: None,
                        since: Instant::now(),
                        begun: false,
                        over: false,
                        out: VecDeque::new(),
                        next_out: Instant::now(),
                    };
                    self.follow.insert(l.session.clone(), f);
                }
            }
        }
    }

    /// Whether this session's room is this program's to write.
    fn mine(&self, session: &str) -> bool {
        !self.told.get(session).is_some_and(|t| t.theirs)
    }

    /// One line into the panel's log, with what puts it into its session's room.
    fn write(&self, l: &Live, mut e: Value) {
        e["t"] = json!(local_now());
        e["src"] = json!("mine");
        e["session"] = json!(l.session);
        e["task_id"] = json!(format!("mine-{}", l.session));
        e["repo"] = json!(l.cwd.replace('\\', "/").trim_end_matches('/').to_lowercase());
        if let Err(err) = append(&self.path, &e) {
            crate::log(&format!("talk: {err}"));
        }
    }

    fn say(&self, session: &str, who: &str, say: &str) {
        if let Some(f) = self.follow.get(session)
            && self.mine(session)
        {
            self.write(&f.live, json!({"actor": who, "kind": "say", "say": say, "by": "opencode"}));
        }
    }

    /// Rooms of this program left "at work" by a Claude Code that ended while no panel was open.
    fn sweep(&mut self) {
        let at_work = |t: &Told| !t.theirs && !t.turns.is_empty() && !t.done && t.pid != 0;
        let left: Vec<(String, Told)> = self
            .told
            .iter()
            .filter(|(id, t)| at_work(t) && !self.follow.contains_key(*id))
            // Its process is gone, or runs another session by now.
            .filter(|(_, t)| nook::procmon::started_at(t.pid).is_none() || self.follow.values().any(|f| f.live.pid == t.pid))
            .map(|(id, t)| (id.clone(), t.clone()))
            .collect();
        for (session, t) in left {
            let l = Live { session, dir: PathBuf::new(), folder: String::new(), pane: String::new(), pid: t.pid, cwd: t.repo, name: String::new() };
            for s in t.open.values() {
                self.write(&l, json!({"actor": s.who, "kind": s.kind, "step_id": s.id, "status": "skipped", "summary": {"reason": "결과를 확인하지 못했어요"}}));
            }
            self.write(&l, json!({"actor": "claude", "kind": "next", "summary": {"decision": "done"}}));
        }
    }

    fn step(&mut self) {
        self.read_log();
        if self.state == State::Resting && !self.checking && kept().rest_until.is_none_or(|t| Instant::now() >= t) {
            // One answer that does not come and it rests again.
            kept().fails = FAILS - 1;
            self.check();
        }
        if kept().stopped && self.state != State::Unsafe {
            crate::log("talk: OpenCode used a tool; not asked again");
            self.set(State::Unsafe);
        }
        if !self.on() {
            return;
        }
        if self.sweep.is_some_and(|t| Instant::now() >= t) {
            self.sweep = None;
            self.sweep();
        }
        self.follow_all();
        if let State::Ready(model) = self.state.clone() {
            self.ask(&model);
        }
        let ids: Vec<String> = self.follow.keys().cloned().collect();
        for id in &ids {
            let Some(f) = self.follow.get_mut(id).filter(|f| Instant::now() >= f.next_out) else { continue };
            let Some((who, say)) = f.out.pop_front() else { continue };
            // The next one takes as long as a quick typist would.
            let next = f.out.front().map_or(0, |n| n.1.chars().count() as u64);
            f.next_out = Instant::now() + Duration::from_millis((700 + next * 40).min(3000));
            self.say(id, who, &say);
        }
    }

    fn follow_all(&mut self) {
        let ids: Vec<String> = self.follow.keys().cloned().collect();
        for id in ids {
            // Taken out for the while: what it finds is written through `self`.
            let Some(mut f) = self.follow.remove(&id) else { continue };
            if self.mine(&id) {
                self.follow_one(&mut f);
            } else {
                f.out.clear();
                f.due = None;
            }
            self.follow.insert(id, f);
        }
    }

    fn start_line(&self, f: &mut Follow) {
        (f.begun, f.over) = (true, false);
        let title = [&f.live.name, &f.s.named, &f.s.title].into_iter().find(|t| !t.is_empty()).unwrap_or(&f.s.request).clone();
        self.write(
            &f.live,
            json!({"actor": "claude", "kind": "start", "title": title, "turn": f.s.turn, "pane": f.live.pane, "mine_run": self.run, "claude_pid": f.live.pid.to_string()}),
        );
    }

    /// A request, in the room: its start (not over a step still going: that would end its "입력 중"), and its words
    /// unless they were written there.
    fn asked_line(&self, f: &mut Follow) {
        if !f.begun || f.s.steps.is_empty() {
            self.start_line(f);
        }
        if !f.s.from_room && !f.s.request.is_empty() {
            self.write(&f.live, json!({"actor": "user", "kind": "say", "say": f.s.request, "turn": f.s.turn}));
        }
    }

    fn begin_line(&self, f: &Follow, s: &Step) {
        self.write(&f.live, json!({"actor": s.who, "kind": s.kind, "phase": "begin", "step_id": s.id, "to": s.who}));
    }

    fn end_line(&self, f: &Follow, s: &Step, ok: bool, sec: Option<i64>) {
        let mut e = json!({"actor": s.who, "kind": s.kind, "step_id": s.id, "status": if ok { "ok" } else { "error" }});
        if ok {
            e["say"] = json!(match s.kind {
                "plan" => "계획 보냈어",
                "review" => "검수 끝났어",
                _ => "다 했어",
            });
        }
        if let Some(n) = sec {
            e["sec"] = json!(n);
        }
        self.write(&f.live, e);
    }

    fn done_line(&self, f: &mut Follow) {
        f.over = true;
        self.write(&f.live, json!({"actor": "claude", "kind": "next", "summary": {"decision": "done"}}));
    }

    fn follow_one(&self, f: &mut Follow) {
        self.catch_up(f);
        // Lines still waiting to appear that are not true any more; and nothing at all is said about a turn the user
        // stopped, whatever it left running comes back with.
        if f.late() || f.s.cut {
            f.out.clear();
        }
        if f.s.cut {
            f.due = None;
        }
    }

    /// What the session's log says that the room does not.
    fn catch_up(&self, f: &mut Follow) {
        if f.log.is_none() {
            let all = f.looked.is_none_or(|t| t.elapsed() >= LOOK_AGAIN);
            if all {
                f.looked = Some(Instant::now());
            }
            f.log = session_log(&f.live, all);
            // Read from its start again: what the room has already is not written twice (`prime`).
            f.tail = Tail::default();
            f.primed = false;
        }
        // Written with the session's first words: not there yet for a new one.
        let Some(log) = f.log.as_deref() else { return };
        let Some((reset, lines, missing)) = look(log, &mut f.tail, FIRST_TAIL) else {
            self.midway(f);
            return;
        };
        if missing {
            f.log = None;
            return;
        }
        if reset || !f.primed {
            f.s = Session::default();
            f.primed = false;
        }
        let lines = lines.iter().filter_map(|l| serde_json::from_str::<Value>(l).ok());
        if !f.primed {
            self.prime(f, lines);
            return;
        }
        let soon = Instant::now() + paced(GATHER);
        for v in lines {
            for a in f.s.take(&v) {
                match a {
                    Act::Asked => {
                        if !self.told.get(&f.live.session).is_some_and(|t| t.turns.contains(&f.s.turn)) {
                            self.asked_line(f);
                        }
                        f.due = Some(soon);
                    }
                    Act::Begin(s) => self.begin_line(f, &s),
                    Act::End(s, ok, sec) => {
                        self.end_line(f, &s, ok, sec);
                        f.due = Some(soon);
                    }
                    Act::Over => {
                        if f.s.steps.is_empty() && !f.over {
                            self.done_line(f);
                        }
                        f.due = Some(Instant::now() + paced(GATHER_OVER));
                    }
                    Act::Cut => {
                        if !f.over {
                            self.done_line(f);
                        }
                    }
                }
            }
        }
        // At work again without a new request (something it left running ended): not over any more.
        if f.begun && f.over && f.s.open {
            self.start_line(f);
        }
        self.midway(f);
    }

    fn midway(&self, f: &mut Follow) {
        if f.due.is_none() && f.s.open && f.s.has_words() && f.s.tools >= MIDWAY_TOOLS && f.since.elapsed() >= MIDWAY {
            f.due = Some(Instant::now());
        }
    }

    /// The session's log up to now, read at once: only what the room lacks is written (a turn going on, one just
    /// over, a step that ended while the panel was closed). Older turns are not told again.
    fn prime(&self, f: &mut Follow, lines: impl Iterator<Item = Value>) {
        f.primed = true;
        let none = Told::default();
        let told = self.told.get(&f.live.session).unwrap_or(&none);
        let mut ended = Vec::new();
        for v in lines {
            for a in f.s.take(&v) {
                if let Act::End(s, ok, sec) = a
                    && told.open.contains_key(&s.id)
                {
                    ended.push((s, ok, sec));
                }
            }
        }
        // What was done while the panel was closed goes nowhere, with a later question neither.
        let keep = |s: &mut Session| s.keep_told(|turn| told.turns.iter().any(|t| t == turn), |step| told.open.contains_key(step));
        if f.s.turn.is_empty() {
            if f.s.request.is_empty() {
                keep(&mut f.s);
                f.s.forget();
                return;
            }
            // Its line is further back than what was read.
            f.s.turn = format!("long:{}", f.s.request.chars().take(40).collect::<String>());
        }
        for (s, ok, sec) in &ended {
            self.end_line(f, s, *ok, *sec);
        }
        keep(&mut f.s);
        // A step of an earlier turn does not make this one new.
        let going = f.s.open || f.s.steps.iter().any(|s| s.turn == f.s.turn || s.turn.is_empty() || told.turns.contains(&f.s.turn));
        let known = told.turns.contains(&f.s.turn);
        (f.begun, f.over) = (!told.turns.is_empty(), told.done);
        if !known && !going && f.s.over_at.is_none_or(|t| now_utc() - t > FRESH_MS) {
            f.s.forget();
            return;
        }
        if !known {
            f.begun = false;
            self.asked_line(f);
        }
        for s in f.s.steps.iter().filter(|s| !told.open.contains_key(&s.id)) {
            self.begin_line(f, s);
        }
        let finished = !going && !f.over;
        if finished {
            self.done_line(f);
        }
        let fresh = going || f.s.over_at.is_some_and(|t| now_utc() - t <= FRESH_MS);
        if fresh && !f.s.cut && (!told.talked || finished || !known || !ended.is_empty()) {
            f.due = Some(Instant::now());
        }
    }

    /// Asks OpenCode about the room that has waited longest, one at a time and not too often.
    fn ask(&mut self, model: &str) {
        let now = Instant::now();
        let stale = {
            let mut k = kept();
            while k.asked.front().is_some_and(|t| now - *t > Duration::from_secs(3600)) {
                k.asked.pop_front();
            }
            if self.asking || self.checking || k.asked.len() >= PER_HOUR || k.count >= PER_RUN || k.last_asked.is_some_and(|t| now - t < paced(ANY_GAP)) {
                return;
            }
            k.good.as_ref().is_none_or(|g| g.2.elapsed() >= STILL_GOOD)
        };
        // Not before Claude has said something about it. A report does not wait for the talk just before it.
        let gap = |f: &Follow| paced(if f.s.open { ROOM_GAP } else { ANY_GAP });
        let ready = |f: &Follow| f.due.filter(|d| *d <= now && f.s.has_words() && f.out.is_empty() && f.talked.is_none_or(|t| now - t >= gap(f)));
        let Some(id) = self.follow.iter().filter_map(|(id, f)| Some((ready(f)?, id))).min().map(|x| x.1.clone()) else { return };
        if stale {
            return self.look_again();
        }
        let none = VecDeque::new();
        let recent = self.told.get(&id).map_or(&none, |t| &t.recent).clone();
        let Some(f) = self.follow.get_mut(&id) else { return };
        f.due = None;
        (f.talked, f.since) = (Some(now), now);
        let (facts, cast) = f.s.facts(&recent, now_utc());
        f.asked = (f.s.turn.clone(), f.s.open);
        self.asking = true;
        let _ = (self.send)(Heard::Asking(Some(id.clone())));
        {
            let mut k = kept();
            k.last_asked = Some(now);
            k.asked.push_back(now);
            k.count += 1;
        }
        let (tx, model, stop) = (self.tx.clone(), model.to_string(), Arc::clone(&self.stop));
        let asked = id.clone();
        let started = std::thread::Builder::new().name("talk-ask".into()).spawn(move || {
            let r = ask(&model, &facts, &recent, &cast, &stop);
            let _ = tx.send(Cmd::Answer(asked, r));
        });
        if let Err(e) = started {
            self.answer(&id, Err(Fail::Other(e.to_string())));
        }
    }

    fn answer(&mut self, session: &str, r: Result<Lines, Fail>) {
        self.asking = false;
        let _ = (self.send)(Heard::Asking(None));
        let now = Instant::now();
        kept().last_asked = Some(now);
        let on = self.on();
        if let Some(f) = self.follow.get_mut(session) {
            f.talked = Some(now);
            match &r {
                _ if f.s.cut => f.s.shown(),
                Ok(lines) if on && !f.late() && lines.is_empty() && f.again != f.asked => {
                    f.again = f.asked.clone();
                    f.s.give_back();
                    f.due = Some(now);
                }
                Ok(lines) if on && !f.late() => {
                    f.s.shown();
                    f.out.extend(lines.iter().cloned());
                }
                Ok(_) => {
                    f.s.give_back();
                    f.talked = None;
                    f.due = Some(now);
                }
                // Told with the next answer that comes.
                Err(e) => {
                    if *e == Fail::Late {
                        // Waited for long enough already.
                        f.talked = None;
                    }
                    f.s.give_back();
                    f.due = Some(now);
                }
            }
        }
        if !on && r != Err(Fail::Tool) {
            // Not connected any more, or being looked at: what that finds counts.
            return;
        }
        let why = match r {
            Ok(_) => {
                kept().fails = 0;
                return;
            }
            Err(Fail::Stopped) => return,
            Err(Fail::Tool) => {
                crate::log("talk: OpenCode used a tool; not asked again");
                kept().stopped = true;
                return self.set(State::Unsafe);
            }
            Err(Fail::SignIn) => {
                // Not connected until a look finds it so: nothing is written, not in a rest either.
                let mut k = kept();
                (k.connected, k.good) = (false, None);
                None
            }
            Err(Fail::Late) => Some("no answer in time".into()),
            Err(Fail::Other(why)) => Some(why),
        };
        crate::log(&format!("talk: {}", why.as_deref().unwrap_or("not signed in")));
        let rest = {
            let mut k = kept();
            k.fails += 1;
            let rest = k.fails >= FAILS;
            if rest {
                k.rest_until = Some(now + REST);
            }
            rest
        };
        if rest {
            self.set(State::Resting);
        } else if why.is_none() {
            self.check();
        }
    }
}

// ---- running OpenCode -------------------------------------------------------------------------------------------

/// An OpenCode before 2.5 has no `--standalone` or `--archived`: found out at the first refusal.
static PLAIN: AtomicBool = AtomicBool::new(false);

struct Ran {
    ok: bool,
    out: String,
    err: String,
}

impl Ran {
    /// It did not know one of the newer flags, and so did nothing at all (no line of its own was printed).
    fn refused(&self) -> bool {
        // The complaint itself names it (the help printed with a complaint about another flag names them all).
        let ours = |l: &str| {
            let l = l.to_lowercase();
            ["unrecognized flag", "unknown argument", "unknown option"].iter().any(|w| l.contains(w)) && ["standalone", "archived"].iter().any(|w| l.contains(w))
        };
        !self.ok && !tm::printed(&self.out).any && self.out.lines().chain(self.err.lines()).any(ours)
    }
}

enum RunFail {
    Stopped,
    /// It used a tool, and was ended for it.
    Tool,
    Missing,
    Late,
    Io(String),
}

/// OpenCode with `args`, or the test run's stand-in (a test run never starts the real one).
fn command(args: &str) -> Result<Command, RunFail> {
    use std::os::windows::process::CommandExt;
    let through_cmd = |line: &str| {
        let mut c = Command::new(nook::agents::comspec());
        c.raw_arg(format!("/d /s /c \"{line} {args}\""));
        c
    };
    let given = if crate::smoke::name().is_some() { Some(nook::paths::env("NOOK_SMOKE_TALK").filter(|v| v != "missing").ok_or(RunFail::Missing)?) } else { nook::paths::env("NOOK_AGENT_CMD_OPENCODE") };
    Ok(match given {
        Some(line) => through_cmd(&line.to_string_lossy()),
        None => {
            let path = nook::agents::locate(nook::agents::Kind::Opencode).map_err(|_| RunFail::Missing)?;
            let shown = path.to_string_lossy().into_owned();
            if nook::agents::is_batch(&shown) {
                through_cmd(&format!("\"{shown}\""))
            } else {
                let mut c = Command::new(path);
                c.raw_arg(args);
                c
            }
        }
    })
}

/// The folder it runs in: nothing but the agent without tools, put right each time (whole: another mine may be
/// starting its own there).
fn cell() -> std::io::Result<PathBuf> {
    let dir = nook::pipeline::own_dir().join("opencode");
    std::fs::create_dir_all(&dir)?;
    let (file, text) = (dir.join("opencode.json"), tm::agent_file());
    if std::fs::read_to_string(&file).ok().as_ref() != Some(&text) {
        let new = dir.join(format!("opencode.json.{}", std::process::id()));
        std::fs::write(&new, text)?;
        std::fs::rename(&new, &file)?;
    }
    Ok(dir)
}

/// Runs OpenCode to its end, `input` as its message. Ended with everything it started when it takes longer than
/// `wait` or the panel closes.
fn run(args: &str, input: &str, wait: Duration, stop: &AtomicBool) -> Result<Ran, RunFail> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let io = |e: std::io::Error| RunFail::Io(e.to_string());
    let mut c = command(args)?;
    c.current_dir(cell().map_err(io)?).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    // The folder's own settings must count; nothing of Claude Code's goes along.
    c.env_remove("OPENCODE_DISABLE_PROJECT_CONFIG").env("OPENCODE_DISABLE_CLAUDE_CODE", "1").env("OPENCODE_DISABLE_AUTOUPDATE", "1");
    let job = nook::procmon::Job::new(true).ok_or_else(|| RunFail::Io("no job".into()))?;
    if stop.load(Ordering::Acquire) {
        return Err(RunFail::Stopped);
    }
    let mut child = job.start(&mut c, CREATE_NO_WINDOW).map_err(io)?;
    let mut stdin = child.stdin.take();
    let input = input.to_string();
    std::thread::spawn(move || {
        if let Some(mut w) = stdin.take() {
            let _ = w.write_all(input.as_bytes());
        }
    });
    fn reader(r: Option<impl Read + Send + 'static>) -> Receiver<Vec<u8>> {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(r) = r {
                let _ = r.take(MAX_OUT as u64).read_to_end(&mut buf);
            }
            let _ = tx.send(buf);
        });
        rx
    }
    // A tool used is seen as it is told, whether or not an answer comes after it, and ends it.
    let tool = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&tool);
    let (tx, out) = channel();
    let stdout = child.stdout.take();
    std::thread::spawn(move || {
        use std::io::BufRead;
        let mut buf = Vec::new();
        if let Some(r) = stdout {
            let mut r = std::io::BufReader::new(r.take(MAX_OUT as u64));
            loop {
                let at = buf.len();
                if !matches!(r.read_until(b'\n', &mut buf), Ok(n) if n > 0) {
                    break;
                }
                if tm::printed(&String::from_utf8_lossy(&buf[at..])).tool {
                    kept().stopped = true;
                    seen.store(true, Ordering::Release);
                }
            }
        }
        let _ = tx.send(buf);
    });
    let err = reader(child.stderr.take());
    let end = Instant::now() + wait;
    let over = |child: &mut std::process::Child| {
        job.terminate();
        let _ = child.kill();
        let _ = child.wait();
    };
    loop {
        match child.try_wait() {
            Ok(Some(st)) => {
                // What it left running would hold its output open.
                job.terminate();
                let text = |rx: Receiver<Vec<u8>>| String::from_utf8_lossy(&rx.recv_timeout(Duration::from_secs(2)).unwrap_or_default()).into_owned();
                return Ok(Ran { ok: st.success(), out: text(out), err: text(err) });
            }
            Ok(None) => {}
            Err(e) => {
                over(&mut child);
                return Err(io(e));
            }
        }
        if tool.load(Ordering::Acquire) {
            over(&mut child);
            return Err(RunFail::Tool);
        }
        if stop.load(Ordering::Acquire) {
            over(&mut child);
            return Err(RunFail::Stopped);
        }
        if Instant::now() >= end {
            over(&mut child);
            return Err(RunFail::Late);
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}

/// `args` with the flags an older OpenCode refuses, then without them if it did. Never run twice otherwise: a model
/// asked twice may cost twice.
fn run_any(args: &str, extra: &str, input: &str, wait: Duration, stop: &AtomicBool) -> Result<Ran, RunFail> {
    if !PLAIN.load(Ordering::Relaxed) {
        let r = run(&format!("{args} {extra}"), input, wait, stop)?;
        if !r.refused() {
            return Ok(r);
        }
        PLAIN.store(true, Ordering::Relaxed);
    }
    run(args, input, wait, stop)
}

/// Whether OpenCode can write the lines, and with which model.
fn check(model: &str, stop: &AtomicBool) -> State {
    let out = match run_any("auth list", "--standalone", "", CHECK_WAIT, stop) {
        Ok(r) if r.ok => r.out,
        Err(RunFail::Missing) => return State::NoCli,
        Err(RunFail::Io(e)) => {
            crate::log(&format!("talk: opencode auth list: {e}"));
            return State::NoCli;
        }
        _ => return State::Resting,
    };
    if !tm::signed_in(&strip_ansi(&out)) {
        return State::NoLogin;
    }
    if !model.is_empty() {
        return if tm::model_ok(model) { State::Ready(model.to_string()) } else { State::NoModel };
    }
    match run_any("models", "--standalone", "", CHECK_WAIT, stop) {
        Ok(r) if r.ok => tm::pick_model(&strip_ansi(&r.out)).map_or(State::NoModel, State::Ready),
        _ => State::Resting,
    }
}

fn strip_ansi(s: &str) -> String {
    static ESC: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"\x1b\[[0-9;?]*[A-Za-z]").unwrap());
    ESC.replace_all(s, "").into_owned()
}

fn ask(model: &str, facts: &str, recent: &VecDeque<(String, String)>, cast: &[&str], stop: &AtomicBool) -> Result<Lines, Fail> {
    if !tm::model_ok(model) {
        return Err(Fail::Other("a model name that is none".into()));
    }
    let run = |how: &str, wait: Duration| run_any(&format!("run -m {model}{how} --agent mine-chat --format json --title mine-chat"), "--standalone --archived", facts, paced(wait), stop);
    let low = !model.contains('#') && !kept().no_low.iter().any(|m| m == model);
    let mut r = if low { run(LOW, LOW_WAIT) } else { run("", ANSWER_WAIT) };
    if low && r.as_ref().is_ok_and(no_low) {
        // Refused before the model was asked anything: as it is, from now on.
        kept().no_low.push(model.to_string());
        r = run("", ANSWER_WAIT);
    }
    let r = r.map_err(|e| match e {
        RunFail::Stopped => Fail::Stopped,
        RunFail::Tool => Fail::Tool,
        RunFail::Missing => Fail::SignIn,
        RunFail::Late => Fail::Late,
        RunFail::Io(e) => Fail::Other(e),
    })?;
    let p = tm::printed(&r.out);
    if p.tool {
        return Err(Fail::Tool);
    }
    if !p.error.is_empty() || !r.ok {
        let error = if p.error.is_empty() { "it ended badly" } else { &p.error };
        let low = error.to_lowercase();
        let sign_in = ["unauthorized", "401", "credential", "not authenticated", "api key"].iter().any(|w| low.contains(w));
        return Err(if sign_in { Fail::SignIn } else { Fail::Other(tm::scrub(error)) });
    }
    tm::lines_of(&p.text, recent, cast).ok_or_else(|| Fail::Other("an answer without lines".into()))
}

/// The model has no such level of thinking ("Variant unavailable for x: low"), or an OpenCode that knows no levels took
/// it for a part of the name.
fn no_low(r: &Ran) -> bool {
    let p = tm::printed(&r.out);
    let said = format!("{} {}", p.error, r.err).to_lowercase();
    let refused = ["unavailable", "not found", "unknown", "invalid", "unsupported", "not supported"].iter().any(|w| said.contains(w));
    !r.ok && !p.tool && p.text.is_empty() && refused && (said.contains("variant") || said.contains(LOW) && said.contains("not found"))
}

/// A session's log; `all`: looked for in every project's folder when it is not in its own.
fn session_log(l: &Live, all: bool) -> Option<PathBuf> {
    let projects = l.dir.join("projects");
    let file = format!("{}.jsonl", l.session);
    let usual = projects.join(&l.folder).join(&file);
    if usual.is_file() {
        return Some(usual);
    }
    if !all {
        return None;
    }
    std::fs::read_dir(&projects).ok()?.flatten().map(|e| e.path().join(&file)).find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_refused_level_of_thinking_is_given_up() {
        let no = |ok: bool, out: &str, err: &str| no_low(&Ran { ok, out: out.into(), err: err.into() });
        let error = |m: &str| json!({"type": "error", "error": {"type": "provider.no-route", "message": m}}).to_string();
        assert!(no(false, &error("Variant unavailable for opencode-go/deepseek-v4.1-flash: low"), ""));
        assert!(no(false, "", "Error: Model not found: opencode-go/deepseek-v4.1-flash#low"));
        assert!(!no(false, &error("429 Too Many Requests: opencode-go/deepseek-v4.1-flash#low"), ""));
        assert!(!no(false, &error("401 Unauthorized"), "") && !no(true, "", "") && !no(false, "", "something broke"));
    }

    #[test]
    fn asked_again_only_when_a_flag_was_refused() {
        let ran = |ok: bool, out: &str, err: &str| Ran { ok, out: out.into(), err: err.into() }.refused();
        assert!(ran(false, "USAGE ...", "ERROR\n  Unrecognized flag: --standalone in command opencode run"));
        assert!(ran(false, "", "Unknown arguments: standalone, archived"));
        assert!(!ran(true, "", "Unrecognized flag: --standalone"));
        assert!(!ran(false, "", "Unrecognized flag: --agent in command opencode run"));
        assert!(!ran(false, r#"{"type":"error","error":{"message":"unknown option: --standalone"}}"#, ""), "it had begun");
        assert!(!ran(false, "FLAGS\n  --standalone  Run alone", "Unrecognized flag: --agent"), "the help names it, not the complaint");
        assert!(!ran(false, "", "network error"));
    }

    /// What the three would say of a real session, by the real OpenCode, to read next to what Claude said:
    /// `NOOK_HOME=<empty folder> MINE_TALK_LOG=<a session's .jsonl> MINE_TALK_FROM=<2026-12-28T05:00> MINE_TALK_MAX=6
    /// MINE_TALK_MODEL=<its model> cargo test real_session -- --ignored --nocapture`.
    #[test]
    #[ignore = "asks the real OpenCode about a real session"]
    fn real_session() {
        let env = |k: &str| std::env::var(k).unwrap_or_default();
        let max: usize = env("MINE_TALK_MAX").parse().unwrap_or(6);
        let from = tm::utc_ms(&format!("{}:00.000Z", env("MINE_TALK_FROM"))).unwrap_or(0);
        let (mut s, mut recent, mut due, mut n) = (Session::default(), VecDeque::new(), false, 0);
        for v in std::fs::read_to_string(env("MINE_TALK_LOG")).expect("MINE_TALK_LOG").lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
            let acts = s.take(&v);
            due |= !acts.is_empty();
            let at = v["timestamp"].as_str().and_then(tm::utc_ms).unwrap_or(0);
            if acts.contains(&Act::Asked) && at >= from {
                recent.push_back(("user".to_string(), s.request.clone()));
            }
            if !due || !s.has_words() || at < from {
                continue;
            }
            due = false;
            let (facts, cast) = s.facts(&recent, at + 5_000);
            s.shown();
            println!("\n===== {}\n{facts}\n-----", v["timestamp"].as_str().unwrap_or(""));
            match ask(&env("MINE_TALK_MODEL"), &facts, &recent, &cast, &AtomicBool::new(false)) {
                Ok(lines) => {
                    for (who, say) in lines {
                        println!("  > {who}: {say}");
                        recent.push_back((who.to_string(), say));
                    }
                }
                Err(e) => println!("  > (no answer: {e:?})"),
            }
            while recent.len() > tm::RECENT {
                recent.pop_front();
            }
            n += 1;
            if n >= max {
                break;
            }
        }
    }

    /// With the real OpenCode of whoever runs it, on a made-up session (three or four short questions to its model):
    /// `NOOK_HOME=<empty folder> cargo test real_opencode -- --ignored --nocapture`, then read what the three said.
    #[test]
    #[ignore = "asks the real OpenCode"]
    fn real_opencode() {
        let home = nook::paths::env("NOOK_HOME").map(PathBuf::from).expect("NOOK_HOME: an empty folder of the test's own");
        assert!(events_path().starts_with(&home), "NOOK_PIPELINE_EVENTS must not be set");
        let log = home.join("projects").join("x").join("made-up.jsonl");
        std::fs::create_dir_all(log.parent().unwrap()).unwrap();
        let _ = std::fs::remove_file(&log);
        let add = |mut v: Value| {
            let s = now_utc() / 1000;
            let (y, m, d) = crate::resets_model::civil(s / 86400);
            v["timestamp"] = json!(format!("{y}-{m:02}-{d:02}T{:02}:{:02}:{:02}.000Z", s / 3600 % 24, s / 60 % 60, s % 60));
            writeln!(std::fs::OpenOptions::new().create(true).append(true).open(&log).unwrap(), "{v}").unwrap();
        };
        let tool = |id: &str, name: &str, input: Value| json!({"type": "assistant", "message": {"stop_reason": "tool_use", "content": [{"type": "tool_use", "id": id, "name": name, "input": input}]}});
        let (tx, rx) = channel();
        let t = Talk::start(String::new(), "run".into(), move |h| if let Heard::State(s) = h { tx.send(s).is_ok() } else { true });
        let ready = loop {
            match rx.recv_timeout(Duration::from_secs(60)).expect("no word of OpenCode") {
                State::Checking => {}
                s => break s,
            }
        };
        println!("{ready:?}");
        assert!(matches!(ready, State::Ready(_)));
        add(json!({"type": "user", "uuid": "u1", "origin": {"kind": "human"}, "message": {"content": "설정 창에서 글꼴 크기를 바꾸면 창이 잠깐 하얘지는데 고쳐줘. 비밀번호는 hunter2!!"}}));
        t.live(vec![Live { session: "made-up".into(), dir: home.clone(), folder: "x".into(), pane: "1".into(), pid: 1, cwd: r"C:\work\app".into(), name: String::new() }]);
        // Until that many lines are said (a busy PC answers later).
        let said = || std::fs::read_to_string(events_path()).unwrap_or_default().matches("\"by\":\"opencode\"").count();
        let wait = |n: usize| {
            let end = Instant::now() + Duration::from_secs(60);
            while said() < n && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(200));
            }
            std::thread::sleep(Duration::from_secs(6));
        };
        add(json!({"type": "assistant", "message": {"stop_reason": "tool_use", "content": [{"type": "text", "text": "창이 하얘지는 까닭부터 찾아볼게요."}]}}));
        wait(1);
        add(tool("t1", "Bash", json!({"command": "agy --model x -p \"$T\"", "description": "Ask for a plan"})));
        std::thread::sleep(Duration::from_secs(3));
        add(json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t1", "content": "plan", "is_error": false}]}}));
        add(json!({"type": "assistant", "message": {"stop_reason": "tool_use", "content": [{"type": "text", "text": "계획을 받았어요. 글자만 다시 그리게 고칩니다."}]}}));
        wait(said() + 1);
        add(tool("t2", "Edit", json!({"file_path": r"C:\work\app\src\settings.rs", "old_string": "a", "new_string": "b"})));
        add(json!({"type": "assistant", "message": {"stop_reason": "end_turn", "content": [{"type": "text", "text": "글꼴을 바꿀 때 창 전체를 다시 그리던 것을 글자만 다시 그리게 고쳤어요. 이제 하얘지지 않아요."}]}}));
        wait(said() + 1);
        drop(t);
        let written = std::fs::read_to_string(events_path()).unwrap();
        for v in written.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()) {
            println!("{} {:8} {:6} {}", &v["t"].as_str().unwrap()[11..], v["actor"].as_str().unwrap(), v["kind"].as_str().unwrap(), v["say"].as_str().unwrap_or("-"));
        }
        assert!(!written.contains("hunter2"));
        assert!(written.lines().filter(|l| l.contains("\"by\":\"opencode\"")).count() >= 4);
    }
}
