//! The orchestration tracks of the wide sidebar: who worked when today (or in the last 90 minutes), and how deep each was asked
//! to think, read from Claude Code's own session logs (`<config>\projects\<folder>\<session>.jsonl`). The commands
//! there say which other AI was asked (`agy -p`, `codex exec`, `opencode run`, critic.py), its model and its
//! reasoning effort; `headroom route` answers say who decided on those (Jev, or its rules).
//!
//! Only names, roles, efforts and times are kept: never what was asked, a file's name or an answer. Nothing is sent
//! anywhere and no program is started. The reading thread sleeps while the tracks are not on screen.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use regex::Regex;
use serde_json::Value;

use crate::talk_model::{called, purpose, run_part, utc_ms};
use nook::config::Orchestration;
use nook::orchestration::{self as orch, Link, Stage, Tools};

const MIN_MS: i64 = 60 * 1000;
/// The last minutes [`Span::Split`] shows wider, and the shorter of [`Span::Recent`]'s and [`Span::Day`]'s lanes.
const NEAR_MS: i64 = 15 * MIN_MS;
const WINDOW_MS: i64 = 90 * MIN_MS;
/// A day begins at 5 in the morning: working past midnight goes on with the same one.
const DAY_FROM_S: i64 = 5 * 3600;
/// [`Span::Split`]'s earlier part is never drawn wider than its later one: this much in all, at the least.
const SPLIT_LEAST_MS: i64 = 50 * MIN_MS;
/// Where the two parts end and begin across the lane, a line between them.
const LEFT: f32 = 0.685;
const RIGHT: f32 = 0.705;
pub const CUT: f32 = 0.695;
/// The narrowest bar (2 px) and the gap to the next one, as a part of the lane.
const LEAST: f32 = 3. / 236.;
/// Bars above one another where several work at once ([`Span::Recent`], [`Span::Day`]).
pub const LEVELS: usize = 3;
/// An AI asked this long ago and not heard of since was lost (its program was closed): it is not drawn at all, rather
/// than as working all the while. The longest one is let run is 15 minutes.
const LOST_MS: i64 = 20 * 60 * 1000;
/// Claude's log says nothing for longer than any one command may take: it stopped with its last line.
const QUIET_MS: i64 = 11 * 60 * 1000;
/// Back sooner than this it did no work (a wrong option, no room left).
const BLIP_MS: i64 = 3000;

const EVERY: Duration = Duration::from_secs(2);
const SCAN: Duration = Duration::from_secs(5);
/// Logs followed at once, the latest first, and how far back a long one is looked through for the window's start.
const MAX_LOGS: usize = 500;
/// One not written to for so long is looked at again when its folder says it was, and once a minute.
const COLD: Duration = Duration::from_secs(10 * 60);
const FAR_BACK: u64 = 512 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
    Gemini,
    Claude,
    Gpt,
    /// OpenCode, whichever model it runs.
    Open,
}

/// How deep it was asked to think; `None`: the command does not say.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Effort {
    #[default]
    None,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

impl Effort {
    fn of(s: &str) -> Effort {
        match s.to_ascii_lowercase().as_str() {
            "minimal" | "low" => Effort::Low,
            "medium" => Effort::Medium,
            "high" => Effort::High,
            "xhigh" => Effort::Xhigh,
            "max" => Effort::Max,
            _ => Effort::None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Effort::None => "",
            Effort::Low => "low",
            Effort::Medium => "medium",
            Effort::High => "high",
            Effort::Xhigh => "xhigh",
            Effort::Max => "max",
        }
    }
}

/// One stretch of work. `to` None: still at it. Times are UTC, ms.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub who: Who,
    pub from: i64,
    pub to: Option<i64>,
    pub effort: Effort,
    pub role: &'static str,
    /// The model's name, when the command says it.
    pub name: Option<String>,
}

/// A decision on who does what how deep.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub at: i64,
    /// Jev decided; else Headroom's rules did.
    pub jev: bool,
    pub say: String,
}

/// What one session did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part {
    pub runs: Vec<Run>,
    pub marks: Vec<Mark>,
    /// When it last began (/clear and /resume are beginnings, too), as its hooks were run: what a hook of the user's
    /// own told it is from then. None: not seen.
    pub began: Option<i64>,
}

fn st<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

fn inside<'a>(s: &'a str, tag: &str) -> &'a str {
    let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
    s.split_once(&open).and_then(|(_, r)| r.split_once(&close)).map_or("", |(x, _)| x.trim())
}

/// "gemini-4-neon-xhigh" → ("Gemini 4 Neon", xhigh), "gpt-6.3-astra" → "GPT-6.3 Astra", "claude-opus-5-6" →
/// "Opus 5.6", "opencode-go/deepseek-v4.1-flash" → "DeepSeek v4.1 Flash".
fn model(id: &str) -> (String, Effort) {
    let id = id.rsplit('/').next().unwrap_or(id);
    let mut parts: Vec<&str> = id.split('-').filter(|p| !p.is_empty()).collect();
    let effort = parts.last().map_or(Effort::None, |p| Effort::of(p));
    if effort != Effort::None {
        parts.pop();
    }
    if parts.first() == Some(&"claude") {
        parts.remove(0);
    }
    // A build's date is not a part of its name.
    parts.retain(|p| !(p.len() >= 6 && p.bytes().all(|b| b.is_ascii_digit())));
    let mut out = String::new();
    let mut last_number = false;
    for p in &parts {
        let number = p.bytes().all(|b| b.is_ascii_digit());
        let word = match *p {
            "gpt" => "GPT".to_string(),
            "deepseek" => "DeepSeek".to_string(),
            p if p.starts_with('v') && p[1..].starts_with(|c: char| c.is_ascii_digit()) => p.to_string(),
            p => p.chars().next().map(|c| c.to_uppercase().chain(p.chars().skip(1)).collect()).unwrap_or_default(),
        };
        if !out.is_empty() {
            out.push(if number && last_number { '.' } else if out == "GPT" { '-' } else { ' ' });
        }
        out.push_str(&word);
        last_number = number;
    }
    (out.chars().take(32).collect(), effort)
}

/// A model's name by its id, only one made of a known family, numbers and the words such names have: a command's words
/// also hold what was asked, and none of that may be shown.
fn known(id: &str) -> Option<(String, Effort)> {
    const FAMILIES: [&str; 13] = ["gemini", "gpt", "deepseek", "claude", "glm", "kimi", "qwen", "grok", "mistral", "llama", "minimax", "muse", "jev"];
    const WORDS: [&str; 24] = [
        "neon", "helium", "carbon", "astra", "opus", "sonnet", "haiku", "fable", "codex", "flash", "pro", "mini", "nano", "lite", "turbo", "plus", "chat", "coder", "reasoner",
        "thinking", "preview", "latest", "fast", "air",
    ];
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[vkmr]?\d+(\.\d+)*[a-z]?$").unwrap());
    // ("glm-5:free": what follows is how it is paid for.)
    let last = &id.rsplit('/').next()?.split(':').next()?.to_ascii_lowercase();
    let mut parts = last.split('-');
    let family = parts.next()?.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    let ok = FAMILIES.contains(&family) && parts.all(|p| WORDS.contains(&p) || NUMBER.is_match(p) || Effort::of(p) != Effort::None);
    ok.then(|| model(last))
}

/// What an AI was asked for, as it is shown.
fn role(purpose: &str, about: &str) -> &'static str {
    match purpose {
        _ if about.contains("점검") || about.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| w.eq_ignore_ascii_case("critic")) => "점검",
        "plan" => "기획",
        "review" => "검수",
        _ => "도움",
    }
}

/// A helper agent of Claude's own that plans, reviews or looks for complaints: a run of Claude's. (One that codes or
/// looks things up is Claude at work, as it is without one.)
fn helper(input: &Value, at: i64) -> Option<Run> {
    let about = st(input, "description");
    let role = role(purpose("", about), about);
    let name = Some(st(input, "model")).filter(|m| nook::config::CLAUDE_MODELS.contains(m)).map(|m| model(m).0);
    (role != "도움").then(|| Run { who: Who::Claude, from: at, to: None, effort: Effort::of(st(input, "effort")), role, name })
}

/// The other AIs a command starts, as runs begun at `at`.
fn asked(command: &str, about: &str, at: i64) -> Vec<Run> {
    static MODEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?:^|\s)(?:--model|-m)[ =]+["']?([\w./:-]+)(?:#([a-z]+))?"#).unwrap());
    // Codex's option, and agy's.
    static EFFORT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"reasoning_effort\s*=\s*[\\"']*([A-Za-z]+)"#).unwrap());
    static AGY_EFFORT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"\s--effort[ =]+["']?([A-Za-z]+)"#).unwrap());
    static OPEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?im)(?:^|[\s;&|("'/\\])opencode(?:\.cmd|\.exe)?["']?\s+run\b"#).unwrap());
    static CRITIC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?im)\bpy(?:thon)?[\w.]*["']?\s[^\n]*?\bcritic\.py\b[^\n]*?\s--task\b"#).unwrap());
    // Codex under another name (`X=…\codex-x86_64….exe; "$X" exec -m gpt-…`), as one review in six is asked for.
    static OTHER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?im)["'\w}]\s+exec\s[^\n]*?(?:-m|--model)[ =]+["']?(gpt-[\w.-]+)"#).unwrap());
    let code = run_part(command);
    let mut asks = called(command, about);
    if !asks.iter().any(|a| a.0 == "chatgpt") && OTHER.captures_iter(&code).any(|c| known(&c[1]).is_some()) {
        asks.push(("chatgpt", purpose(&code, about)));
    }
    let named = |start: &[&str]| MODEL.captures_iter(&code).map(|c| c[1].to_string()).find(|m| start.iter().any(|s| m.starts_with(s)));
    let mut out = Vec::new();
    let codex = asks.iter().any(|a| a.0 == "chatgpt");
    for (who, kind) in asks {
        let role = role(kind, about);
        let gemini = who == "gemini";
        // (agy runs others' models too; beside a Codex, a GPT is taken for Codex's.)
        let model = if gemini { named(&["gemini"]).or_else(|| named(if codex { &["claude"] } else { &["claude", "gpt"] })) } else { named(&["gpt"]) };
        let (name, mut effort) = model.and_then(|m| known(&m)).unzip();
        if effort.is_none_or(|e| e == Effort::None)
            && let Some(c) = if gemini { AGY_EFFORT.captures(&code) } else { EFFORT.captures(&code) }
        {
            effort = Some(Effort::of(&c[1]));
        }
        out.push(Run { who: if gemini { Who::Gemini } else { Who::Gpt }, from: at, to: None, effort: effort.unwrap_or_default(), role, name });
    }
    let critic = CRITIC.is_match(&code);
    if critic || OPEN.is_match(&code) {
        // Another model OpenCode runs has its own name in this row; how deep stands after it ("provider/model#high").
        let said = MODEL.captures_iter(&code).find(|c| c[1].contains('/') && known(&c[1]).is_some());
        let effort = said.as_ref().and_then(|c| c.get(2)).map_or(Effort::None, |e| Effort::of(e.as_str()));
        let name = said.and_then(|c| known(&c[1])).map(|m| m.0);
        out.push(Run { who: Who::Open, from: at, to: None, effort, role: if critic { "점검" } else { role(purpose(&code, about), about) }, name });
    }
    out
}

/// `headroom route --json`'s answer as a mark: who decided, and what.
fn decision(text: &str, at: i64) -> Option<Mark> {
    static FIELD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""(source|need_plan|plan_depth|code_depth|review)"\s*:\s*"?([\w+]+)"?"#).unwrap());
    let mut f: HashMap<&str, &str> = HashMap::new();
    // The last answer: a command may print other things, older answers among them, before it.
    for c in FIELD.captures_iter(&text[text.rfind("\"source\"")?..]) {
        f.entry(c.get(1).unwrap().as_str()).or_insert(c.get(2).unwrap().as_str());
    }
    let source = *f.get("source").filter(|s| matches!(**s, "jev" | "rules"))?;
    let depth = |k: &str| f.get(k).map(|d| Effort::of(d).label()).filter(|d| !d.is_empty());
    let mut say = Vec::new();
    if f.get("need_plan") == Some(&"true") {
        say.push(depth("plan_depth").map_or("기획".into(), |d| format!("기획 {d}")));
    }
    if let Some(d) = depth("code_depth") {
        say.push(format!("코딩 {d}"));
    }
    // Two are what fits; the reviewer when no plan is needed.
    if say.len() < 2
        && let Some(r) = f.get("review").filter(|r| ["astra", "neon", "helium", "opus", "sonnet", "codex", "claude", "gemini", "deepseek"].contains(*r))
    {
        say.push(format!("검수 {}", Some(model(r).0).filter(|m| !m.is_empty()).unwrap_or("Claude".into())));
    }
    (!say.is_empty()).then(|| Mark { at, jev: source == "jev", say: say.join(" · ") })
}

/// Another AI at work: the command's id, its run, and whether Claude goes on meanwhile.
#[derive(Debug)]
struct Open {
    id: String,
    run: Run,
    background: bool,
}

/// A session's log, read line by line.
#[derive(Default, Debug)]
pub struct Reader {
    done: Part,
    open: Vec<Open>,
    /// `headroom route` commands not answered yet.
    routes: Vec<(String, i64)>,
    /// Claude at work: since when, and its last sign.
    claude: Option<(i64, i64)>,
    /// It has written something since then (its model and effort are known to be this stretch's).
    wrote: bool,
    name: Option<String>,
    effort: Effort,
}

impl Reader {
    fn coding(&self, from: i64, to: Option<i64>) -> Run {
        Run { who: Who::Claude, from, to, effort: self.effort, role: "코딩", name: self.name.clone() }
    }

    fn stop(&mut self, at: i64) {
        let Some((from, last)) = self.claude.take() else { return };
        // Heard of again much later (the window was closed in between): it stopped with its last line.
        let at = if at - last > QUIET_MS { last } else { at };
        if at > from {
            let r = self.coding(from, Some(at));
            self.done.runs.push(r);
        }
    }

    /// Claude only waits: another AI it asked and stays for has not answered.
    fn waits(&self, at: i64) -> bool {
        self.open.iter().any(|o| !o.background && at - o.run.from < LOST_MS)
    }

    /// The turn is over (done, or stopped by the user): nothing Claude stayed for goes on.
    fn turn_over(&mut self, at: i64) {
        // One lost long ago did not go on until now.
        self.open.retain(|o| o.background || at - o.run.from < LOST_MS);
        let waited: Vec<String> = self.open.iter().filter(|o| !o.background).map(|o| o.id.clone()).collect();
        waited.iter().for_each(|id| self.over(id, at));
        self.stop(at);
    }

    fn touch(&mut self, at: i64) {
        match self.claude {
            Some((_, last)) if at - last > QUIET_MS => {
                self.stop(last);
                (self.claude, self.wrote) = (Some((at, at)), false);
            }
            Some((from, last)) => self.claude = Some((from, last.max(at))),
            None if self.waits(at) => {}
            None => (self.claude, self.wrote) = (Some((at, at)), false),
        }
    }

    /// The command with this id is over.
    fn over(&mut self, id: &str, at: i64) {
        if id.is_empty() {
            return;
        }
        let (over, rest): (Vec<Open>, Vec<Open>) = std::mem::take(&mut self.open).into_iter().partition(|o| o.id == id);
        self.open = rest;
        let stayed = over.iter().any(|o| !o.background);
        // Claude only waits from the first one it stayed for, whichever answers first.
        let first = over.iter().chain(&self.open).filter(|o| !o.background && at - o.run.from < LOST_MS).map(|o| o.run.from).min();
        if stayed
            && let Some(first) = first
            && self.claude.is_some_and(|(from, _)| from <= first)
        {
            self.stop(first);
        }
        for o in over {
            if at - o.run.from >= BLIP_MS {
                self.done.runs.push(Run { to: Some(at), ..o.run });
            }
        }
        // It goes on once the last one it waited for has answered.
        if stayed && self.claude.is_none() && !self.waits(at) {
            (self.claude, self.wrote) = (Some((at, at)), false);
        }
    }

    fn said(&mut self, s: &str, meta: bool, at: i64) {
        let s = s.trim();
        if s.starts_with("<task-notification>") {
            self.over(inside(s, "tool-use-id"), at);
            self.touch(at);
        } else if s.starts_with("[Request interrupted") {
            self.turn_over(at);
        } else if !meta && !s.is_empty() && !s.starts_with("<command-") && !s.starts_with("<local-command") {
            self.touch(at);
        }
    }

    pub fn take(&mut self, v: &Value) {
        let yes = |k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
        // A helper agent's own lines, and the summary of a shortened conversation, are not this conversation.
        if yes("isSidechain") || yes("isCompactSummary") {
            return;
        }
        let Some(at) = utc_ms(st(v, "timestamp")) else { return };
        let message = v.get("message");
        let content = message.and_then(|m| m.get("content"));
        match st(v, "type") {
            "attachment" if v.get("attachment").is_some_and(|a| st(a, "hookName").starts_with("SessionStart")) => self.done.began = Some(at),
            // A notice is noted here first: Claude may hear of it only when its turn is over.
            "queue-operation" if st(v, "content").starts_with("<task-notification>") => self.over(inside(st(v, "content"), "tool-use-id"), at),
            "user" => match content {
                Some(Value::String(s)) => self.said(s, yes("isMeta"), at),
                Some(Value::Array(parts)) => {
                    for p in parts {
                        match st(p, "type") {
                            "tool_result" => self.result(p, at),
                            "text" => self.said(st(p, "text"), yes("isMeta"), at),
                            _ => {}
                        }
                    }
                }
                _ => {}
            },
            "assistant" => {
                let name = message.map(|m| st(m, "model")).filter(|m| m.starts_with("claude-")).and_then(known).map(|m| m.0).or_else(|| self.name.clone());
                let effort = if v.get("effort").is_some() { Effort::of(st(v, "effort")) } else { self.effort };
                // Another model or effort from here on: a stretch of its own.
                if self.wrote && (&name, effort) != (&self.name, self.effort) && !self.waits(at) {
                    self.stop(at);
                }
                (self.name, self.effort) = (name, effort);
                self.touch(at);
                self.wrote = true;
                let Some(Value::Array(parts)) = content else { return };
                for p in parts.iter().filter(|p| st(p, "type") == "tool_use" && matches!(st(p, "name"), "Bash" | "PowerShell" | "Agent" | "Task")) {
                    self.tool(p, at);
                }
                if matches!(message.map_or("", |m| st(m, "stop_reason")), "end_turn" | "stop_sequence") {
                    self.turn_over(at);
                }
            }
            "system" if st(v, "subtype") == "turn_duration" => self.turn_over(at),
            _ => {}
        }
    }

    fn tool(&mut self, p: &Value, at: i64) {
        let (id, input) = (st(p, "id"), p.get("input").unwrap_or(&Value::Null));
        let command = st(input, "command");
        if id.is_empty() || self.open.iter().any(|o| o.id == id) {
            return;
        }
        let background = input.get("run_in_background").and_then(Value::as_bool).unwrap_or(false);
        if matches!(st(p, "name"), "Agent" | "Task") {
            // Without a model of its own it runs on this session's.
            let named = |run: Run| Run { name: run.name.clone().or_else(|| self.name.clone()), ..run };
            let run = helper(input, at).map(named);
            self.open.extend(run.map(|run| Open { id: id.to_string(), run, background }));
            return;
        }
        for run in asked(command, st(input, "description"), at) {
            self.open.push(Open { id: id.to_string(), run, background });
        }
        if command.contains("route") && command.contains("--task") && !self.routes.iter().any(|r| r.0 == id) {
            self.routes.push((id.to_string(), at));
        }
    }

    fn result(&mut self, p: &Value, at: i64) {
        let id = st(p, "tool_use_id");
        let all: Vec<&str> = match p.get("content") {
            Some(Value::String(s)) => vec![s],
            Some(Value::Array(a)) => a.iter().map(|x| st(x, "text")).collect(),
            _ => Vec::new(),
        };
        if let Some(i) = self.routes.iter().position(|r| r.0 == id) {
            let (_, asked) = self.routes.remove(i);
            self.done.marks.extend(all.iter().find_map(|t| decision(t, asked)));
        }
        if all.first().map(|t| t.trim_start()).is_some_and(|t| t.starts_with("Command running in background") || t.starts_with("Async agent launched")) {
            // It goes on, and so does Claude; a notice says when it is over.
            self.open.iter_mut().filter(|o| o.id == id).for_each(|o| o.background = true);
        } else {
            self.over(id, at);
        }
        self.touch(at);
    }

    /// What is before `since` is not shown again.
    fn forget(&mut self, since: i64) {
        self.done.runs.retain(|r| r.to.is_none_or(|t| t >= since));
        self.done.marks.retain(|m| m.at >= since);
        self.open.retain(|o| o.run.from >= since);
        self.routes.retain(|r| r.1 >= since);
    }

    /// What the session did, as of `now`.
    pub fn part(&self, now: i64) -> Part {
        let mut p = self.done.clone();
        let going: Vec<&Open> = self.open.iter().filter(|o| now - o.run.from < LOST_MS).collect();
        p.runs.extend(going.iter().map(|o| o.run.clone()));
        if let Some((from, last)) = self.claude {
            let waits = going.iter().filter(|o| !o.background).map(|o| o.run.from).min();
            let to = waits.or((now - last >= QUIET_MS).then_some(last));
            if to.is_none_or(|t| t > from) {
                p.runs.push(self.coding(from, to));
            }
        }
        p
    }
}

// ---- what is drawn -----------------------------------------------------------------------------------------------

/// The time a lane stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Span {
    /// Today, and the last 15 minutes wider.
    Split,
    /// The last 90 minutes.
    Recent,
    /// Today.
    Day,
}

/// A stretch of work: from, to (parts of the lane, 0 to 1), the effort its height shows, and which level it is on
/// where all the AIs share one lane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    pub from: f32,
    pub to: f32,
    pub effort: Effort,
    pub level: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub who: Who,
    pub name: String,
    /// "검수 high 2분" while it works, "검수 high" for its last work.
    pub say: String,
    pub on: bool,
    pub bars: Vec<Bar>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub span: Span,
    /// What the lane's left end is: "9:55", "90분 전".
    pub start: String,
    /// The last decision and who made it, and all of them (place, Jev's).
    pub decided: Option<(bool, String)>,
    pub marks: Vec<(f32, bool)>,
    /// Who decides has a row.
    pub jev: bool,
    pub rows: Vec<Row>,
}

/// From when on the logs are read (UTC, ms).
fn read_from(now: i64, off: i64) -> i64 {
    day_start(now, off).min(now - WINDOW_MS)
}

/// Whether a session that began at `began` was told other choices than the ones in force. `since`: each time they became
/// others from when the first ones were seen, the last ones being in force. Said only when it is sure: not of one that
/// began before the first ones, or was not seen to begin.
pub fn behind(since: &[(i64, String)], p: &Part) -> bool {
    let Some(now) = since.last() else { return false };
    p.began.and_then(|t| since.iter().rev().find(|s| s.0 <= t)).is_some_and(|s| s.1 != now.1)
}

/// When the day of `now` began (UTC, ms); `off`: seconds the local clock is ahead of UTC.
fn day_start(now: i64, off: i64) -> i64 {
    let local = now.div_euclid(1000) + off - DAY_FROM_S;
    (local.div_euclid(86400) * 86400 + DAY_FROM_S - off) * 1000
}

/// A lane's time: from `start` to `end`, the part after `cut` (if any) at its own scale.
struct Axis {
    start: i64,
    cut: Option<i64>,
    end: i64,
}

impl Axis {
    fn at(&self, t: i64) -> f32 {
        let part = |a: i64, b: i64| ((t - a) as f64 / (b - a).max(1) as f64).clamp(0., 1.) as f32;
        match self.cut {
            Some(c) if t < c => LEFT * part(self.start, c),
            Some(c) => RIGHT + (1. - RIGHT) * part(c, self.end),
            None => part(self.start, self.end),
        }
    }

    /// Where a stretch is drawn: two bars across the cut.
    fn pieces(&self, from: i64, to: i64) -> Vec<(f32, f32)> {
        match self.cut {
            Some(c) if from < c && to >= c => {
                let mut v = vec![(self.at(from), LEFT)];
                if to > c {
                    v.push((RIGHT, self.at(to)));
                }
                v
            }
            _ => vec![(self.at(from), self.at(to))],
        }
    }
}

/// A part of the work the settings give to one of them.
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub who: Who,
    pub role: &'static str,
    /// None: the tool chooses its model.
    pub name: Option<String>,
    /// `None`: left open ("자동").
    pub effort: Effort,
}

/// Who has a part of the work, by the settings: they have a row before they have done anything.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Crew {
    pub jobs: Vec<Job>,
    /// Jev decides something.
    pub jev: bool,
    /// Every row, whoever works.
    pub all: bool,
    /// When the settings were last written (UTC, ms).
    pub since: i64,
    /// Claude Code is not handed the settings.
    pub apart: bool,
}

impl Crew {
    /// By the settings `o`, the tools of this PC and how Claude Code gets the rules here.
    pub fn of(o: &Orchestration, t: &Tools, link: &Link, since: i64) -> Crew {
        let own = *link == Link::Own;
        if !own && *link != Link::Yes {
            return Crew { since, apart: true, ..Crew::default() };
        }
        // The user's own hook does what it did before there was a choice, and uses more than the settings know.
        let o = if own { &orch::of_own_hook(o) } else { o };
        let jobs = orch::jobs(o, t).into_iter().map(|j| Job {
            who: match j.tool {
                "codex" => Who::Gpt,
                "agy" => Who::Gemini,
                "opencode" => Who::Open,
                _ => Who::Claude,
            },
            role: match j.stage {
                Stage::Plan => "기획",
                Stage::Code => "코딩",
                Stage::Review | Stage::Review2 => "검수",
                Stage::Critic => "점검",
            },
            name: Some(model(j.model.split('#').next().unwrap_or("")).0).filter(|n| !n.is_empty()),
            effort: Effort::of(&j.effort),
        });
        Crew { jobs: jobs.collect(), jev: own || orch::asks_jev(o, t), all: own, since, apart: false }
    }

    /// What the settings say of `who`: its model's name (None: they do not say) and what it does how deep.
    fn say(&self, who: Who) -> Option<(Option<String>, String)> {
        let mine: Vec<&Job> = self.jobs.iter().filter(|j| j.who == who).collect();
        let first = mine.first()?;
        let mut roles: Vec<&str> = Vec::new();
        for j in &mine {
            if !roles.contains(&j.role) {
                roles.push(j.role);
            }
        }
        // More than one model or depth: neither is said.
        let same = |f: &dyn Fn(&Job) -> bool| mine.iter().all(|j| f(j));
        let name = first.name.clone().filter(|_| same(&|j| j.name == first.name));
        let deep = if !same(&|j| j.effort == first.effort) { "" } else if first.effort == Effort::None { "자동" } else { first.effort.label() };
        Some((name, [roles.join("·").as_str(), deep].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ")))
    }

    /// `last` was as the settings say now, or came after them: it is shown, else what they say.
    fn stands(&self, last: &Run) -> bool {
        if last.to.is_none_or(|t| t >= self.since) || last.who == Who::Claude && last.role == "코딩" || !self.jobs.iter().any(|j| j.who == last.who) {
            return true;
        }
        self.jobs.iter().any(|j| j.who == last.who && j.role == last.role && (j.name.is_none() || last.name.is_none() || j.name == last.name) && (j.effort == Effort::None || j.effort == last.effort))
    }
}

/// The tracks of `parts` (one session's, or every session's together) as of `now`; `off`: seconds the local clock is
/// ahead of UTC. A row for each that worked and each the settings give something to; Claude always has one.
pub fn view<'a>(parts: impl Iterator<Item = &'a Part>, now: i64, off: i64, span: Span, crew: &Crew) -> View {
    // Drawn again once a minute at most while nothing happens.
    let edge = now - now.rem_euclid(MIN_MS);
    // The lane ends with the minute that runs: what begins and ends in it has its own place.
    let end = edge + MIN_MS;
    let least = if span == Span::Split { SPLIT_LEAST_MS } else { WINDOW_MS };
    let oldest = if span == Span::Recent { end - WINDOW_MS } else { day_start(now, off) };
    let (mut runs, mut marks): (Vec<&Run>, Vec<&Mark>) = (Vec::new(), Vec::new());
    for p in parts {
        runs.extend(p.runs.iter().filter(|r| r.from <= now && r.to.is_none_or(|t| t > oldest)));
        marks.extend(p.marks.iter().filter(|m| m.at <= now && m.at >= oldest));
    }
    runs.sort_by_key(|r| r.from);
    marks.sort_by_key(|m| m.at);
    // A day's lane begins with its first work.
    let first = runs.first().map(|r| r.from).into_iter().chain(marks.first().map(|m| m.at)).min().unwrap_or(end);
    // Early in the day it begins before the day did, empty there.
    let start = if span == Span::Recent { oldest } else { first.max(oldest).min(end - least).div_euclid(MIN_MS) * MIN_MS };
    let axis = Axis { start, cut: (span == Span::Split).then_some(end - NEAR_MS), end };
    // What works at once with another stands above it, on the lowest free level; the first one to end makes room.
    let mut ends: Vec<f32> = Vec::new();
    let mut bars: Vec<(Who, Bar)> = Vec::new();
    for r in &runs {
        for (from, to) in axis.pieces(r.from.max(oldest), r.to.filter(|t| *t <= now).unwrap_or(end)) {
            let mut level = 0;
            if r.who != Who::Claude && span != Span::Split {
                level = ends.iter().position(|e| *e <= from).unwrap_or(ends.len());
                if level == LEVELS {
                    level = (0..LEVELS).min_by(|a, b| ends[*a].total_cmp(&ends[*b])).unwrap_or(0);
                }
                if level == ends.len() {
                    ends.push(0.);
                }
                ends[level] = to.max(from + LEAST);
            }
            bars.push((r.who, Bar { from, to, effort: r.effort, level }));
        }
    }
    let rows = [(Who::Gemini, "Gemini"), (Who::Claude, "Claude"), (Who::Gpt, "GPT"), (Who::Open, "OpenCode")]
        .into_iter()
        .filter(|(who, _)| crew.all || *who == Who::Claude || crew.jobs.iter().any(|j| j.who == *who) || runs.iter().any(|r| r.who == *who))
        .map(|(who, plain)| {
            let mine: Vec<&&Run> = runs.iter().filter(|r| r.who == who).collect();
            // The one that began first of those still going (what Claude asked a helper of its own for before Claude
            // itself), else the last one over, else what the settings give it.
            let at_it = |r: &&&&Run| r.to.is_none_or(|t| t > now);
            let going = mine.iter().filter(at_it).find(|r| who != Who::Claude || r.role != "코딩").or_else(|| mine.iter().find(|r| at_it(&r)));
            let shown = going.or_else(|| mine.iter().max_by_key(|r| r.to).filter(|r| crew.stands(r)));
            let given = crew.say(who).filter(|_| shown.is_none());
            let mut say = shown.map_or(String::new(), |r| [r.role, r.effort.label()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" "));
            if let Some((_, s)) = &given {
                say.clone_from(s);
            }
            if let Some(m) = going.map(|r| (edge - r.from) / MIN_MS).filter(|m| *m > 0) {
                say += &if m >= 60 { format!(" {}시간 {}분", m / 60, m % 60) } else { format!(" {m}분") };
            }
            Row {
                who,
                name: shown.and_then(|r| r.name.clone()).or(given.and_then(|g| g.0)).unwrap_or(plain.into()),
                say,
                on: going.is_some(),
                bars: bars.iter().filter(|b| b.0 == who).map(|b| b.1).collect(),
            }
        })
        .collect();
    let clock = (start.div_euclid(1000) + off).rem_euclid(86400);
    View {
        span,
        start: if span == Span::Recent { "90분 전".into() } else { format!("{}:{:02}", clock / 3600, clock % 3600 / 60) },
        decided: marks.last().map(|m| (m.jev, m.say.clone())),
        marks: marks.iter().map(|m| (axis.at(m.at), m.jev)).collect(),
        jev: crew.all || crew.jev || !marks.is_empty(),
        rows,
    }
}

// ---- following the logs ------------------------------------------------------------------------------------------

pub fn now_utc() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// A session's log and how far it was read.
#[derive(Default)]
struct Log {
    offset: u64,
    /// Its length then: a line left unfinished is not read again until something is added.
    len: u64,
    started: bool,
    /// When it was last written, as its folder said at the last look; and whether it is worth asking the file itself.
    written: Option<SystemTime>,
    hot: bool,
    reader: Reader,
}

/// Where in a log of `len` bytes the lines since `since` begin (or earlier): looked for backwards, a look every few MB.
/// The logs of a long day are over 100 MB.
fn start_of(f: &mut std::fs::File, len: u64, since: i64, go: &dyn Fn() -> bool) -> Option<u64> {
    const STEP: u64 = 4 * 1024 * 1024;
    const LOOK: u64 = 128 * 1024;
    static TIME: LazyLock<regex::bytes::Regex> = LazyLock::new(|| regex::bytes::Regex::new(r#""timestamp":"(\d{4}-\d\d-\d\dT[\d:.]+Z)""#).unwrap());
    let mut at = len;
    let mut buf = Vec::new();
    while at > STEP && len - at < FAR_BACK {
        if !go() {
            return None;
        }
        at -= STEP;
        buf.clear();
        if f.seek(SeekFrom::Start(at)).is_err() || f.by_ref().take(LOOK).read_to_end(&mut buf).is_err() {
            return Some(at);
        }
        let latest = TIME.captures_iter(&buf).filter_map(|c| utc_ms(std::str::from_utf8(&c[1]).ok()?)).max();
        if latest.is_some_and(|t| t < since) {
            return Some(at);
        }
    }
    Some(if at <= STEP { 0 } else { at })
}

impl Log {
    /// Reads what is new, as long as `go` says so (the rest the next time); whether there was anything.
    fn read(&mut self, path: &Path, since: i64, go: &dyn Fn() -> bool) -> bool {
        let Ok(mut f) = std::fs::File::open(path) else { return false };
        let Ok(len) = f.metadata().map(|m| m.len()) else { return false };
        let anew = len < self.len;
        if anew {
            *self = Log::default();
        }
        if len == self.len && self.started {
            return false;
        }
        let mut skip = false;
        if !self.started {
            let Some(at) = start_of(&mut f, len, since, go) else { return anew };
            self.started = true;
            self.offset = at;
            // Begun inside a line, most likely: its rest is no line.
            skip = self.offset > 0;
        }
        if f.seek(SeekFrom::Start(self.offset)).is_err() {
            return anew;
        }
        let mut lines = BufReader::with_capacity(256 * 1024, f.take(len - self.offset));
        let mut line = Vec::new();
        let mut any = anew;
        loop {
            if !go() {
                return any;
            }
            line.clear();
            match lines.read_until(b'\n', &mut line) {
                // A line not finished yet is read again the next time.
                Ok(n) if n > 0 && line.last() == Some(&b'\n') => self.offset += n as u64,
                _ => break,
            }
            if std::mem::take(&mut skip) || !wanted(&line) {
                continue;
            }
            if let Ok(v) = serde_json::from_slice::<Value>(&line) {
                self.reader.take(&v);
                any = true;
            }
        }
        self.len = len;
        any
    }
}

/// Most of a log is requests and pictures of no use here: told by the line's beginning, or by having no such type.
fn wanted(line: &[u8]) -> bool {
    if let Some(rest) = line.strip_prefix(b"{\"type\":\"").filter(|r| !r.starts_with(b"attachment\"")) {
        return [&b"queue-operation\""[..], b"system\"", b"user\"", b"assistant\""].iter().any(|t| rest.starts_with(t));
    }
    static TYPE: LazyLock<regex::bytes::Regex> = LazyLock::new(|| regex::bytes::Regex::new(r#""type":"(?:user|assistant|system|queue-operation)"|"hookName":"SessionStart"#).unwrap());
    TYPE.is_match(line)
}

/// The session logs written since `since` under these `projects` folders, the latest first.
fn logs(roots: &[PathBuf], since: SystemTime) -> Vec<(SystemTime, String, PathBuf)> {
    let mut found: Vec<(SystemTime, String, PathBuf)> = Vec::new();
    for dir in roots.iter().filter_map(|r| std::fs::read_dir(r).ok()).flat_map(|d| d.flatten()) {
        let Ok(files) = std::fs::read_dir(dir.path()) else { continue };
        for f in files.flatten() {
            let path = f.path();
            let Some(m) = f.metadata().ok().filter(|m| m.is_file()).and_then(|m| m.modified().ok()) else { continue };
            if m >= since
                && path.extension().is_some_and(|x| x == "jsonl")
                && let Some(id) = path.file_stem().map(|s| s.to_string_lossy().into_owned())
            {
                found.push((m, id, path));
            }
        }
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    found.truncate(MAX_LOGS);
    found
}

/// Every session's part, by its id.
pub type Parts = HashMap<String, Part>;

/// Following the logs until dropped; asleep unless active.
pub struct Tracks {
    active: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::Thread>,
}

impl Tracks {
    /// `dirs`: Claude Code's config folders. `send` hears of every change and of every new minute.
    pub fn start(dirs: Vec<PathBuf>, send: impl Fn(Parts) -> bool + Send + 'static) -> Tracks {
        let (active, stop) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let (a, s) = (Arc::clone(&active), Arc::clone(&stop));
        let run = move || {
            let mut logs_read: HashMap<PathBuf, (String, Log)> = HashMap::new();
            let mut scanned: Option<Instant> = None;
            let mut minute = 0;
            // Asked at every line: hidden or off in the middle of a long log, it stops there.
            let go = || a.load(Ordering::Acquire) && !s.load(Ordering::Acquire);
            while !s.load(Ordering::Acquire) {
                if !a.load(Ordering::Acquire) {
                    scanned = None;
                    minute = 0;
                    std::thread::park();
                    continue;
                }
                let now = now_utc();
                // All a lane may stand for, whichever is drawn.
                let since = read_from(now, crate::resets_model::local_offset());
                let mut changed = false;
                if scanned.is_none_or(|t| t.elapsed() >= SCAN) {
                    scanned = Some(Instant::now());
                    // One folder may be there under two names (an account's is a junction to the first one's).
                    let mut roots: Vec<PathBuf> = dirs.iter().filter_map(|d| d.join("projects").canonicalize().ok()).collect();
                    roots.sort();
                    roots.dedup();
                    let found = logs(&roots, SystemTime::now() - Duration::from_millis((now - since) as u64));
                    let before = logs_read.len();
                    logs_read.retain(|p, _| found.iter().any(|f| f.2 == *p));
                    changed = logs_read.len() != before;
                    for (written, id, path) in found {
                        let log = &mut logs_read.entry(path).or_insert_with(|| (id, Log::default())).1;
                        log.hot = log.written != Some(written) || written.elapsed().map_or(true, |t| t < COLD);
                        log.written = Some(written);
                    }
                }
                let all = now / 60_000 != minute;
                for (path, (_, log)) in &mut logs_read {
                    if log.hot || !log.started || all {
                        changed |= log.read(path, since, &go);
                    }
                }
                if !go() {
                    // All is sent when it is seen again.
                    continue;
                }
                if changed || now / 60_000 != minute {
                    minute = now / 60_000;
                    logs_read.values_mut().for_each(|l| l.1.reader.forget(since));
                    let mut parts = Parts::new();
                    for (id, l) in logs_read.values() {
                        // One session gone on with from another folder has two logs.
                        let (p, more) = (parts.entry(id.clone()).or_default(), l.reader.part(now));
                        p.runs.extend(more.runs);
                        p.marks.extend(more.marks);
                        p.began = p.began.max(more.began);
                    }
                    if !send(parts) {
                        return;
                    }
                }
                std::thread::park_timeout(EVERY);
            }
        };
        let thread = std::thread::Builder::new().name("tracks".into()).spawn(run).ok().map(|h| h.thread().clone());
        Tracks { active, stop, thread }
    }

    pub fn set_active(&self, on: bool) {
        if self.active.swap(on, Ordering::AcqRel) != on
            && let Some(t) = &self.thread
        {
            t.unpark();
        }
    }
}

impl Drop for Tracks {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(t) = &self.thread {
            t.unpark();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const T0: &str = "2026-12-28T05:00:00.000Z";

    fn t(min: i64, sec: i64) -> String {
        format!("2026-12-28T{:02}:{:02}:{sec:02}.000Z", 5 + min / 60, min % 60)
    }

    fn ms(min: i64, sec: i64) -> i64 {
        utc_ms(&t(min, sec)).unwrap()
    }

    fn user(at: String, s: &str) -> Value {
        json!({"type": "user", "timestamp": at, "message": {"content": s}})
    }

    fn bash(at: String, id: &str, command: &str, about: &str, background: bool) -> Value {
        json!({"type": "assistant", "timestamp": at, "effort": "xhigh", "message": {"model": "claude-opus-5-6", "stop_reason": "tool_use",
            "content": [{"type": "tool_use", "id": id, "name": "Bash", "input": {"command": command, "description": about, "run_in_background": background}}]}})
    }

    fn back(at: String, id: &str, s: &str) -> Value {
        json!({"type": "user", "timestamp": at, "message": {"content": [{"type": "tool_result", "tool_use_id": id, "content": s}]}})
    }

    fn end(at: String) -> Value {
        json!({"type": "assistant", "timestamp": at, "message": {"model": "claude-opus-5-6", "stop_reason": "end_turn", "content": [{"type": "text", "text": "끝"}]}})
    }

    fn read(lines: &[Value]) -> Reader {
        let mut r = Reader::default();
        lines.iter().for_each(|l| r.take(l));
        r
    }

    fn of(p: &Part, who: Who) -> Vec<(i64, Option<i64>, &'static str)> {
        let min = |t: i64| (t - utc_ms(T0).unwrap()) / 60_000;
        p.runs.iter().filter(|r| r.who == who).map(|r| (min(r.from), r.to.map(min), r.effort.label())).collect()
    }

    #[test]
    fn models_by_their_ids() {
        let m = |s: &str| model(s);
        assert_eq!(m("gemini-4-neon-xhigh"), ("Gemini 4 Neon".into(), Effort::Xhigh));
        assert_eq!(m("gemini-helium-high"), ("Gemini Helium".into(), Effort::High));
        assert_eq!(m("gpt-6.3-astra"), ("GPT-6.3 Astra".into(), Effort::None));
        assert_eq!(m("claude-opus-5-6").0, "Opus 5.6");
        assert_eq!(m("claude-haiku-4-5-20251001").0, "Haiku 4.5");
        assert_eq!(m("opencode-go/deepseek-v4.1-flash").0, "DeepSeek v4.1 Flash");
        assert_eq!(m("").0, "");
    }

    #[test]
    fn a_plan_waited_for_is_not_claudes_work() {
        let r = read(&[
            user(t(0, 0), "고쳐줘"),
            bash(t(2, 0), "a", "agy --model gemini-4-neon-xhigh --sandbox -p \"$T\" </dev/null", "Ask Neon to plan", false),
            back(t(6, 0), "a", "계획"),
            end(t(10, 0)),
        ]);
        let p = r.part(ms(30, 0));
        assert_eq!(of(&p, Who::Gemini), [(2, Some(6), "xhigh")]);
        assert_eq!(of(&p, Who::Claude), [(0, Some(2), "xhigh"), (6, Some(10), "xhigh")]);
        let g = p.runs.iter().find(|r| r.who == Who::Gemini).unwrap();
        assert_eq!((g.role, g.name.as_deref()), ("기획", Some("Gemini 4 Neon")));
    }

    #[test]
    fn in_the_background_both_work_until_the_notice() {
        let codex = r#"cmd /c "codex exec --sandbox read-only -m gpt-6.3-astra -c model_reasoning_effort=high - < q.txt""#;
        let mut r = read(&[
            user(t(0, 0), "검수해줘"),
            bash(t(1, 0), "a", codex, "Have Astra review it", true),
            back(t(1, 1), "a", "Command running in background with ID: x"),
            end(t(5, 0)),
        ]);
        let p = r.part(ms(7, 0));
        assert_eq!(of(&p, Who::Gpt), [(1, None, "high")], "Claude's turn is over, Astra goes on");
        assert_eq!(of(&p, Who::Claude), [(0, Some(5), "xhigh")]);
        let notice = "<task-notification>\n<tool-use-id>a</tool-use-id>\n<status>completed</status></task-notification>";
        r.take(&json!({"type": "queue-operation", "operation": "enqueue", "timestamp": t(8, 0), "content": notice}));
        r.take(&user(t(9, 0), notice));
        let p = r.part(ms(12, 0));
        assert_eq!(of(&p, Who::Gpt), [(1, Some(8), "high")], "its first notice counts");
        assert_eq!(of(&p, Who::Claude), [(0, Some(5), "xhigh"), (9, None, "xhigh")]);
    }

    #[test]
    fn one_never_heard_of_again_is_not_drawn_as_working() {
        let r = read(&[user(t(0, 0), "x"), bash(t(1, 0), "a", "codex exec -m gpt-6.3-astra x", "Review", true), back(t(1, 1), "a", "Command running in background with ID: x"), end(t(2, 0))]);
        assert_eq!(of(&r.part(ms(20, 0)), Who::Gpt), [(1, None, "")]);
        assert!(of(&r.part(ms(22, 0)), Who::Gpt).is_empty());
        // A window closed in the middle of Claude's turn: it stopped with its last line.
        let r = read(&[user(t(0, 0), "x"), bash(t(3, 0), "b", "cargo build", "Build", false)]);
        assert_eq!(of(&r.part(ms(8, 0)), Who::Claude), [(0, None, "xhigh")]);
        assert_eq!(of(&r.part(ms(40, 0)), Who::Claude), [(0, Some(3), "xhigh")]);
    }

    #[test]
    fn a_wrong_option_a_mention_and_a_helpers_lines_are_no_work() {
        let r = read(&[
            user(t(0, 0), "x"),
            bash(t(1, 0), "a", "agy --modl x -p y", "Ask Neon", false),
            back(t(1, 1), "a", "unknown option"),
            bash(t(2, 0), "b", "cat > q.txt <<'E'\ncodex exec foo\nopencode run bar\nE\nwc q.txt", "Write", false),
            json!({"type": "assistant", "isSidechain": true, "timestamp": t(3, 0), "message": {"content": [{"type": "tool_use", "id": "c", "name": "Bash", "input": {"command": "codex exec x"}}]}}),
        ]);
        let p = r.part(ms(4, 0));
        assert!(p.runs.iter().all(|r| r.who == Who::Claude), "{p:?}");
    }

    #[test]
    fn stopped_by_the_user_and_two_at_once() {
        let gpt = "codex exec -m gpt-6.3-astra x";
        let mut r = read(&[user(t(0, 0), "x"), bash(t(1, 0), "a", gpt, "Review", false), user(t(2, 0), "[Request interrupted by user]"), user(t(3, 0), "다시")]);
        let p = r.part(ms(5, 0));
        assert_eq!(of(&p, Who::Gpt), [(1, Some(2), "")], "stopped with the turn");
        assert_eq!(of(&p, Who::Claude), [(0, Some(1), "xhigh"), (3, None, "xhigh")]);
        // Two asked at once: Claude waits for both.
        for l in [bash(t(4, 0), "b", gpt, "Review", false), bash(t(4, 1), "c", "agy --model gemini-4-neon-high -p x", "Review", false), back(t(6, 0), "b", "ok"), back(t(8, 0), "c", "ok"), end(t(9, 0))] {
            r.take(&l);
        }
        let p = r.part(ms(10, 0));
        assert_eq!(of(&p, Who::Claude), [(0, Some(1), "xhigh"), (3, Some(4), "xhigh"), (8, Some(9), "xhigh")]);
        assert_eq!(of(&p, Who::Gemini), [(4, Some(8), "high")]);
        // The later one answers first: Claude waited since the first.
        let mut r2 = read(&[user(t(0, 0), "x"), bash(t(1, 0), "a", gpt, "Review", false), bash(t(3, 0), "b", gpt, "Review", false), back(t(4, 0), "b", "ok"), back(t(6, 0), "a", "ok"), end(t(7, 0))]);
        assert_eq!(of(&r2.part(ms(8, 0)), Who::Claude), [(0, Some(1), "xhigh"), (6, Some(7), "xhigh")]);
        // Another effort from the next turn on: the wait for its first word is that turn's.
        r2.take(&user(t(8, 0), "x"));
        r2.take(&json!({"type": "assistant", "timestamp": t(9, 0), "effort": "high", "message": {"model": "claude-opus-5-6", "content": []}}));
        assert_eq!(of(&r2.part(ms(10, 0)), Who::Claude).last(), Some(&(8, None, "high")));
        // One lost in the middle of a turn did not go on until that turn's end.
        let r3 = read(&[user(t(0, 0), "x"), bash(t(1, 0), "a", gpt, "Review", false), json!({"type": "system", "subtype": "turn_duration", "timestamp": t(50, 0)})]);
        assert!(of(&r3.part(ms(51, 0)), Who::Gpt).is_empty());
        // Its window closed, and picked up an hour later: the pause is no work.
        r.take(&user(t(11, 0), "x"));
        r.take(&bash(t(12, 0), "d", "ls", "", false));
        r.take(&json!({"type": "system", "subtype": "turn_duration", "timestamp": t(70, 0)}));
        assert_eq!(of(&r.part(ms(71, 0)), Who::Claude).last(), Some(&(11, Some(12), "xhigh")));
    }

    #[test]
    fn what_was_asked_is_never_a_name() {
        let a = asked("opencode run \"put -m docs/payroll.txt here\"", "", 0);
        assert_eq!((a.len(), &a[0].name), (1, &None));
        for asks in ["codex exec \"-m gpt-salary.xlsx\"", "codex exec \"see -m gpt-payroll\"", "codex exec \"-m gpt-6.3-payroll\""] {
            let a = asked(asks, "", 0);
            assert_eq!((a.len(), &a[0].name), (1, &None), "{asks}");
        }
        assert!(asked("docker exec web git commit -m gpt-fix", "", 0).is_empty());
        // What a PowerShell here-string asks for is not run; what comes after it is.
        let a = asked("$q=@'\nnot -m gpt-5, nor codex exec\n'@ + $rest\ncmd /c \"codex exec -m gpt-6.3-astra -c model_reasoning_effort=xhigh -\"", "review", 0);
        assert!(a.len() == 1 && a[0].name.as_deref() == Some("GPT-6.3 Astra") && a[0].effort == Effort::Xhigh, "{a:?}");
        assert!(asked("$q=@'\ncodex exec -m gpt-5\n'@", "", 0).is_empty());
        assert_eq!(known("gpt-6.3-astra").unwrap().0, "GPT-6.3 Astra");
        assert_eq!(known("gemini-helium-high"), Some(("Gemini Helium".into(), Effort::High)));
        assert_eq!(known("claude-haiku-4-5-20251001").unwrap().0, "Haiku 4.5");
        assert_eq!(decision(r#"{"source":"jev","answers":{"code_depth":"high","review":"claude"}}"#, 0).unwrap().say, "코딩 high · 검수 Claude");
        assert_eq!(decision(r#"{"source":"payroll","answers":{"code_depth":"high"}}"#, 0), None);
        assert_eq!(decision(r#"{"source":"rules","answers":{"code_depth":"high","review":"payroll"}}"#, 0).unwrap().say, "코딩 high");
    }

    #[test]
    fn codex_under_another_name() {
        let a = asked("CX=\"C:/x/codex-x86_64-pc-windows-msvc.exe\"; timeout 580 \"$CX\" exec --sandbox read-only -m gpt-6.3-astra -c model_reasoning_effort=high - < q.txt", "Have Astra review it", 0);
        assert_eq!((a.len(), a[0].who, a[0].role, a[0].effort), (1, Who::Gpt, "검수", Effort::High));
        assert!(asked("docker exec web ls -m gpt", "", 0).is_empty() && asked("grep -m 3 gpt-6 x", "", 0).is_empty());
    }

    /// As it is drawn where every row is.
    fn seen<'a>(parts: impl Iterator<Item = &'a Part>, now: i64, off: i64, span: Span) -> View {
        view(parts, now, off, span, &Crew { all: true, ..Crew::default() })
    }

    #[test]
    fn the_settings_say_who_has_a_row() {
        let tools = Tools { codex: Some("codex".into()), agy: Some("agy".into()), opencode: Some("opencode".into()), headroom: Some("headroom".into()), jev_key: true };
        let rows = |o: &Orchestration, t: &Tools, link: &Link, since: i64, p: &Part| {
            let v = view([p].into_iter(), ms(60, 0), 32400, Span::Split, &Crew::of(o, t, link, since));
            (v.jev, v.rows.iter().map(|r| format!("{} {}", r.name, r.say).trim().to_string()).collect::<Vec<_>>().join(" | "))
        };
        let (o, none) = (Orchestration::default(), Part::default());
        assert_eq!(rows(&o, &tools, &Link::Yes, 0, &none), (true, "Gemini 4 Neon 기획 자동 | Claude 코딩 자동 | GPT-6.3 Astra 검수 high".into()));
        // Chosen otherwise: another row, model and depth at once.
        let other = Orchestration { plan_tool: "opencode".into(), plan_model: "x/kimi-k3".into(), plan_depth: "low".into(), review_effort: "max".into(), astra_effort: "max".into(), coder: "opus".into(), code_effort: "high".into(), ..o.clone() };
        assert_eq!(rows(&Orchestration { plan_mode: "always".into(), ..other.clone() }, &tools, &Link::Yes, 0, &none), (false, "Opus 코딩 high | GPT-6.3 Astra 검수 max | Kimi K3 기획 low".into()));
        // Claude alone, and nothing connected: no row for what is not there.
        assert_eq!(rows(&o, &Tools::default(), &Link::Yes, 0, &none), (false, "Claude 기획·코딩·검수".into()));
        assert_eq!(rows(&o, &tools, &Link::No, 0, &none), (false, "Claude".into()));
        // The user's own hook: all of them, as before there was a choice.
        assert_eq!(rows(&other, &tools, &Link::Own, 0, &none), (true, "Gemini 4 Neon 기획 low | Opus 코딩 high | GPT-6.3 Astra 검수 max | OpenCode".into()));
        // Its last work stays until the settings say something else later; what works now is what is shown.
        let run = |who, from, to: Option<i64>, role, name: &str, effort| Run { who, from: ms(from, 0), to: to.map(|t| ms(t, 0)), effort, role, name: Some(name.into()) };
        let did = Part { runs: vec![run(Who::Gpt, 1, Some(5), "검수", "GPT-6.3 Astra", Effort::High), run(Who::Open, 2, Some(3), "도움", "Glm 5", Effort::None)], ..Part::default() };
        let max = Orchestration { review_effort: "max".into(), ..o.clone() };
        assert_eq!(rows(&max, &tools, &Link::Yes, ms(4, 0), &did).1, "Gemini 4 Neon 기획 자동 | Claude 코딩 자동 | GPT-6.3 Astra 검수 high | Glm 5 도움");
        assert_eq!(rows(&max, &tools, &Link::Yes, ms(9, 0), &did).1, "Gemini 4 Neon 기획 자동 | Claude 코딩 자동 | GPT-6.3 Astra 검수 max | Glm 5 도움");
        assert_eq!(rows(&o, &tools, &Link::Yes, ms(9, 0), &did).1.split(" | ").nth(2), Some("GPT-6.3 Astra 검수 high"), "the same as before");
        let now = Part { runs: vec![run(Who::Gpt, 58, None, "검수", "GPT-6.3 Astra", Effort::High)], ..Part::default() };
        assert_eq!(rows(&max, &tools, &Link::Yes, ms(59, 0), &now).1.split(" | ").nth(2), Some("GPT-6.3 Astra 검수 high 2분"));
    }

    #[test]
    fn the_rules_commands_are_read_back() {
        // What orchestration::rules has Claude run is what the rows are read from.
        let a = asked("agy --model gemini-4-neon --effort xhigh --sandbox --print-timeout 9m -p \"$(cat \"q.txt\")\" </dev/null", "기획을 맡김", 0);
        assert_eq!((a.len(), a[0].who, a[0].role, a[0].name.as_deref(), a[0].effort), (1, Who::Gemini, "기획", Some("Gemini 4 Neon"), Effort::Xhigh));
        let a = asked("opencode run --agent plan -m \"x/kimi-k3#high\" \"$(cat \"q.txt\")\" </dev/null", "검수를 맡김", 0);
        assert_eq!((a.len(), a[0].who, a[0].role, a[0].name.as_deref(), a[0].effort), (1, Who::Open, "검수", Some("Kimi K3"), Effort::High));
        let a = asked("codex exec --skip-git-repo-check --sandbox read-only -c approval_policy=\"never\" -m gpt-6.3-astra -c model_reasoning_effort=max -o \"a.txt\" - < \"q.txt\"", "사용자 눈으로 점검", 0);
        assert_eq!((a.len(), a[0].who, a[0].role, a[0].effort), (1, Who::Gpt, "점검", Effort::Max));
        // When it began, by its hooks; the last time counts.
        let hook = |min, name: &str| json!({"attachment": {"type": "hook_success", "hookName": name, "stdout": "x"}, "type": "attachment", "timestamp": t(min, 0)});
        assert!(wanted(hook(1, "SessionStart:startup").to_string().as_bytes()) && !wanted(hook(1, "Stop").to_string().as_bytes()));
        assert!(wanted(br#"{"type":"attachment","attachment":{"hookName":"SessionStart:clear"}}"#) && !wanted(br#"{"type":"attachment","attachment":{}}"#));
        assert_eq!(read(&[hook(1, "SessionStart:startup"), hook(4, "SessionStart:clear"), hook(6, "Stop")]).part(ms(9, 0)).began, Some(ms(4, 0)));
        // Told before the last change, after it, before a change taken back; and one begun before its log is read.
        let since: Vec<(i64, String)> = [(5, "a"), (50, "b"), (80, "a"), (90, "c")].map(|(t, m)| (t, m.to_string())).into();
        let began = |t| Part { began: Some(t), ..Part::default() };
        assert_eq!([1, 10, 60, 95].map(|t| behind(&since, &began(t))), [false, true, true, false]);
        assert_eq!([10, 60, 85].map(|t| behind(&since[..3], &began(t))), [false, true, false]);
        assert_eq!((behind(&since, &Part::default()), behind(&since[..1], &began(40)), behind(&[], &began(40))), (false, false, false));
        // Two in one command: each has its own.
        let a = asked("codex exec -m gpt-6.3-astra -c model_reasoning_effort=high - < q.txt & agy --model gemini-4-neon --effort low -p \"$(cat q.txt)\"", "검수를 맡김", 0);
        let mut both: Vec<_> = a.iter().map(|r| (r.name.as_deref().unwrap(), r.effort)).collect();
        both.sort_by_key(|b| b.0);
        assert_eq!(both, [("GPT-6.3 Astra", Effort::High), ("Gemini 4 Neon", Effort::Low)]);
        let a = asked("opencode run --agent plan -m \"x/deepseek-r1:free#low\" \"$(cat q.txt)\"", "Critic pass", 0);
        assert_eq!((a[0].role, a[0].effort, a[0].name.is_some()), ("점검", Effort::Low, true));
        let a = asked("opencode run -m X/Kimi-K3 \"x\"", "Review critical bug", 0);
        assert_eq!((a[0].role, a[0].name.as_deref()), ("검수", Some("Kimi K3")));
        // A helper of Claude's own, which goes on while Claude does, too.
        let agent = |min, id: &str, about: &str| json!({"type": "assistant", "timestamp": t(min, 0), "message": {"model": "claude-opus-5-6", "stop_reason": "tool_use", "content": [{"type": "tool_use", "id": id, "name": "Agent", "input": {"description": about, "prompt": "x", "model": "sonnet", "effort": "high"}}]}});
        let r = read(&[user(t(0, 0), "x"), agent(1, "a", "바뀐 코드 검수"), back(t(5, 0), "a", "ok"), agent(6, "b", "Find a file"), agent(7, "c", "Plan the work"), back(t(7, 5), "c", "Async agent launched successfully.")]);
        let p = r.part(ms(9, 0));
        let helped: Vec<_> = p.runs.iter().filter(|r| r.role != "코딩").map(|r| (r.role, r.name.as_deref().unwrap(), r.effort, r.to)).collect();
        assert_eq!(helped, [("검수", "Sonnet", Effort::High, Some(ms(5, 0))), ("기획", "Sonnet", Effort::High, None)]);
        assert_eq!(seen([&p].into_iter(), ms(9, 30), 32400, Span::Split).rows.iter().find(|r| r.who == Who::Claude).unwrap().say, "기획 high 2분");
    }

    #[test]
    fn opencode_and_the_critic_share_a_row() {
        let a = asked("opencode run -m opencode-go/deepseek-v4.1-flash \"hi\"", "", 0);
        assert_eq!((a[0].who, a[0].role, a[0].name.as_deref()), (Who::Open, "도움", Some("DeepSeek v4.1 Flash")));
        let a = asked(r#"python "C:\x\critic.py" --task "a" --brief "b""#, "", 0);
        assert_eq!((a.len(), a[0].who, a[0].role), (1, Who::Open, "점검"));
        assert!(asked("cat critic.py", "", 0).is_empty() && asked("opencode models", "", 0).is_empty());
    }

    #[test]
    fn who_decided_and_what() {
        let jev = r#"{"source":"jev","answers":{"need_plan":true,"plan_depth":"high","code_depth":"xhigh","review":"astra"},"tool":null}"#;
        assert_eq!(decision(jev, 5), Some(Mark { at: 5, jev: true, say: "기획 high · 코딩 xhigh".into() }));
        let rules = r#"{"source":"rules","answers":{"need_plan":false,"plan_depth":"high","code_depth":"high","review":"astra"}}"#;
        assert_eq!(decision(rules, 5), Some(Mark { at: 5, jev: false, say: "코딩 high · 검수 Astra".into() }));
        assert_eq!(decision("error: no route", 5), None);
        assert_eq!(decision(&format!("seen: {rules}\n{jev}"), 5).unwrap().say, "기획 high · 코딩 xhigh", "the last answer is the one");
        let r = read(&[bash(t(1, 0), "r", "\"$H\" route --task \"x\" --tool codex --json", "Check the limit", false), back(t(1, 2), "r", rules)]);
        assert_eq!(r.part(ms(2, 0)).marks.len(), 1);
    }

    #[test]
    fn the_rows_say_who_works_now() {
        let r = read(&[
            user(t(0, 0), "x"),
            bash(t(1, 0), "a", "agy --model gemini-4-neon-high -p x", "Plan", false),
            back(t(5, 0), "a", "ok"),
            bash(t(80, 0), "b", "codex exec -m gpt-6.3-astra -c model_reasoning_effort=\\\"xhigh\\\" x", "Review", false),
        ]);
        let p = r.part(ms(83, 30));
        const KST: i64 = 32400;
        let v = seen([&p].into_iter(), ms(83, 30), KST, Span::Recent);
        let row = |v: &View, w: Who| v.rows.iter().find(|r| r.who == w).unwrap().clone();
        let gpt = row(&v, Who::Gpt);
        assert_eq!((gpt.name.as_str(), gpt.say.as_str(), gpt.on), ("GPT-6.3 Astra", "검수 xhigh 3분", true));
        assert_eq!((row(&v, Who::Gemini).say.as_str(), row(&v, Who::Gemini).on), ("기획 high", false));
        assert_eq!((row(&v, Who::Open).name.as_str(), row(&v, Who::Open).say.as_str()), ("OpenCode", ""));
        assert!(!row(&v, Who::Claude).on, "it waits for the review");
        assert_eq!(gpt.bars.last().unwrap().to, 1., "a bar still going touches now");
        for span in [Span::Recent, Span::Day, Span::Split] {
            assert_eq!(seen([&p].into_iter(), ms(83, 0), KST, span), seen([&p].into_iter(), ms(83, 50), KST, span), "nothing to draw again within a minute");
            assert_eq!(seen([].into_iter(), ms(83, 0), KST, span).rows.len(), 4);
        }
        // 90 minutes later: gone there, but still today's.
        let (at, p) = (ms(170, 0), r.part(ms(170, 0)));
        assert!(row(&seen([&p].into_iter(), at, KST, Span::Recent), Who::Gemini).bars.is_empty());
        let day = seen([&p].into_iter(), at, KST, Span::Day);
        assert_eq!((row(&day, Who::Gemini).bars.len(), day.start.as_str()), (1, "14:00"), "from its first work on (5:00 UTC)");
    }

    #[test]
    fn today_and_the_last_15_minutes_wider() {
        // 14:00 to 17:00 here; the last 15 minutes since 16:45. A review over it from 16:40 to 16:50, another at 16:45.
        let run = |from: i64, to: Option<i64>| Run { who: Who::Gpt, from, to, effort: Effort::High, role: "검수", name: None };
        let part = Part { runs: vec![run(ms(0, 0), Some(ms(3, 0))), run(ms(160, 0), Some(ms(170, 0))), run(ms(160, 0), Some(ms(165, 0))), run(ms(176, 0), None)], ..Part::default() };
        let v = seen([&part].into_iter(), ms(179, 30), 32400, Span::Split);
        let bars: Vec<(f32, f32)> = v.rows.iter().find(|r| r.who == Who::Gpt).unwrap().bars.iter().map(|b| (b.from, b.to)).collect();
        assert_eq!(v.start, "14:00");
        assert_eq!(bars.len(), 5, "the one across the cut is two bars: {bars:?}");
        assert_eq!((bars[0].0, bars[1].1, bars[2].0, bars[3].1), (0., LEFT, RIGHT, LEFT));
        assert!((bars[2].1 - (RIGHT + (1. - RIGHT) / 3.)).abs() < 1e-4 && bars[4].1 == 1., "{bars:?}");
        // Just begun: the earlier part is not blown up to fill its room.
        let new = Part { runs: vec![run(ms(178, 0), None)], ..Part::default() };
        let v = seen([&new].into_iter(), ms(179, 30), 32400, Span::Split);
        assert_eq!(v.start, "16:10");
        // One after the other within this very minute: side by side.
        let two = Part { runs: vec![run(ms(179, 0), Some(ms(179, 10))), run(ms(179, 20), Some(ms(179, 28)))], ..Part::default() };
        let v = seen([&two].into_iter(), ms(179, 30), 32400, Span::Split);
        let b = &v.rows.iter().find(|r| r.who == Who::Gpt).unwrap().bars;
        assert!(b[0].to < b[1].from && b[1].to < 1., "{b:?}");
        // The day goes on past midnight, until 5 in the morning.
        let at = |h: i64| ms(0, 0) + h * 60 * MIN_MS;
        assert_eq!(day_start(at(12), 32400), at(-9), "2 at night here: since 5 in the morning before");
        assert_eq!(day_start(at(15), 32400), at(15), "5 in the morning: a new one");
        assert_eq!(day_start(at(15) - 1, 32400), at(-9));
        // What went on over its beginning is drawn from there: the lane is empty before it.
        let over = Part { runs: vec![run(at(15) - 10 * MIN_MS, Some(at(15) + 5 * MIN_MS)), run(at(15) - 5 * MIN_MS, Some(at(15)))], ..Part::default() };
        let v = seen([&over].into_iter(), at(15) + 9 * MIN_MS, 32400, Span::Day);
        let b = &v.rows.iter().find(|r| r.who == Who::Gpt).unwrap().bars;
        assert!(b.len() == 1 && (b[0].from - 80. / 90.).abs() < 0.001, "{b:?}");
        // Ten minutes into it, last night's is gone.
        let night = Part { runs: vec![run(at(15) - 20 * MIN_MS, Some(at(15) - 10 * MIN_MS)), run(at(15) + MIN_MS, Some(at(15) + 2 * MIN_MS))], ..Part::default() };
        for span in [Span::Split, Span::Day] {
            let v = seen([&night].into_iter(), at(15) + 10 * MIN_MS, 32400, span);
            assert_eq!(v.rows.iter().find(|r| r.who == Who::Gpt).unwrap().bars.len(), 1);
        }
    }

    #[test]
    fn at_once_they_stand_above_one_another() {
        let run = |who: Who, from: i64, to: i64| Run { who, from: ms(from, 0), to: Some(ms(to, 0)), effort: Effort::High, role: "", name: None };
        let runs = vec![run(Who::Claude, 0, 60), run(Who::Gemini, 10, 30), run(Who::Gpt, 12, 20), run(Who::Open, 14, 18), run(Who::Gpt, 15, 40), run(Who::Gemini, 35, 38)];
        let v = seen([&Part { runs, ..Part::default() }].into_iter(), ms(60, 0), 32400, Span::Recent);
        let levels = |w: Who| v.rows.iter().find(|r| r.who == w).unwrap().bars.iter().map(|b| b.level).collect::<Vec<_>>();
        assert_eq!((levels(Who::Gemini), levels(Who::Gpt), levels(Who::Open), levels(Who::Claude)), (vec![0, 0], vec![1, 2], vec![2], vec![0]), "three at the most");
    }

    #[test]
    fn a_log_is_read_from_where_the_window_begins() {
        let dir = std::env::temp_dir().join(format!("mine-tracks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("s.jsonl");
        let mut text = String::new();
        // 12 MB of old lines, then the ones of the window.
        for i in 0..120 {
            text += &json!({"type": "api-request-blob", "timestamp": format!("2026-12-28T01:{:02}:00.000Z", i % 60), "x": "y".repeat(100_000)}).to_string();
            text.push('\n');
        }
        for l in [user(t(0, 0), "x"), bash(t(1, 0), "a", "agy --model gemini-4-neon-high -p x", "Plan", false), back(t(5, 0), "a", "ok")] {
            text += &format!("{l}\n");
        }
        std::fs::write(&path, &text).unwrap();
        let mut log = Log::default();
        assert!(log.read(&path, ms(0, 0) - 30 * 60_000, &|| true));
        assert_eq!(of(&log.reader.part(ms(6, 0)), Who::Gemini), [(1, Some(5), "high")]);
        assert!(!log.read(&path, ms(0, 0) - 30 * 60_000, &|| true), "nothing new");
        // A line caught half-written is read once it is whole.
        let l = format!("{}\n", bash(t(7, 0), "b", "codex exec -m gpt-6.3-astra x", "Review", false));
        std::fs::write(&path, format!("{text}{}", &l[..40])).unwrap();
        log.read(&path, ms(0, 0) - 30 * 60_000, &|| true);
        assert!(of(&log.reader.part(ms(8, 0)), Who::Gpt).is_empty());
        std::fs::write(&path, format!("{text}{l}")).unwrap();
        assert!(log.read(&path, ms(0, 0) - 30 * 60_000, &|| true));
        assert_eq!(of(&log.reader.part(ms(8, 0)), Who::Gpt), [(7, None, "")]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// This PC's own logs: `cargo test --release real_logs -- --ignored --nocapture`. Prints names and times only.
    #[test]
    #[ignore]
    fn real_logs() {
        let t0 = Instant::now();
        let root = nook::accounts::home().join(".claude").join("projects").canonicalize().unwrap();
        let now = now_utc();
        let off = crate::resets_model::local_offset();
        let since = day_start(now, off);
        let mut all = Vec::new();
        for (_, id, path) in logs(&[root], SystemTime::now() - Duration::from_millis((now - since) as u64)) {
            let mut l = Log::default();
            let t1 = Instant::now();
            l.read(&path, since, &|| true);
            println!("{} {} MB in {} ms", id.chars().take(6).collect::<String>(), l.len / 1_000_000, t1.elapsed().as_millis());
            all.push(l.reader.part(now));
        }
        println!("{} ms\n{:#?}", t0.elapsed().as_millis(), seen(all.iter(), now, off, Span::Split));
    }
}
