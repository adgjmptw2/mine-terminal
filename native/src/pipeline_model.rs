//! The pipeline panel's data (mine's ui/pipeline-model.js): the dev pipeline's events (lines of events.jsonl, written
//! by jev.py, astra.py, agy-review.ps1, scribe.py and claude-watch.py) grouped into tasks, each read as a group chat.
//! Pure; workspace/pipeline.rs draws it.
//!
//! A step (plan, review, recheck) may come as two lines sharing a step_id: phase "begin" when it starts (Claude's ask,
//! and the agent shows as typing) and the end (the agent's answer; `say` is its own TLDR line). A "gist" line is a
//! summary of that answer written later by a cheaper model (shown in the same bubble, tagged). A "say" line is
//! someone talking (Claude's progress). Older lines have no step_id: the end line then carries the ask too.
//!
//! Times are the log's local "YYYY-MM-DD HH:MM:SS" read as milliseconds of a local calendar (no time zone): `now`
//! passed in is the same (`now_ms`).

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

pub type Event = Rc<Value>;

/// Who speaks: (key, the name shown, whose picture; "" for none).
pub const ACTORS: &[(&str, &str, &str)] = &[
    ("jev", "Jev", "opencode"),
    ("neon", "Neon", "agy"),
    ("carbon", "Carbon", "agy"),
    ("astra", "Astra", "codex"),
    ("sol", "Sol", "codex"),
    ("claude", "Claude", "claude"),
    ("deepseek", "DeepSeek", "opencode"),
    ("chatgpt", "ChatGPT", "codex"),
    ("gemini", "Gemini", "agy"),
    // The user, writing in a room (12/13): on the right, no picture.
    ("user", "나", ""),
];

fn kind_label(k: &str) -> Option<&'static str> {
    Some(match k {
        "start" => "시작",
        "plan" => "계획",
        "review" => "검수",
        "recheck" => "재확인",
        "next" => "다음 단계",
        "scout" => "정찰",
        "help" => "도움",
        _ => return None,
    })
}

/// Lines that move a task along; "say", "gist" and a scout's lookup are talk about it.
const LIFECYCLE: [&str; 5] = ["start", "plan", "review", "recheck", "next"];
/// Kinds that come as a begin line and an end line sharing a step_id.
const STEP: [&str; 5] = ["plan", "review", "recheck", "scout", "help"];

fn by_label(by: &str) -> Option<&'static str> {
    match by {
        "deepseek" => Some("요약"),
        "auto" => Some("자동"),
        _ => None,
    }
}

/// A step that began this long ago without an end has died: it no longer shows as typing.
pub const STALE_MS: i64 = 45 * 60 * 1000;
/// Lines of one speaker this close together read as one message (one picture and name).
#[cfg(test)]
const TUCK_MS: i64 = 7 * 60 * 1000;
/// A time line between messages: the first one, a new day, or a gap this long.
const STAMP_MS: i64 = 10 * 60 * 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Run,
    Fix,
    Ask,
    Done,
    Error,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            State::Run => "진행 중",
            State::Fix => "고치는 중",
            State::Ask => "확인 필요",
            State::Done => "끝",
            State::Error => "오류",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Task {
    /// The room: a Claude Code session ("session:<id>", every task it started) or one task.
    pub id: String,
    /// The task a message written in the room goes with: its latest start's (the room's own id for a lone task).
    pub task: String,
    /// Every task whose lines are in the room, in order, with the time of its latest line.
    pub tasks: Vec<(String, String)>,
    pub repo: String,
    pub title: String,
    pub last: String,
    pub events: Vec<Event>,
    /// Where its Claude Code runs (mine's pane and run, recorded by jev.py start).
    pub pane: Option<String>,
    pub mine_run: Option<String>,
    pub state: State,
}

/// A string field, or "".
fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// JavaScript's truthiness, for the `a || b` the page read the lines with.
fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// A value as JavaScript's `${v}` writes it (whole numbers without a decimal point).
fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => match n.as_f64() {
            Some(f) if f.fract() == 0.0 && f.abs() < 1e15 => format!("{}", f as i64),
            Some(f) => format!("{f}"),
            None => n.to_string(),
        },
        Value::Bool(b) => b.to_string(),
        Value::Null => "null".into(),
        other => other.to_string(),
    }
}

fn obj(v: &Value, k: &str) -> Value {
    v.get(k).filter(|x| x.is_object()).cloned().unwrap_or(Value::Object(Default::default()))
}

/// Lines of the file as events; lines that are not a JSON object are skipped.
pub fn parse_lines<S: AsRef<str>>(lines: &[S]) -> Vec<Value> {
    lines.iter().filter_map(|l| serde_json::from_str::<Value>(l.as_ref()).ok()).filter(Value::is_object).collect()
}

/// Tasks, newest first. An event with a task id is that task's, even when its start is not in what was read. One
/// without belongs to the latest task started in its repo before it (older pipelines did not pass ids), else to that
/// repo's "기타".
pub fn group(events: &[Event]) -> Vec<Task> {
    // One room per Claude Code session (the user, 12/14: "한 세션에 하나"): a task whose start line names its session
    // (jev.py start records CLAUDE_CODE_SESSION_ID) goes into that session's room, with all its lines.
    // Any line naming both (events.py adds the session to every line a script writes inside Claude Code): a task stays
    // in its session's room after its start line has gone past what was read.
    let room_of: HashMap<&str, String> = events
        .iter()
        .filter(|e| !s(e, "task_id").is_empty() && !s(e, "session").is_empty())
        .map(|e| (s(e, "task_id"), format!("session:{}", s(e, "session"))))
        .collect();
    let room = |id: &str| room_of.get(id).cloned().unwrap_or_else(|| id.to_string());
    let mut order: Vec<String> = Vec::new();
    let mut tasks: HashMap<String, Task> = HashMap::new();
    let mut latest: HashMap<String, String> = HashMap::new();
    // step_id -> the task its first line went to, and the room: a step's later lines (gist, end) follow it even
    // without an id.
    let mut step_task: HashMap<String, String> = HashMap::new();
    let mut step_room: HashMap<String, String> = HashMap::new();
    // Per room: its lifecycle lines with the task each is for (a line without one: the room's task then).
    let mut life: HashMap<String, Vec<(String, Event)>> = HashMap::new();
    for e in events {
        let repo = s(e, "repo").to_string();
        let mut id = s(e, "task_id").to_string();
        if id.is_empty() {
            id = step_task.get(s(e, "step_id")).cloned().unwrap_or_default();
        }
        if s(e, "kind") == "start" && !id.is_empty() {
            let title = if s(e, "say").is_empty() { s(e, "title") } else { s(e, "say") }.to_string();
            let (pane, run) = (s(e, "pane").to_string(), s(e, "mine_run").to_string());
            let key = room(&id);
            let session = key != id;
            match tasks.get_mut(&key) {
                None => {
                    order.push(key.clone());
                    let t = s(e, "t").to_string();
                    tasks.insert(
                        key.clone(),
                        Task {
                            id: key.clone(),
                            task: id.clone(),
                            tasks: Vec::new(),
                            repo: repo.clone(),
                            title,
                            last: t,
                            events: Vec::new(),
                            pane: Some(pane),
                            mine_run: Some(run),
                            state: State::Run,
                        },
                    );
                }
                Some(had) => {
                    // A session's room is named by its latest task; a lone task's steps that came first (their start
                    // read later) take the start's title and repo.
                    if had.title.is_empty() || (session && !title.is_empty()) {
                        had.title = title;
                    }
                    if had.repo.is_empty() || (session && !repo.is_empty()) {
                        had.repo = repo.clone();
                    }
                    had.task = id.clone();
                    had.pane = Some(pane);
                    had.mine_run = Some(run);
                }
            }
            latest.insert(repo.clone(), id.clone());
        }
        // A line with no task: its step's room, else its session's.
        let key = if let Some(k) = step_room.get(s(e, "step_id")).filter(|_| id.is_empty()) {
            k.clone()
        } else if id.is_empty() && !s(e, "session").is_empty() {
            format!("session:{}", s(e, "session"))
        } else {
            if id.is_empty() {
                id = latest.get(&repo).cloned().unwrap_or_else(|| format!("other:{repo}"));
            }
            room(&id)
        };
        let task = tasks.entry(key.clone()).or_insert_with(|| {
            order.push(key.clone());
            let t = s(e, "t").to_string();
            Task {
                id: key.clone(),
                task: id.clone(),
                tasks: Vec::new(),
                repo: repo.clone(),
                title: String::new(),
                last: t,
                events: Vec::new(),
                pane: None,
                mine_run: None,
                state: State::Run,
            }
        });
        let step = s(e, "step_id");
        if !step.is_empty() {
            if !id.is_empty() && !step_task.contains_key(step) {
                step_task.insert(step.to_string(), id.clone());
            }
            step_room.entry(step.to_string()).or_insert_with(|| key.clone());
        }
        task.events.push(Rc::clone(e));
        let of = if id.is_empty() { task.task.clone() } else { id.clone() };
        // A summary arriving late is no new line for a task's read mark either.
        if !of.is_empty() && s(e, "kind") != "gist" {
            let t = s(e, "t");
            match task.tasks.iter_mut().find(|(k, _)| *k == of) {
                Some(slot) if t > slot.1.as_str() => slot.1 = t.to_string(),
                Some(_) => {}
                None => task.tasks.push((of.clone(), t.to_string())),
            }
        }
        if LIFECYCLE.contains(&s(e, "kind")) {
            life.entry(key.clone()).or_default().push((of, Rc::clone(e)));
        }
        // A summary arriving after the task ended must not bring it back to the top; a line logged late with an
        // earlier time does not move it back either.
        if s(e, "kind") != "gist" && s(e, "t") > task.last.as_str() {
            task.last = s(e, "t").to_string();
        }
    }
    let mut out: Vec<Task> = order
        .into_iter()
        .filter_map(|id| tasks.remove(&id))
        .map(|mut t| {
            // A session's room stands where its newest task stands (the last to appear; an earlier task's late line
            // does not move it); one that has not begun a step yet is going on.
            t.state = if t.id.starts_with("session:") {
                let now = t.tasks.last().map(|x| x.0.clone()).unwrap_or_default();
                let own: Vec<Event> = life.get(&t.id).into_iter().flatten().filter(|(k, _)| *k == now).map(|(_, e)| Rc::clone(e)).collect();
                state_of(&own)
            } else {
                state_of(&t.events)
            };
            t
        })
        .collect();
    out.sort_by(|a, b| b.last.cmp(&a.last));
    out
}

/// Where a task stands: the last decision, or an error, or still going. Talk (say, gist) does not move it.
pub fn state_of(events: &[Event]) -> State {
    let Some(last) = events.iter().rev().find(|e| LIFECYCLE.contains(&s(e, "kind"))) else { return State::Run };
    if s(last, "kind") == "next" {
        return match last.get("summary").map(|x| s(x, "decision")) {
            Some("fix") => State::Fix,
            Some("ask") => State::Ask,
            Some("done") => State::Done,
            _ => State::Run,
        };
    }
    if s(last, "phase") == "begin" {
        return State::Run;
    }
    if s(last, "status") == "error" { State::Error } else { State::Run }
}

/// The folder's last part, or "기타".
pub fn repo_name(repo: &str) -> String {
    repo.split('/').rfind(|p| !p.is_empty()).unwrap_or("기타").to_string()
}

pub fn fmt_tokens(n: Option<&Value>) -> String {
    let Some(n) = n.and_then(Value::as_f64).filter(|n| *n > 0.) else { return String::new() };
    if n >= 10000. {
        let x = format!("{:.1}", n / 10000.);
        format!("{}만 토큰", x.strip_suffix(".0").unwrap_or(&x))
    } else {
        format!("{} 토큰", text_of(&Value::from(n)))
    }
}

pub fn fmt_sec(sec: Option<&Value>) -> String {
    let Some(s) = sec.and_then(Value::as_f64).filter(|s| *s >= 0.) else { return String::new() };
    if s >= 60. { format!("{}분 {}초", (s / 60.).floor(), (s % 60.).round()) } else { format!("{}초", s.round()) }
}

/// (y, m, d, h, mi, s) of "YYYY-MM-DD HH:MM:SS…", digits checked.
fn fields(t: &str) -> Option<(i64, i64, i64, i64, i64, i64)> {
    let b = t.as_bytes();
    if b.len() < 19 {
        return None;
    }
    let shape = b.iter().take(19).enumerate().all(|(i, c)| match i {
        4 | 7 => *c == b'-',
        10 => *c == b' ',
        13 | 16 => *c == b':',
        _ => c.is_ascii_digit(),
    });
    if !shape {
        return None;
    }
    let n = |a: usize, z: usize| t[a..z].parse::<i64>().ok();
    Some((n(0, 4)?, n(5, 7)?, n(8, 10)?, n(11, 13)?, n(14, 16)?, n(17, 19)?))
}

fn real_day(y: i64, m: i64, d: i64) -> bool {
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    (1..=12).contains(&m) && d >= 1 && d <= days[(m - 1) as usize]
}

/// The log's local time as milliseconds, or None (a day that does not exist, such as 04-31, is not a time).
pub fn parse_t(t: &str) -> Option<i64> {
    let (y, mo, d, h, mi, sec) = fields(t)?;
    if !real_day(y, mo, d) || h > 23 || mi > 59 || sec > 59 {
        return None;
    }
    Some(((crate::resets_model::days_from_civil(y, mo, d) * 24 + h) * 60 + mi) * 60_000 + sec * 1000)
}

/// Now on the same scale as `parse_t`.
pub fn now_ms() -> i64 {
    parse_t(&nook::pipeline::local_now()).unwrap_or(0)
}

/// Today as (y, m, d), local.
pub fn today() -> (i64, i64, i64) {
    fields(&nook::pipeline::local_now()).map(|f| (f.0, f.1, f.2)).unwrap_or((0, 0, 0))
}

/// "17:26" today, "12/09 17:26" another day.
pub fn fmt_time(t: &str, today: (i64, i64, i64)) -> String {
    let b = t.as_bytes();
    let ok = b.len() >= 16 && b.iter().take(16).enumerate().all(|(i, c)| match i {
        4 | 7 => *c == b'-',
        10 => *c == b' ',
        13 => *c == b':',
        _ => c.is_ascii_digit(),
    });
    if !ok {
        return String::new();
    }
    let n = |a: usize, z: usize| t[a..z].parse::<i64>().unwrap_or(-1);
    if (n(0, 4), n(5, 7), n(8, 10)) == today { t[11..16].to_string() } else { format!("{}/{} {}", &t[5..7], &t[8..10], &t[11..16]) }
}

/// ㅋㅋ·ㅎㅎ·ㅠ go (the user: "ㅋㅋ 같은 건 하지 말고"); a file name such as 버그ㅠ목록.py keeps its letters (the pipeline
/// scripts' events.unlaugh). A file name is a run of letters, digits, `_`, `.` and `-` ending in a 1–5 letter
/// extension.
pub fn unlaugh(src: &str) -> String {
    static FILE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{L}\p{N}_.-]+\.[A-Za-z0-9]+").unwrap());
    static LAUGH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[ \t]*[ㅋㅎㅠㅜ]+").unwrap());
    let mut out = String::new();
    let mut last = 0;
    for m in FILE.find_iter(src) {
        let ext = m.as_str().rsplit('.').next().unwrap_or("");
        if !(1..=5).contains(&ext.len()) {
            continue;
        }
        out.push_str(&LAUGH.replace_all(&src[last..m.start()], ""));
        out.push_str(m.as_str());
        last = m.end();
    }
    out.push_str(&LAUGH.replace_all(&src[last..], ""));
    out
}

fn split_lines(v: &str) -> impl Iterator<Item = &str> {
    v.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l))
}

/// A line's own words: laughs out, trimmed, empty lines out, at most 4.
fn text_lines(v: &str) -> Vec<String> {
    split_lines(v).map(|l| unlaugh(l).trim().to_string()).filter(|l| !l.is_empty()).take(4).collect()
}

/// The user's own words as written, all of them (no laugh filter; the lib caps a message at 8000 characters).
fn own_lines(v: &str) -> Vec<String> {
    split_lines(v).map(|l| l.trim_end().to_string()).collect()
}

/// A picture the panel kept (data\pipeline-images), by its file name; other paths are not shown.
pub fn image_name_ok(n: &str) -> bool {
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9]{10,16}-[0-9a-f]{8}\.(png|jpg|gif|webp)$").unwrap());
    NAME.is_match(n)
}

pub fn image_names(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|p| match p {
                    Value::String(s) => s.rsplit(['\\', '/']).next().unwrap_or("").to_string(),
                    _ => String::new(),
                })
                .filter(|n| image_name_ok(n))
                .collect()
        })
        .unwrap_or_default()
}

/// The actor key a line speaks as (unknown ones are Claude).
fn who(a: &str) -> &'static str {
    ACTORS.iter().find(|x| x.0 == a).map_or("claude", |x| x.0)
}

pub fn name_of(a: &str) -> &'static str {
    ACTORS.iter().find(|x| x.0 == who(a)).map_or("Claude", |x| x.1)
}

/// Whose picture an actor shows ("" for none).
pub fn logo_of(a: &str) -> &'static str {
    ACTORS.iter().find(|x| x.0 == who(a)).map_or("claude", |x| x.2)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    pub who: &'static str,
    pub name: &'static str,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileRef {
    pub label: &'static str,
    pub path: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pos {
    Single,
    First,
    Mid,
    Last,
}

/// A message in a room.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Msg {
    pub who: &'static str,
    pub name: &'static str,
    pub to: Option<&'static str>,
    pub reply: Option<Reply>,
    pub text: Vec<String>,
    pub tag: &'static str,
    pub files: Vec<FileRef>,
    pub meta: String,
    pub sub: String,
    /// Jev's notes (centred, never joined into a run).
    pub note: bool,
    /// The user's own (on the right).
    pub own: bool,
    pub images: Vec<String>,
    pub t: String,
    /// A centred time line above it, or "" (annotate).
    pub stamp: String,
    pub pos: Pos,
}

impl Msg {
    fn new(who: &'static str, text: Vec<String>, t: &str) -> Msg {
        Msg {
            who,
            name: name_of(who),
            to: None,
            reply: None,
            text,
            tag: "",
            files: Vec::new(),
            meta: String::new(),
            sub: String::new(),
            note: false,
            own: false,
            images: Vec::new(),
            t: t.to_string(),
            stamp: String::new(),
            pos: Pos::Single,
        }
    }
}

fn kind_of(e: &Value) -> String {
    kind_label(s(e, "kind")).map_or_else(|| s(e, "kind").to_string(), str::to_string)
}

/// Claude asking an agent for a step: from its begin line, or (older lines, skipped steps) its end line.
fn ask(e: &Value) -> Msg {
    let to_key = if truthy(e.get("to")) { s(e, "to") } else { s(e, "actor") };
    let said = text_lines(s(e, "say"));
    let text = if !said.is_empty() && s(e, "phase") == "begin" { said } else { vec![format!("{} 부탁해", kind_of(e))] };
    let mut m = Msg::new("claude", text, s(e, "t"));
    m.to = Some(who(to_key));
    if !s(e, "brief").is_empty() {
        m.files.push(FileRef { label: "브리프", path: s(e, "brief").to_string() });
    }
    m
}

/// The agent's answer: its TLDR line, else the later summary (tagged), plus the answer file. It replies to the ask.
fn answer(e: &Value, gist: Option<&Value>, asked: &Msg) -> Msg {
    let sm = obj(e, "summary");
    let actor = who(s(e, "actor"));
    let mut text = text_lines(s(e, "say"));
    let mut tag = "";
    if s(e, "status") == "skipped" {
        text = vec![if truthy(sm.get("reason")) { format!("건너뜀: {}", text_of(&sm["reason"])) } else { "건너뜀".into() }];
    } else if s(e, "status") == "error" {
        text = vec![if truthy(sm.get("error")) { format!("실패: {}", text_of(&sm["error"]).chars().take(160).collect::<String>()) } else { "실패".into() }];
    } else if let Some(g) = gist.filter(|g| text.is_empty() && !text_lines(s(g, "say")).is_empty()) {
        text = text_lines(s(g, "say"));
        tag = by_label(s(g, "by")).unwrap_or("요약");
    } else if !text.is_empty()
        && let Some(b) = by_label(s(e, "by"))
    {
        // A report-like TLDR the scribe reworded.
        tag = b;
    }
    let mut m = Msg::new(actor, text, s(e, "t"));
    m.reply = Some(Reply { who: asked.who, name: asked.name, text: asked.text.join(" ") });
    m.tag = tag;
    if !s(e, "answer").is_empty() {
        m.files.push(FileRef { label: "답", path: s(e, "answer").to_string() });
    }
    m.meta = [kind_of(e), fmt_tokens(e.get("tokens")), fmt_sec(e.get("sec"))].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · ");
    m
}

fn model_name(k: &str) -> String {
    match k {
        "opus" => "Opus".into(),
        "sonnet" => "Sonnet".into(),
        "haiku" => "Haiku".into(),
        _ => k.to_string(),
    }
}

/// What Claude spent on the task (tokens.py via jev next): per model, calls and cache read, output. Models are not
/// added up: their tokens cost differently.
pub fn claude_use(c: Option<&Value>) -> String {
    let Some(by) = c.and_then(|c| c.get("by_model")).and_then(Value::as_object) else { return String::new() };
    let parts: Vec<String> = by
        .iter()
        .filter(|(_, d)| d.get("calls").and_then(Value::as_f64).is_some_and(|n| n > 0.))
        .map(|(k, d)| {
            let or0 = |x: String| if x.is_empty() { "0 토큰".to_string() } else { x };
            format!("{} {}번 · 캐시 {} · 출력 {}", model_name(k), text_of(&d["calls"]), or0(fmt_tokens(d.get("cr"))), or0(fmt_tokens(d.get("out"))))
        })
        .collect();
    if parts.is_empty() { String::new() } else { format!("Claude {}", parts.join(" / ")) }
}

/// Jev talking: how deep this task goes (start), then what comes next, with the counts it went by. Its reasons and
/// Claude's totals go in the small line under it.
fn jev_say(e: &Value) -> Msg {
    let sm = obj(e, "summary");
    let mut m = Msg::new("jev", Vec::new(), s(e, "t"));
    m.note = true;
    let st = |k: &str| s(&sm, k).to_string();
    if s(e, "kind") == "start" {
        let a = obj(&sm, "answers");
        let has = |k: &str| truthy(a.get(k));
        let coder = if s(&a, "coder") == "sonnet" {
            Some(if has("coder_effort") { format!("코딩 Sonnet {}", text_of(&a["coder_effort"])) } else { "코딩 Sonnet".into() })
        } else if has("code_depth") {
            Some(format!("코딩 {}{}", if s(&a, "coder") == "opus" { "Opus " } else { "" }, text_of(&a["code_depth"])))
        } else {
            None
        };
        let plan = if a.get("need_plan") == Some(&Value::Bool(false)) {
            Some("계획 생략".to_string())
        } else if has("plan_depth") {
            Some(format!("계획 {}", text_of(&a["plan_depth"])))
        } else {
            None
        };
        let review = has("review").then(|| format!("검수 {}", text_of(&a["review"])));
        let depth: Vec<String> = [plan, coder, review].into_iter().flatten().collect();
        m.text = vec![if depth.is_empty() { "깊이부터 정하자".into() } else { format!("이번 판은 {}", depth.join(" · ")) }];
        if st("source") == "rules" {
            m.meta = "규칙으로 정함".into();
            m.sub = st("why");
        }
        return m;
    }
    let num = |k: &str| sm.get(k).filter(|v| v.is_number());
    let tests = st("tests");
    let counts: Vec<String> = [
        if !tests.is_empty() && tests != "none" { format!("테스트 {}", if tests == "pass" { "통과" } else { "실패" }) } else { String::new() },
        num("confirmed").map_or(String::new(), |c| {
            let high = if truthy(sm.get("confirmed_high")) { format!(" (high {})", text_of(&sm["confirmed_high"])) } else { String::new() };
            format!("지적 {}개{high}", text_of(c))
        }),
        num("round").map_or(String::new(), |r| format!("고친 횟수 {}", text_of(r))),
    ]
    .into_iter()
    .filter(|x| !x.is_empty())
    .collect();
    let round = sm.get("round").and_then(Value::as_f64).unwrap_or(0.);
    let line = match st("decision").as_str() {
        "fix" => (if round > 0. { "또 고쳐 와, 이번엔 끝내자" } else { "한 번만 더 고쳐 와" }).to_string(),
        "ask" => "이건 물어보고 가자".into(),
        "done" => (if tests == "pass" && sm.get("confirmed").and_then(Value::as_f64) == Some(0.) { "끝! 깔끔하네" } else { "끝! 수고했어" }).to_string(),
        d => format!("다음은 {}", if d.is_empty() { "?" } else { d }),
    };
    m.text = [line, counts.join(" · ")].into_iter().filter(|x| !x.is_empty()).collect();
    m.sub = [st("why"), claude_use(sm.get("claude"))].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · ");
    m
}

/// A line mine wrote itself (`talk`): no Jev decided it.
fn own(e: &Value) -> bool {
    s(e, "src") == "mine"
}

/// Whether mine itself keeps this room going (its words come from OpenCode).
pub fn talks(task: &Task) -> bool {
    task.events.iter().any(|e| own(e))
}

#[derive(Default)]
struct StepLines<'a> {
    begin: Option<&'a Value>,
    end: Option<&'a Value>,
    gist: Option<&'a Value>,
}

/// A task as a group chat, in log order. Everyone talks on the left, Jev included; the user on the right.
pub fn messages(task: &Task) -> Vec<Msg> {
    let mut steps: HashMap<&str, StepLines> = HashMap::new();
    for e in &task.events {
        let id = s(e, "step_id");
        if id.is_empty() {
            continue;
        }
        let st = steps.entry(id).or_default();
        if s(e, "kind") == "gist" {
            st.gist = Some(e);
        } else if s(e, "phase") == "begin" {
            st.begin = Some(e);
        } else if STEP.contains(&s(e, "kind")) {
            st.end = Some(e);
        }
    }
    let mut out = Vec::new();
    for e in &task.events {
        let kind = s(e, "kind");
        if kind == "gist" {
            continue;
        }
        if kind == "start" {
            let said = text_lines(s(e, "say"));
            if !said.is_empty() {
                out.push(Msg::new("claude", said, s(e, "t")));
            }
            if !own(e) {
                out.push(jev_say(e));
            }
        } else if kind == "next" {
            if !own(e) {
                out.push(jev_say(e));
            }
        } else if kind == "say" && s(e, "actor") == "user" {
            let mut text = own_lines(s(e, "say"));
            while text.last().is_some_and(String::is_empty) {
                text.pop();
            }
            let images = image_names(e.get("images"));
            if !text.is_empty() || !images.is_empty() {
                let mut m = Msg::new("user", text, s(e, "t"));
                m.own = true;
                m.images = images;
                out.push(m);
            }
        } else if kind == "say" {
            let a = who(s(e, "actor"));
            let text = text_lines(s(e, "say"));
            if !text.is_empty() {
                let mut m = Msg::new(a, text, s(e, "t"));
                m.to = truthy(e.get("to")).then(|| who(s(e, "to")));
                m.tag = by_label(s(e, "by")).unwrap_or("");
                out.push(m);
            }
        } else if s(e, "phase") == "begin" {
            out.push(ask(e));
        } else {
            let st = steps.get(s(e, "step_id")).filter(|_| !s(e, "step_id").is_empty());
            let begin = st.and_then(|x| x.begin);
            let asked = ask(begin.unwrap_or(e));
            let gist = st.and_then(|x| x.gist);
            let m = answer(e, gist, &asked);
            if begin.is_none() {
                out.push(asked);
            }
            out.push(m);
        }
    }
    out
}

/// Someone working right now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Typing {
    pub who: &'static str,
    pub name: &'static str,
    pub since: i64,
}

/// Who is working right now: steps begun without an end, in the order begun. A begin goes stale after STALE_MS, or
/// once Jev speaks after it (the pipeline moved on without its end line).
#[cfg(test)]
pub fn typing(task: &Task, now: i64) -> Vec<Typing> {
    begun(task).into_iter().filter(|t| fresh(t, now)).collect()
}

/// A begin still counts: begun less than STALE_MS ago (one stamped ahead of this clock by more than a minute — a
/// clock set back — does not count either).
pub fn fresh(t: &Typing, now: i64) -> bool {
    now - t.since < STALE_MS && t.since - now < 60_000
}

/// Steps begun without an end, whenever begun (`typing` keeps the fresh ones; this part changes only with the room's
/// lines, so the panel keeps it per room).
pub fn begun(task: &Task) -> Vec<Typing> {
    // (task, step, begin line): a task's start or Jev's call ends its own begun steps only (a session's room holds
    // several tasks; a line without a task counts as the task's own).
    let mut open: Vec<(&str, &str, &Value)> = Vec::new();
    for e in &task.events {
        let (kind, step, tid) = (s(e, "kind"), s(e, "step_id"), s(e, "task_id"));
        if kind == "start" || kind == "next" {
            open.retain(|(t, _, _)| !t.is_empty() && !tid.is_empty() && *t != tid);
        } else if s(e, "phase") == "begin" && !step.is_empty() {
            match open.iter_mut().find(|(_, k, _)| *k == step) {
                Some(slot) => *slot = (tid, step, e),
                None => open.push((tid, step, e)),
            }
        } else if !step.is_empty() && (STEP.contains(&kind) || open.iter().any(|(_, k, _)| *k == step)) {
            // A step's end line, whatever its kind (a begun step of a kind not listed ends with its own end too).
            open.retain(|(_, k, _)| *k != step);
        }
    }
    open.into_iter()
        .filter_map(|(_, _, e)| Some(Typing { who: who(s(e, "actor")), name: name_of(s(e, "actor")), since: parse_t(s(e, "t"))? }))
        .collect()
}

/// The list row: whose picture (who is typing, else who spoke last) and its last line.
#[cfg(test)]
pub fn last_line(task: &Task, now: i64) -> (&'static str, String) {
    typing_line(&typing(task, now)).unwrap_or_else(|| last_said(task))
}

/// The row for whoever is typing ("Neon 입력 중…"), if anyone.
pub fn typing_line(busy: &[Typing]) -> Option<(&'static str, String)> {
    let last = busy.last()?;
    Some((last.who, format!("{} 입력 중…", busy.iter().map(|b| b.name).collect::<Vec<_>>().join(", "))))
}

/// The row's last thing said (changes only with the room's lines).
pub fn last_said(task: &Task) -> (&'static str, String) {
    for m in messages(task).iter().rev() {
        let said: Vec<&str> = m.text.iter().map(String::as_str).filter(|t| !t.is_empty()).collect();
        if !said.is_empty() {
            return (m.who, format!("{}: {}", m.name, said.join(" ")));
        }
        if !m.images.is_empty() {
            return (m.who, format!("{}: 사진", m.name));
        }
        if let Some(f) = m.files.first().filter(|_| m.who != "claude") {
            return (m.who, format!("{}: {}", m.name, f.label));
        }
    }
    ("jev", String::new())
}

/// A line tucks under the one above it (no picture or name again): same speaker, within TUCK_MS, not a reply.
/// (mine's model keeps it; the room now goes by `annotate`.)
#[cfg(test)]
pub fn tucks(prev: Option<&Msg>, m: &Msg) -> bool {
    let Some(prev) = prev else { return false };
    if prev.who != m.who || m.reply.is_some() {
        return false;
    }
    match (parse_t(&prev.t), parse_t(&m.t)) {
        (Some(a), Some(b)) => b >= a && b - a < TUCK_MS,
        _ => false,
    }
}

/// "YYYY-MM-DD" of a real calendar day, else "" (no day divider for it).
pub fn day_key(t: &str) -> String {
    let b = t.as_bytes();
    let shape = b.len() >= 10
        && b.iter().take(10).enumerate().all(|(i, c)| if i == 4 || i == 7 { *c == b'-' } else { c.is_ascii_digit() })
        && !b.get(10).is_some_and(u8::is_ascii_digit);
    if !shape {
        return String::new();
    }
    let n = |a: usize, z: usize| t[a..z].parse::<i64>().unwrap_or(0);
    if real_day(n(0, 4), n(5, 7), n(8, 10)) { t[..10].to_string() } else { String::new() }
}

/// "12월 11일" for a day divider; "" when the day is not a real one.
pub fn fmt_day(t: &str) -> String {
    let k = day_key(t);
    if k.is_empty() {
        return k;
    }
    format!("{}월 {}일", k[5..7].parse::<u32>().unwrap_or(0), k[8..10].parse::<u32>().unwrap_or(0))
}

/// "3분" / "1시간 5분" since `since`.
pub fn fmt_wait(since: i64, now: i64) -> String {
    let m = ((now - since) / 60_000).max(0);
    if m >= 60 { format!("{}시간 {}분", m / 60, m % 60) } else { format!("{m}분") }
}

/// The room laid out as DMs: each message gets `stamp` (a centred time line above it, or "") and `pos`, its place in
/// a run of bubbles from one speaker. A time line, a note (Jev), a reply or another speaker starts a new run.
pub fn annotate(msgs: &mut [Msg], today: (i64, i64, i64)) {
    let ymd = format!("{:04}-{:02}-{:02}", today.0, today.1, today.2);
    let (mut prev_t, mut prev_day): (Option<i64>, String) = (None, String::new());
    for m in msgs.iter_mut() {
        m.stamp.clear();
        let t = parse_t(&m.t);
        let day = day_key(&m.t);
        if let Some(t) = t
            && (prev_t.is_none() || (!day.is_empty() && day != prev_day) || prev_t.is_some_and(|p| t - p >= STAMP_MS))
        {
            let hm = m.t.get(11..16).unwrap_or("").to_string();
            m.stamp = if day == ymd { hm } else { format!("{} {hm}", fmt_day(&m.t)) };
        }
        if t.is_some() {
            prev_t = t;
        }
        if !day.is_empty() {
            prev_day = day;
        }
    }
    let joins = |a: &Msg, b: &Msg| !a.note && !b.note && a.who == b.who && b.stamp.is_empty() && b.reply.is_none();
    for i in 0..msgs.len() {
        let before = i > 0 && joins(&msgs[i - 1], &msgs[i]);
        let after = i + 1 < msgs.len() && joins(&msgs[i], &msgs[i + 1]);
        msgs[i].pos = match (before, after) {
            (true, true) => Pos::Mid,
            (true, false) => Pos::Last,
            (false, true) => Pos::First,
            (false, false) => Pos::Single,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ev(lines: &[Value]) -> Vec<Event> {
        let text: Vec<String> = lines.iter().map(Value::to_string).collect();
        parse_lines(&text).into_iter().map(Rc::new).collect()
    }

    fn base() -> Vec<String> {
        vec![
            json!({ "t": "2026-12-10 16:03:08", "task_id": "a", "repo": "d:/nook", "actor": "jev", "kind": "start", "title": "배경 그림", "summary": { "source": "jev", "answers": { "need_plan": true, "plan_depth": "high", "code_depth": "high", "review": "astra" } } }).to_string(),
            json!({ "t": "2026-12-10 16:05:00", "task_id": "b", "repo": "d:/bid-helper", "actor": "jev", "kind": "start", "title": "국방 공고" }).to_string(),
            "{not json".to_string(),
            json!({ "t": "2026-12-10 16:07:46", "task_id": "a", "repo": "d:/nook", "actor": "neon", "kind": "plan", "brief": "D:\\nook\\plan\\brief.md", "answer": "D:\\out\\n.md", "status": "ok", "tokens": 198145, "sec": 146 }).to_string(),
            // An older script without ids: the latest task started in its repo.
            json!({ "t": "2026-12-10 16:31:03", "repo": "d:/nook", "actor": "carbon", "kind": "review", "brief": "D:\\nook\\plan\\r.md", "status": "ok", "tokens": 416737, "sec": 846 }).to_string(),
            json!({ "t": "2026-12-10 16:40:00", "task_id": "a", "repo": "d:/nook", "actor": "astra", "kind": "recheck", "status": "skipped", "summary": { "reason": "GPT 사용량 높음" } }).to_string(),
            json!({ "t": "2026-12-10 17:04:28", "task_id": "a", "repo": "d:/nook", "actor": "jev", "kind": "next", "summary": { "decision": "fix", "why": "확인된 high", "round": 0, "tests": "pass", "confirmed": 9, "confirmed_high": 2 } }).to_string(),
            json!({ "t": "2026-12-10 17:10:00", "repo": "d:/elsewhere", "actor": "neon", "kind": "review", "status": "error", "summary": { "error": "quota" } }).to_string(),
        ]
    }

    fn base_events() -> Vec<Event> {
        parse_lines(&base()).into_iter().map(Rc::new).collect()
    }

    fn chat() -> Vec<Value> {
        vec![
            json!({ "t": "2026-12-11 10:00:00", "task_id": "g", "repo": "d:/nook", "actor": "jev", "kind": "start", "title": "Room", "say": "단톡방 만들기", "summary": { "source": "rules", "answers": { "need_plan": true, "plan_depth": "high", "code_depth": "high", "review": "astra+neon" } } }),
            json!({ "t": "2026-12-11 10:00:05", "task_id": "g", "repo": "d:/nook", "actor": "neon", "kind": "plan", "phase": "begin", "step_id": "s1", "brief": "D:\\b.md", "say": "이 계획 봐줘", "to": "neon" }),
            json!({ "t": "2026-12-11 10:00:06", "task_id": "g", "repo": "d:/nook", "actor": "carbon", "kind": "plan", "phase": "begin", "step_id": "s2", "brief": "D:\\b.md", "to": "carbon" }),
            json!({ "t": "2026-12-11 10:07:00", "task_id": "g", "repo": "d:/nook", "actor": "neon", "kind": "plan", "step_id": "s1", "brief": "D:\\b.md", "answer": "D:\\n.md", "status": "ok", "say": "3단계, 완료 기준 4개요", "tokens": 350000, "sec": 415 }),
            json!({ "t": "2026-12-11 10:20:00", "task_id": "g", "repo": "d:/nook", "actor": "claude", "kind": "say", "say": "pipeline.js 고치는 중, 테스트 84개 통과", "by": "deepseek" }),
            json!({ "t": "2026-12-11 10:21:00", "task_id": "g", "repo": "d:/nook", "actor": "claude", "kind": "say", "say": "커밋 abc1234", "by": "auto" }),
            json!({ "t": "2026-12-11 10:22:00", "task_id": "g", "repo": "d:/nook", "actor": "astra", "kind": "review", "phase": "begin", "step_id": "s3", "brief": "D:\\r.md", "to": "astra" }),
            json!({ "t": "2026-12-11 10:30:00", "task_id": "g", "repo": "d:/nook", "actor": "astra", "kind": "review", "step_id": "s3", "brief": "D:\\r.md", "answer": "D:\\a.md", "status": "ok", "sec": 480 }),
            json!({ "t": "2026-12-11 10:31:00", "task_id": "g", "repo": "d:/nook", "actor": "jev", "kind": "next", "summary": { "decision": "done", "why": "테스트 통과, 남은 지적 없음", "round": 0, "tests": "pass", "confirmed": 0 } }),
            // The summary of Astra's answer lands after Jev ended the task.
            json!({ "t": "2026-12-11 10:31:30", "task_id": "g", "repo": "d:/nook", "actor": "astra", "kind": "gist", "step_id": "s3", "say": "지적 0개예요", "by": "deepseek" }),
        ]
    }

    fn task<'a>(tasks: &'a [Task], id: &str) -> &'a Task {
        tasks.iter().find(|t| t.id == id).unwrap()
    }

    #[test]
    fn events_become_tasks_newest_first() {
        let e = base_events();
        assert_eq!(e.len(), 7, "the broken line is skipped");
        let tasks = group(&e);
        let got: Vec<(&str, State)> = tasks.iter().map(|t| (t.id.as_str(), t.state)).collect();
        assert_eq!(got, [("other:d:/elsewhere", State::Error), ("a", State::Fix), ("b", State::Run)]);
        let a = task(&tasks, "a");
        assert_eq!(a.title, "배경 그림");
        assert_eq!(a.events.iter().map(|e| s(e, "actor")).collect::<Vec<_>>(), ["jev", "neon", "carbon", "astra", "jev"], "the id-less Carbon line joins the nook task");
        assert_eq!(repo_name(&a.repo), "nook");
        assert_eq!(repo_name(""), "기타");
    }

    #[test]
    fn a_step_whose_start_was_not_read_stays_its_own_task() {
        let tasks = group(&ev(&[
            json!({ "t": "2026-12-10 18:00:00", "task_id": "b", "repo": "d:/nook", "actor": "jev", "kind": "start", "title": "B" }),
            json!({ "t": "2026-12-10 18:01:00", "task_id": "a", "repo": "d:/nook", "actor": "jev", "kind": "next", "summary": { "decision": "done" } }),
        ]));
        let got: Vec<(&str, State, usize)> = tasks.iter().map(|t| (t.id.as_str(), t.state, t.events.len())).collect();
        assert_eq!(got, [("a", State::Done, 1), ("b", State::Run, 1)]);
        let c = group(&ev(&[
            json!({ "t": "2026-12-10 18:02:00", "task_id": "c", "actor": "jev", "kind": "next", "summary": { "decision": "fix" } }),
            json!({ "t": "2026-12-10 18:03:00", "task_id": "c", "repo": "d:/nook", "actor": "jev", "kind": "start", "title": "Build" }),
        ]));
        assert_eq!((c[0].title.as_str(), repo_name(&c[0].repo).as_str()), ("Build", "nook"));
    }

    fn brief(m: &Msg) -> String {
        format!("{}>{}", m.who, m.text.join("/"))
    }

    #[test]
    fn older_lines_read_as_ask_then_answer() {
        let tasks = group(&base_events());
        let m = messages(task(&tasks, "a"));
        assert_eq!(
            m.iter().map(brief).collect::<Vec<_>>(),
            [
                "jev>이번 판은 계획 high · 코딩 high · 검수 astra",
                "claude>계획 부탁해",
                "neon>",
                "claude>검수 부탁해",
                "carbon>",
                "claude>재확인 부탁해",
                "astra>건너뜀: GPT 사용량 높음",
                "jev>한 번만 더 고쳐 와/테스트 통과 · 지적 9개 (high 2) · 고친 횟수 0",
            ]
        );
        assert!(m.iter().all(|x| !x.own), "everyone talks on the left, Jev too");
        assert_eq!((m[1].to, m[1].files[0].label), (Some("neon"), "브리프"));
        assert_eq!(m[2].reply, Some(Reply { who: "claude", name: "Claude", text: "계획 부탁해".into() }), "an answer replies to the ask");
        assert_eq!(m[2].meta, "계획 · 19.8만 토큰 · 2분 26초");
        assert_eq!(m[2].files[0].path, "D:\\out\\n.md");
        assert_eq!(m[7].sub, "확인된 high");
    }

    #[test]
    fn a_room_with_tldrs_summaries_and_notes() {
        let tasks = group(&ev(&chat()));
        let g = &tasks[0];
        assert_eq!(g.title, "단톡방 만들기", "Claude's opening line names the room");
        assert_eq!(g.state, State::Done, "a summary after the end does not reopen the task");
        assert_eq!(g.last, "2026-12-11 10:31:00", "nor move it up the list");
        let m = messages(g);
        let b = |x: &Msg| {
            format!("{}{}:{}{}", x.who, x.to.map(|t| format!("@{t}")).unwrap_or_default(), x.text.join("/"), if x.tag.is_empty() { String::new() } else { format!("[{}]", x.tag) })
        };
        assert_eq!(
            m.iter().map(b).collect::<Vec<_>>(),
            [
                "claude:단톡방 만들기",
                "jev:이번 판은 계획 high · 코딩 high · 검수 astra+neon",
                "claude@neon:이 계획 봐줘",
                "claude@carbon:계획 부탁해",
                "neon:3단계, 완료 기준 4개요",
                "claude:pipeline.js 고치는 중, 테스트 84개 통과[요약]",
                "claude:커밋 abc1234[자동]",
                "claude@astra:검수 부탁해",
                "astra:지적 0개예요[요약]",
                "jev:끝! 깔끔하네/테스트 통과 · 지적 0개 · 고친 횟수 0",
            ]
        );
        assert_eq!(m[1].meta, "규칙으로 정함");
        assert_eq!(m[4].reply.as_ref().unwrap().text, "이 계획 봐줘", "Neon's answer replies to the ask it got");
        assert_eq!(m[4].meta, "계획 · 35만 토큰 · 6분 55초");
        assert_eq!(m[4].files, [FileRef { label: "답", path: "D:\\n.md".into() }]);
    }

    #[test]
    fn a_reworded_tldr_is_tagged_a_failure_is_not() {
        let tasks = group(&ev(&[
            json!({ "t": "2026-12-11 13:00:00", "task_id": "h", "actor": "astra", "kind": "review", "phase": "begin", "step_id": "x", "to": "astra" }),
            json!({ "t": "2026-12-11 13:05:00", "task_id": "h", "actor": "astra", "kind": "review", "step_id": "x", "status": "ok", "say": "버그 8개 나왔어요\n파이프 모드에서 0으로 끝나요", "by": "deepseek" }),
            json!({ "t": "2026-12-11 13:06:00", "task_id": "h", "actor": "astra", "kind": "recheck", "step_id": "y", "status": "error", "say": "x", "by": "deepseek" }),
        ]));
        let m: Vec<(String, &str)> = messages(&tasks[0]).into_iter().filter(|x| x.who == "astra").map(|x| (x.text.join("/"), x.tag)).collect();
        assert_eq!(m, [("버그 8개 나왔어요/파이프 모드에서 0으로 끝나요".to_string(), "요약"), ("실패".to_string(), "")]);
    }

    #[test]
    fn typing_until_stale_or_jev_moves_on() {
        let c = chat();
        let g = &group(&ev(&c[..4]))[0];
        let at = parse_t("2026-12-11 10:08:00").unwrap();
        assert_eq!(typing(g, at).iter().map(|x| x.name).collect::<Vec<_>>(), ["Carbon"], "Neon answered, Carbon still working");
        assert_eq!(last_line(g, at).1, "Carbon 입력 중…");
        assert_eq!(state_of(&g.events), State::Run);
        assert!(typing(g, parse_t("2026-12-11 10:00:06").unwrap() + STALE_MS + 1000).is_empty(), "a begin with no end goes stale");
        let mut moved = c[..4].to_vec();
        moved.push(c[8].clone());
        assert!(typing(&group(&ev(&moved))[0], at).is_empty(), "Jev spoke after it: no longer typing");
        let all = &group(&ev(&c))[0];
        assert_eq!(last_line(all, at).1, "Jev: 끝! 깔끔하네 테스트 통과 · 지적 0개 · 고친 횟수 0");
        assert_eq!(last_line(g, at), ("carbon", "Carbon 입력 중…".to_string()), "the list row shows who is typing");
        assert_eq!(last_line(all, at).0, "jev");
        assert_eq!(fmt_wait(at - 3 * 60000 - 5000, at), "3분");
        assert_eq!(fmt_wait(at - 65 * 60000, at), "1시간 5분");
    }

    #[test]
    fn a_steps_lines_stay_in_one_room_without_ids() {
        let tasks = group(&ev(&[
            json!({ "t": "2026-12-11 11:00:00", "task_id": "A", "repo": "d:/r", "actor": "jev", "kind": "start", "title": "A" }),
            json!({ "t": "2026-12-11 11:00:01", "repo": "d:/r", "actor": "astra", "kind": "review", "phase": "begin", "step_id": "S" }),
            json!({ "t": "2026-12-11 11:01:00", "task_id": "B", "repo": "d:/r", "actor": "jev", "kind": "start", "title": "B" }),
            json!({ "t": "2026-12-11 11:05:00", "repo": "d:/r", "actor": "astra", "kind": "review", "step_id": "S", "status": "ok", "say": "지적 0개요" }),
            json!({ "t": "2026-12-11 11:05:20", "repo": "d:/r", "actor": "astra", "kind": "gist", "step_id": "S", "say": "요약" }),
        ]));
        let (a, b) = (task(&tasks, "A"), task(&tasks, "B"));
        assert_eq!(a.events.len(), 4, "begin, end and gist joined A");
        assert_eq!(b.events.len(), 1);
        assert!(typing(a, parse_t("2026-12-11 11:06:00").unwrap()).is_empty());
        assert_eq!(messages(a).iter().filter(|m| m.who == "claude").count(), 1, "one ask");
    }

    #[test]
    fn a_scouts_lookup() {
        let e = vec![
            json!({ "t": "2026-12-11 12:00:00", "task_id": "s", "repo": "d:/nook", "actor": "jev", "kind": "start", "title": "S", "summary": { "answers": { "need_plan": false, "code_depth": "high", "coder": "sonnet", "coder_effort": "medium", "review": "carbon" } } }),
            json!({ "t": "2026-12-11 12:00:10", "task_id": "s", "repo": "d:/nook", "actor": "deepseek", "kind": "scout", "phase": "begin", "step_id": "k", "brief": "D:\\q.md", "say": "LIFECYCLE 어디 쓰는지 봐줘", "to": "deepseek" }),
        ];
        let s1 = &group(&ev(&e))[0];
        assert_eq!(typing(s1, parse_t("2026-12-11 12:00:30").unwrap()).iter().map(|x| x.name).collect::<Vec<_>>(), ["DeepSeek"]);
        let mut more = e.clone();
        more.push(json!({ "t": "2026-12-11 12:00:50", "task_id": "s", "repo": "d:/nook", "actor": "deepseek", "kind": "scout", "step_id": "k", "answer": "D:\\a.md", "status": "ok", "say": "4곳 찾았어요", "tokens": 162455, "sec": 39 }));
        let s2 = &group(&ev(&more))[0];
        assert!(typing(s2, parse_t("2026-12-11 12:01:00").unwrap()).is_empty());
        assert_eq!(s2.state, State::Run, "a lookup is not a step of the pipeline");
        let m = messages(s2);
        assert_eq!(m[0].text, ["이번 판은 계획 생략 · 코딩 Sonnet medium · 검수 carbon"]);
        assert_eq!(
            (m[1].to, m[1].text[0].as_str(), m[2].name, m[2].text[0].as_str(), m[2].meta.as_str()),
            (Some("deepseek"), "LIFECYCLE 어디 쓰는지 봐줘", "DeepSeek", "4곳 찾았어요", "정찰 · 16.2만 토큰 · 39초")
        );
    }

    #[test]
    fn claudes_totals_per_model() {
        let c = json!({ "by_model": { "opus": { "calls": 137, "cr": 31971291, "out": 179341 }, "sonnet": { "calls": 8, "cr": 400000, "out": 12000 } } });
        assert_eq!(claude_use(Some(&c)), "Claude Opus 137번 · 캐시 3197.1만 토큰 · 출력 17.9만 토큰 / Sonnet 8번 · 캐시 40만 토큰 · 출력 1.2만 토큰");
        assert_eq!(claude_use(Some(&json!({ "by_model": {} }))), "");
        assert_eq!(claude_use(None), "");
        let t = &group(&ev(&[json!({ "t": "2026-12-11 13:00:00", "task_id": "x", "actor": "jev", "kind": "next", "summary": { "decision": "done", "why": "남은 지적 없음", "claude": c } })]))[0];
        assert!(messages(t)[0].sub.starts_with("남은 지적 없음 · Claude Opus 137번"));
    }

    fn at(hms: &str, who: &'static str) -> Msg {
        Msg::new(who, vec!["x".into()], &format!("2026-12-11 {hms}"))
    }

    #[test]
    fn a_speakers_lines_tuck_under() {
        assert!(!tucks(None, &at("10:00:00", "claude")));
        assert!(tucks(Some(&at("10:00:00", "claude")), &at("10:06:59", "claude")));
        assert!(!tucks(Some(&at("10:00:00", "claude")), &at("10:07:00", "claude")), "7 minutes apart: a new message");
        assert!(!tucks(Some(&at("10:00:00", "claude")), &at("10:01:00", "astra")), "someone else");
        let mut r = at("10:01:00", "astra");
        r.reply = Some(Reply { who: "claude", name: "Claude", text: "검수 부탁해".into() });
        assert!(!tucks(Some(&at("10:00:00", "astra")), &r), "a reply shows its own head");
        let jevs = messages(&group(&ev(&[
            json!({ "t": "2026-12-11 10:00:00", "task_id": "j", "actor": "jev", "kind": "start", "title": "J" }),
            json!({ "t": "2026-12-11 10:02:00", "task_id": "j", "actor": "jev", "kind": "next", "summary": { "decision": "fix", "round": 1 } }),
        ]))[0]);
        assert_eq!(jevs.iter().map(|x| x.text[0].as_str()).collect::<Vec<_>>(), ["깊이부터 정하자", "또 고쳐 와, 이번엔 끝내자"]);
        assert!(tucks(Some(&jevs[0]), &jevs[1]));
        assert_eq!(fmt_day("2026-12-01 09:00:00"), "12월 1일");
        assert_eq!(fmt_day(""), "");
        assert!(!tucks(Some(&at("12:00:00", "claude")), &at("10:00:00", "claude")), "logged out of order");
        let mut unknown = at("10:00:00", "claude");
        unknown.t = "unknown".into();
        assert!(!tucks(Some(&at("10:00:00", "claude")), &unknown), "missing time");
        assert_eq!(fmt_day("2026-13-40 10:00:00"), "");
        assert_eq!(day_key("unknown"), "");
        assert_eq!(day_key("2026-02-28 10:00:00"), "2026-02-28");
        let mut bad = at("10:01:00", "claude");
        bad.t = "2026-04-31 10:01:00".into();
        assert!(!tucks(Some(&at("10:00:00", "claude")), &bad));
        assert_eq!(parse_t("2026-04-31 10:01:00"), None);
        assert_eq!(day_key("2026-12-110 10:00:00"), "");
        assert_eq!(unlaugh("버그ㅠ목록.py 봐줘"), "버그ㅠ목록.py 봐줘");
        assert_eq!(unlaugh("OKㅋㅋ 나옴 ㅎㅎ"), "OK 나옴");
    }

    #[test]
    fn review_findings_and_laughing_letters() {
        let t = &group(&ev(&[
            json!({ "t": "2026-12-11 10:00:00", "task_id": "r", "actor": "jev", "kind": "start", "title": "R", "summary": { "source": "rules", "answers": { "review": "astra" }, "why": "HTTP 503" } }),
            json!({ "t": "2026-12-11 10:01:00", "task_id": "r", "actor": "neon", "kind": "review", "phase": "begin", "step_id": "z", "say": "검수 부탁ㅋㅋ", "to": "neon" }),
            json!({ "t": "2026-12-11 10:05:00", "task_id": "r", "actor": "neon", "kind": "review", "step_id": "z", "status": "ok", "answer": "D:\\a.md" }),
        ]))[0];
        let m = messages(t);
        assert_eq!(m[0].sub, "HTTP 503", "why Jev fell back to rules");
        assert_eq!(m[1].text, ["검수 부탁"], "no laughing letters, even from an ask typed by hand");
        assert_eq!(m[2].reply.as_ref().unwrap().text, "검수 부탁");
        assert_eq!(last_line(t, parse_t("2026-12-11 10:06:00").unwrap()), ("neon", "Neon: 답".to_string()), "an answer with only its file still leads the list");
        let f = &group(&ev(&[json!({ "t": "2026-12-11 10:00:00", "task_id": "f", "actor": "claude", "kind": "say", "say": "한글_ㅠ.py 고침 ㅎㅎ" })]))[0];
        assert_eq!(messages(f)[0].text, ["한글_ㅠ.py 고침"]);
    }

    #[test]
    fn formats() {
        assert_eq!(fmt_tokens(Some(&json!(9999))), "9999 토큰");
        assert_eq!(fmt_tokens(Some(&json!(20000))), "2만 토큰");
        assert_eq!(fmt_tokens(None), "");
        assert_eq!(fmt_sec(Some(&json!(59))), "59초");
        assert_eq!(fmt_sec(Some(&json!(846))), "14분 6초");
        let today = (2026, 12, 10);
        assert_eq!(fmt_time("2026-12-10 17:04:28", today), "17:04");
        assert_eq!(fmt_time("2026-12-09 23:59:00", today), "12/09 23:59");
        assert_eq!(state_of(&[]), State::Run);
    }

    #[test]
    fn the_users_own_messages() {
        let tasks = group(&ev(&[
            json!({ "t": "2026-12-13 10:00:00", "task_id": "u", "repo": "d:/nook", "actor": "jev", "kind": "start", "say": "시작", "pane": "7", "mine_run": "123-456" }),
            json!({ "t": "2026-12-13 10:01:00", "task_id": "u", "actor": "user", "kind": "say", "say": "ㅋㅋ 이거 봐줘\n둘째 줄\n", "images": ["D:\\nook\\data\\pipeline-images\\1765000000000-00ab12cd.png", "C:\\Windows\\evil.png"] }),
            json!({ "t": "2026-12-13 10:02:00", "task_id": "u", "actor": "user", "kind": "say", "say": "", "images": ["D:\\x\\1765000000001-00ab12ce.jpg"] }),
        ]));
        let t = &tasks[0];
        assert_eq!((t.pane.as_deref(), t.mine_run.as_deref()), (Some("7"), Some("123-456")));
        let m: Vec<Msg> = messages(t).into_iter().filter(|x| x.who == "user").collect();
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].text, ["ㅋㅋ 이거 봐줘", "둘째 줄"], "the user's words stay as written");
        assert_eq!(m[0].images, ["1765000000000-00ab12cd.png"], "only pictures the panel kept");
        assert!(m[0].own && m[0].name == "나");
        assert_eq!(last_line(t, 0).1, "나: 사진", "a picture alone");
        assert!(image_names(Some(&json!(["a/../1765000000000-00ab12cd.png.exe", 5, null]))).is_empty());
    }

    #[test]
    fn one_room_per_session() {
        let tasks = group(&ev(&[
            json!({ "t": "2026-12-14 10:00:00", "task_id": "t1", "repo": "d:/nook", "actor": "jev", "kind": "start", "say": "첫 일", "session": "S", "pane": "2", "mine_run": "r" }),
            json!({ "t": "2026-12-14 10:05:00", "task_id": "t1", "repo": "d:/nook", "actor": "jev", "kind": "next", "summary": { "decision": "done" } }),
            json!({ "t": "2026-12-14 10:06:00", "task_id": "x", "repo": "d:/other", "actor": "jev", "kind": "start", "say": "다른 세션 없음" }),
            json!({ "t": "2026-12-14 11:00:00", "task_id": "t2", "repo": "d:/nook", "actor": "jev", "kind": "start", "say": "둘째 일", "session": "S", "pane": "3", "mine_run": "r" }),
            json!({ "t": "2026-12-14 11:01:00", "task_id": "t2", "repo": "d:/nook", "actor": "claude", "kind": "say", "say": "하는 중" }),
        ]));
        assert_eq!(tasks.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["session:S", "x"], "the session's two tasks are one room");
        let r = &tasks[0];
        assert_eq!((r.title.as_str(), r.task.as_str(), r.pane.as_deref(), r.state), ("둘째 일", "t2", Some("3"), State::Run), "named and written to by its latest task");
        assert_eq!(r.events.len(), 4);
        let said: Vec<String> = messages(r).iter().filter(|m| m.who == "claude").map(|m| m.text.join(" ")).collect();
        assert_eq!(said, ["첫 일", "둘째 일", "하는 중"]);
        assert_eq!(tasks[1].task, "x", "a task without a session is its own room");
        assert_eq!(r.tasks.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["t1", "t2"]);
    }

    #[test]
    fn a_session_room_follows_its_latest_task() {
        let mk = |t: &str, extra: Value| {
            let mut v = json!({ "t": format!("2026-12-14 {t}"), "repo": "d:/nook" });
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        let lines = vec![
            mk("10:00:00", json!({ "task_id": "t1", "actor": "jev", "kind": "start", "session": "S" })),
            mk("10:01:00", json!({ "task_id": "t1", "actor": "astra", "kind": "review", "phase": "begin", "step_id": "a1" })),
            mk("10:02:00", json!({ "task_id": "t2", "actor": "jev", "kind": "start", "session": "S" })),
            mk("10:03:00", json!({ "task_id": "t2", "actor": "neon", "kind": "plan", "phase": "begin", "step_id": "b1" })),
            // t1's late call does not end t2's step, nor stand for the room.
            mk("10:04:00", json!({ "task_id": "t1", "actor": "jev", "kind": "next", "summary": { "decision": "done" } })),
            // Logged late with an earlier time; a line with only the session.
            mk("10:03:30", json!({ "task_id": "t2", "actor": "claude", "kind": "say", "say": "늦게 온 줄" })),
            mk("10:05:00", json!({ "actor": "claude", "kind": "say", "say": "세션만", "session": "S" })),
        ];
        let tasks = group(&ev(&lines));
        assert_eq!(tasks.len(), 1, "{:?}", tasks.iter().map(|t| &t.id).collect::<Vec<_>>());
        let r = &tasks[0];
        assert_eq!(r.state, State::Run, "t2 still runs");
        assert_eq!(r.last, "2026-12-14 10:05:00");
        let names: Vec<&str> = typing(r, parse_t("2026-12-14 10:06:00").unwrap()).iter().map(|x| x.name).collect();
        assert_eq!(names, ["Neon"], "t1's call ended t1's review only");
        // The latest task with no call yet is going on, whatever an earlier one's late call says.
        let mut more = lines.clone();
        more.push(mk("10:06:00", json!({ "task_id": "t3", "actor": "claude", "kind": "say", "say": "새 일", "session": "S" })));
        more.push(mk("10:07:00", json!({ "task_id": "t1", "actor": "astra", "kind": "review", "step_id": "a1", "status": "error", "session": "S" })));
        assert_eq!(group(&ev(&more))[0].state, State::Run);
        // An id-less step line keeps to its step's room (not the latest task of the repo).
        let steps = group(&ev(&[
            mk("12:00:00", json!({ "task_id": "u1", "actor": "jev", "kind": "start", "session": "S1" })),
            mk("12:01:00", json!({ "actor": "astra", "kind": "review", "phase": "begin", "step_id": "z", "session": "S1" })),
            mk("12:02:00", json!({ "task_id": "u2", "actor": "jev", "kind": "start", "session": "S2" })),
            mk("12:03:00", json!({ "actor": "astra", "kind": "review", "step_id": "z", "status": "error" })),
        ]));
        let s1 = steps.iter().find(|t| t.id == "session:S1").unwrap();
        assert_eq!((s1.events.len(), s1.state), (3, State::Error), "the end went with its begin");
        // A task whose start went past what was read stays in the room by another line naming the session.
        let late = group(&ev(&[mk("11:00:00", json!({ "task_id": "t9", "actor": "claude", "kind": "say", "say": "x", "session": "S" }))]));
        assert_eq!(late[0].id, "session:S");
    }

    #[test]
    fn a_room_as_dms() {
        let mk = |hm: &str, who: &'static str| Msg::new(who, vec!["x".into()], &format!("2026-12-13 {hm}:00"));
        let mut jev = mk("10:03", "jev");
        jev.note = true;
        let mut reply = mk("10:04", "neon");
        reply.reply = Some(Reply { who: "claude", name: "Claude", text: "q".into() });
        let mut msgs = vec![mk("10:00", "claude"), mk("10:01", "claude"), mk("10:02", "claude"), jev, reply, mk("10:05", "neon"), mk("10:30", "neon"), mk("10:31", "user")];
        annotate(&mut msgs, (2026, 12, 13));
        assert_eq!(msgs.iter().map(|m| m.pos).collect::<Vec<_>>(), [Pos::First, Pos::Mid, Pos::Last, Pos::Single, Pos::First, Pos::Last, Pos::Single, Pos::Single]);
        assert_eq!(msgs.iter().map(|m| m.stamp.as_str()).collect::<Vec<_>>(), ["10:00", "", "", "", "", "", "10:30", ""], "a time line first and after a 10-minute gap");
        let mut other = vec![mk("10:00", "claude")];
        annotate(&mut other, (2026, 12, 14));
        assert_eq!(other[0].stamp, "12월 13일 10:00", "another day shows the day");
    }

    /// A day's worth of log (6000 lines in 150 rooms, briefs in some): what one new line costs the panel.
    #[test]
    #[ignore]
    fn cost_of_a_new_line_on_a_full_log() {
        let brief = "x".repeat(4000);
        let mut v = Vec::new();
        for i in 0..6000 {
            let room = i % 150;
            let kind = ["start", "say", "review", "say", "next"][i % 5];
            let actor = ["jev", "claude", "neon", "claude", "jev"][i % 5];
            let step = if kind == "review" { format!("s{i}") } else { String::new() };
            let b = if i % 7 == 0 { brief.as_str() } else { "" };
            let t = format!("2026-12-14 {:02}:{:02}:{:02}", 8 + i / 600, (i / 10) % 60, i % 60);
            v.push(json!({ "t": t, "task_id": format!("t{room}"), "repo": "d:/nook", "actor": actor, "kind": kind,
                "say": format!("말 {i}"), "step_id": step, "summary": { "decision": "fix", "brief": b } }));
        }
        let events = ev(&v);
        let t0 = std::time::Instant::now();
        let tasks = group(&events);
        let g = t0.elapsed();
        let t1 = std::time::Instant::now();
        for t in &tasks {
            let _ = last_line(t, 0);
            let _ = typing(t, 0);
        }
        let all = t1.elapsed();
        // The panel now: one room's rows again (the one that got the line).
        let t2 = std::time::Instant::now();
        let _ = (begun(&tasks[0]), last_said(&tasks[0]));
        eprintln!("rooms={} group={:?} every_room={:?} one_room={:?}", tasks.len(), g, all, t2.elapsed());
    }

    #[test]
    fn a_step_of_any_kind_ends_with_its_end_line_and_a_begin_from_the_future_is_not_typing() {
        let now = parse_t("2026-12-14 10:01:00").unwrap();
        let g = &group(&ev(&[
            json!({ "t": "2026-12-14 10:00:00", "task_id": "t1", "actor": "jev", "kind": "start", "say": "일" }),
            json!({ "t": "2026-12-14 10:00:01", "task_id": "t1", "actor": "carbon", "kind": "verify", "phase": "begin", "step_id": "s9" }),
        ]))[0];
        assert_eq!(typing(g, now).len(), 1);
        let g = &group(&ev(&[
            json!({ "t": "2026-12-14 10:00:00", "task_id": "t1", "actor": "jev", "kind": "start", "say": "일" }),
            json!({ "t": "2026-12-14 10:00:01", "task_id": "t1", "actor": "carbon", "kind": "verify", "phase": "begin", "step_id": "s9" }),
            json!({ "t": "2026-12-14 10:00:30", "task_id": "t1", "actor": "carbon", "kind": "verify", "step_id": "s9", "say": "됐어" }),
        ]))[0];
        assert!(typing(g, now).is_empty(), "its end line ends it");
        let g = &group(&ev(&[
            json!({ "t": "2026-12-14 10:00:00", "task_id": "t1", "actor": "jev", "kind": "start", "say": "일" }),
            json!({ "t": "2026-12-14 12:00:00", "task_id": "t1", "actor": "neon", "kind": "review", "phase": "begin", "step_id": "s1" }),
        ]))[0];
        assert!(typing(g, now).is_empty(), "stamped two hours ahead (a clock set back)");
    }
}
