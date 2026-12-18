//! The side chat's two protocols (mine's ui/chat-claude.js and ui/chat-codex.js, after Aynx's side_chat, MIT).
//! Pure: a line from the program goes in, events for the panel and lines to write back come out. The lib's
//! `nook::chat` only carries the lines.
//!
//! Claude Code: `claude -p --input-format stream-json --output-format stream-json --verbose
//! --include-partial-messages --permission-prompt-tool stdio`. `initialize` makes it ready, `system/init` opens a
//! turn, `stream_event` text deltas stream the answer, `control_request can_use_tool` asks permission (allow sends
//! the input back as `updatedInput`; AskUserQuestion is answered through `updatedInput.answers`), `interrupt` stops,
//! `result` ends a turn.
//!
//! Codex: `codex app-server` (JSON-RPC). `initialize` → `initialized` → `thread/start` (the workspace folder, a
//! read-only sandbox, asking on request) makes it ready; `turn/start` sends a message, `item/agentMessage/delta`
//! streams, `item/*/requestApproval` asks (accept / decline), `item/tool/requestUserInput` asks questions (secret
//! ones are refused without showing them), `turn/interrupt` stops, `turn/completed` ends a turn.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opt {
    pub label: String,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    /// What the answer is keyed by (Claude: the question text; Codex: its id).
    pub key: String,
    pub header: String,
    pub question: String,
    pub multi: bool,
    pub options: Vec<Opt>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub id: String,
    pub title: String,
    pub detail: String,
    pub reason: String,
    /// Empty for a permission card.
    pub questions: Vec<Question>,
}

impl Ask {
    pub fn is_question(&self) -> bool {
        !self.questions.is_empty()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndStatus {
    Done,
    Stopped,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ev {
    Ready,
    Turn,
    Delta(String),
    /// A new message begins: the text after it is a bubble of its own (not glued to the one before).
    Break,
    Say(String),
    Tool { id: String, name: String, title: String },
    ToolEnd { id: String, error: bool },
    Ask(Ask),
    AskGone(String),
    End { status: EndStatus, error: String },
    Note(String),
    /// The program cannot go on (it refused to start the conversation): the panel ends it.
    Dead,
}

#[derive(Default, Debug)]
pub struct Step {
    pub events: Vec<Ev>,
    pub out: Vec<String>,
}

/// Whitespace runs as one space, at most `n` characters (the last one an ellipsis).
pub fn clip(s: &str, n: usize) -> String {
    let t = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() > n {
        let mut c: String = t.chars().take(n - 1).collect();
        c.push('…');
        c
    } else {
        t
    }
}

/// A line as JSON. A text cut between the two halves of a UTF-16 pair (a tool's streamed chunks) has lone surrogate
/// escapes, which serde_json refuses: they become U+FFFD and the rest of the line still counts.
fn parse(text: &str) -> Option<Value> {
    match serde_json::from_str::<Value>(text) {
        Ok(v) => Some(v),
        Err(_) if text.contains("\\u") => serde_json::from_str(&mend_surrogates(text)).ok(),
        Err(_) => None,
    }
}

fn mend_surrogates(text: &str) -> String {
    let b = text.as_bytes();
    let hex = |i: usize| -> Option<u32> { text.get(i..i + 4).and_then(|h| u32::from_str_radix(h, 16).ok()) };
    // `\uXXXX` at byte i (a backslash, u, four hex digits).
    let esc = |i: usize| -> Option<u32> { (b.get(i) == Some(&b'\\') && b.get(i + 1) == Some(&b'u')).then(|| hex(i + 2)).flatten() };
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' {
            match esc(i) {
                Some(0xD800..=0xDBFF) => match esc(i + 6) {
                    Some(0xDC00..=0xDFFF) => {
                        out.push_str(&text[i..i + 12]);
                        i += 12;
                    }
                    _ => {
                        out.push_str("\\ufffd");
                        i += 6;
                    }
                },
                Some(0xDC00..=0xDFFF) => {
                    out.push_str("\\ufffd");
                    i += 6;
                }
                _ => {
                    // Any other escape: both characters as they are (an escaped backslash is not an escape's start).
                    let n = text[i + 1..].chars().next().map_or(0, char::len_utf8);
                    out.push_str(&text[i..i + 1 + n]);
                    i += 1 + n;
                }
            }
        } else {
            let n = text[i..].chars().next().map_or(1, char::len_utf8);
            out.push_str(&text[i..i + n]);
            i += n;
        }
    }
    out
}

/// JavaScript's truthiness, for the `a || b || ""` picks the protocols are read with.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// The first truthy of `keys` in `v`, as text.
fn pick(v: &Value, keys: &[&str]) -> String {
    keys.iter().filter_map(|k| v.get(k)).find(|x| truthy(x)).map(text_of).unwrap_or_default()
}

fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

/// A short line for what a tool is about to do: the first of its usual fields (a command, a file, a search…), then
/// the ones Claude Code's other tools use (a skill, a message's summary, a browser action's summary, a prompt…), then
/// a question's text. (Measured on 40 real transcripts: 1183 of 40256 tool calls had no line before.)
pub fn tool_title(input: &Value) -> String {
    const KEYS: [&str; 15] = [
        "command", "file_path", "path", "url", "pattern", "query", "description", "skill", "summary", "action_summary", "reason", "prompt", "cron", "action", "task_id",
    ];
    if !input.is_object() {
        return String::new();
    }
    // The first field with something in it (a blank summary does not hide the action after it).
    let mut s = KEYS.iter().filter_map(|k| input.get(k)).filter(|x| truthy(x)).map(text_of).find(|t| !t.trim().is_empty()).unwrap_or_default();
    if s.is_empty() {
        s = input.get("questions").and_then(Value::as_array).and_then(|q| q.first()).and_then(|q| str_of(q, "question")).unwrap_or("").to_string();
    }
    clip(&s, 160)
}

fn options_of(v: &Value) -> Vec<Opt> {
    v.get("options")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|o| {
                    let label = str_of(o, "label")?;
                    Some(Opt { label: label.to_string(), description: str_of(o, "description").unwrap_or("").to_string() })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Claude's AskUserQuestion input as the card's questions (keyed by the question text, as the answer must be).
fn claude_questions(input: &Value) -> Vec<Question> {
    input
        .get("questions")
        .and_then(Value::as_array)
        .map(|qs| {
            qs.iter()
                .filter_map(|q| {
                    let question = str_of(q, "question")?;
                    Some(Question {
                        key: question.to_string(),
                        header: str_of(q, "header").unwrap_or("").to_string(),
                        question: question.to_string(),
                        multi: q.get("multiSelect").is_some_and(truthy),
                        options: options_of(q),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub struct Claude {
    seq: u64,
    pub(crate) init_id: String,
    ready: bool,
    in_turn: bool,
    /// Messages whose text came as deltas (their full copy in `assistant` is not shown again).
    streamed: HashSet<String>,
    message: Option<String>,
    /// The message begun last had text streamed (for a message without an id).
    message_streamed: bool,
    /// request id → the tool input (sent back when allowed), in the order asked.
    pending: Vec<(String, Value)>,
    session: Option<String>,
    /// A message went and its turn has not begun: a stop then waits for the turn.
    asked: bool,
    stop_wanted: bool,
}

impl Claude {
    pub fn new() -> Self {
        Claude {
            seq: 0,
            init_id: String::new(),
            ready: false,
            in_turn: false,
            streamed: HashSet::new(),
            message: None,
            message_streamed: false,
            pending: Vec::new(),
            session: None,
            asked: false,
            stop_wanted: false,
        }
    }

    fn control(&mut self, request: Value) -> String {
        self.seq += 1;
        json!({ "type": "control_request", "request_id": format!("n{}", self.seq), "request": request }).to_string()
    }

    fn take(&mut self, id: &str) -> Option<Value> {
        let i = self.pending.iter().position(|(k, _)| k == id)?;
        Some(self.pending.remove(i).1)
    }

    pub fn start(&mut self) -> Vec<String> {
        self.init_id = format!("n{}", self.seq + 1);
        vec![self.control(json!({ "subtype": "initialize" }))]
    }

    pub fn line(&mut self, text: &str) -> Step {
        let mut st = Step::default();
        let Some(v) = parse(text) else { return st };
        if !v.is_object() {
            return st;
        }
        // A sub-agent's own conversation is not shown (its tool calls are, through the main one).
        if v.get("parent_tool_use_id").is_some_and(Value::is_string) {
            return st;
        }
        let ev = &mut st.events;
        match str_of(&v, "type").unwrap_or("") {
            "control_response" => {
                let r = v.get("response").cloned().unwrap_or(Value::Null);
                if str_of(&r, "request_id") == Some(self.init_id.as_str()) && !self.ready {
                    if str_of(&r, "subtype") == Some("success") {
                        self.ready = true;
                        ev.push(Ev::Ready);
                    } else {
                        let e = r.get("error").filter(|e| truthy(e)).map(text_of).unwrap_or_else(|| "?".into());
                        ev.push(Ev::Note(format!("준비 실패: {e}")));
                        ev.push(Ev::Dead);
                    }
                }
            }
            "control_request" => {
                let req = v.get("request").cloned().unwrap_or(Value::Null);
                let id = str_of(&v, "request_id").map(str::to_string);
                match id {
                    Some(id) if str_of(&req, "subtype") == Some("can_use_tool") => {
                        let input = req.get("input").cloned().filter(|i| !i.is_null()).unwrap_or_else(|| json!({}));
                        let tool = str_of(&req, "tool_name").unwrap_or("");
                        let ask = if tool == "AskUserQuestion" {
                            Ask { id: id.clone(), title: "질문".into(), detail: String::new(), reason: String::new(), questions: claude_questions(&input) }
                        } else {
                            let name = pick(&req, &["display_name", "tool_name"]);
                            let title = if name.is_empty() { "도구".to_string() } else { name };
                            Ask { id: id.clone(), title, detail: tool_title(&input), reason: String::new(), questions: Vec::new() }
                        };
                        self.pending.retain(|(k, _)| *k != id);
                        self.pending.push((id, input));
                        ev.push(Ev::Ask(ask));
                    }
                    // Something this chat cannot answer: say so at once rather than leave the program waiting.
                    Some(id) => st.out.push(
                        json!({ "type": "control_response", "response": { "subtype": "error", "request_id": id, "error": "not supported here" } })
                            .to_string(),
                    ),
                    None => {}
                }
            }
            "control_cancel_request" => {
                if let Some(id) = str_of(&v, "request_id")
                    && self.take(id).is_some()
                {
                    ev.push(Ev::AskGone(id.to_string()));
                }
            }
            "system" => {
                if str_of(&v, "subtype") == Some("init") {
                    // The id that continues this conversation in a new program (`--resume`).
                    if let Some(s) = str_of(&v, "session_id").filter(|s| !s.is_empty()) {
                        self.session = Some(s.to_string());
                    }
                    if !self.in_turn {
                        self.in_turn = true;
                        ev.push(Ev::Turn);
                        // Stop was pressed before the turn began.
                        if std::mem::take(&mut self.stop_wanted) {
                            let line = self.control(json!({ "subtype": "interrupt" }));
                            st.out.push(line);
                        }
                    }
                }
            }
            "stream_event" => {
                let e = v.get("event").cloned().unwrap_or(Value::Null);
                match str_of(&e, "type") {
                    // A text block after another kind (thinking, a server tool) in the same message: its own bubble.
                    Some("content_block_start") if e.get("content_block").and_then(|b| str_of(b, "type")) == Some("text") => {
                        ev.push(Ev::Break);
                    }
                    Some("message_start") => {
                        self.message = e.get("message").and_then(|m| str_of(m, "id")).filter(|s| !s.is_empty()).map(str::to_string);
                        self.message_streamed = false;
                        ev.push(Ev::Break);
                    }
                    Some("content_block_delta") => {
                        let d = e.get("delta").cloned().unwrap_or(Value::Null);
                        if str_of(&d, "type") == Some("text_delta")
                            && let Some(t) = str_of(&d, "text").filter(|t| !t.is_empty())
                        {
                            match &self.message {
                                Some(m) => {
                                    self.streamed.insert(m.clone());
                                }
                                None => self.message_streamed = true,
                            }
                            ev.push(Ev::Delta(t.to_string()));
                        }
                    }
                    _ => {}
                }
            }
            "assistant" => {
                let m = v.get("message").cloned().unwrap_or(Value::Null);
                let mid = str_of(&m, "id").unwrap_or("");
                // Shown already as it streamed (a message without an id: the one begun last).
                let streamed = if mid.is_empty() { std::mem::take(&mut self.message_streamed) } else { self.streamed.contains(mid) };
                for b in m.get("content").and_then(Value::as_array).into_iter().flatten() {
                    match str_of(b, "type") {
                        Some("text") => {
                            if let Some(t) = str_of(b, "text").filter(|t| !t.is_empty())
                                && !streamed
                            {
                                ev.push(Ev::Say(t.to_string()));
                            }
                        }
                        Some("tool_use") => ev.push(Ev::Tool {
                            id: str_of(b, "id").unwrap_or("").to_string(),
                            name: str_of(b, "name").unwrap_or("").to_string(),
                            title: tool_title(b.get("input").unwrap_or(&Value::Null)),
                        }),
                        _ => {}
                    }
                }
            }
            "user" => {
                let c = v.get("message").and_then(|m| m.get("content")).and_then(Value::as_array);
                for b in c.into_iter().flatten() {
                    if str_of(b, "type") == Some("tool_result") {
                        ev.push(Ev::ToolEnd {
                            id: str_of(b, "tool_use_id").unwrap_or("").to_string(),
                            error: b.get("is_error").is_some_and(truthy),
                        });
                    }
                }
            }
            "result" => {
                self.in_turn = false;
                self.asked = false;
                self.stop_wanted = false;
                self.streamed.clear();
                self.message = None;
                self.message_streamed = false;
                for (id, _) in self.pending.drain(..) {
                    ev.push(Ev::AskGone(id));
                }
                let reason = str_of(&v, "terminal_reason").unwrap_or("");
                if reason.starts_with("aborted") {
                    ev.push(Ev::End { status: EndStatus::Stopped, error: String::new() });
                } else if v.get("is_error").is_some_and(truthy) {
                    let error = match v.get("result") {
                        Some(Value::String(s)) => s.clone(),
                        _ if !reason.is_empty() => reason.to_string(),
                        _ => "오류".into(),
                    };
                    ev.push(Ev::End { status: EndStatus::Error, error });
                } else {
                    ev.push(Ev::End { status: EndStatus::Done, error: String::new() });
                }
            }
            _ => {}
        }
        st
    }

    pub fn user(&mut self, text: &str) -> Vec<String> {
        self.asked = true;
        vec![json!({ "type": "user", "message": { "role": "user", "content": text }, "parent_tool_use_id": null }).to_string()]
    }

    fn reply(id: &str, response: Value) -> String {
        json!({ "type": "control_response", "response": { "subtype": "success", "request_id": id, "response": response } }).to_string()
    }

    /// Allow once or deny a card.
    pub fn decide(&mut self, id: &str, allow: bool) -> Vec<String> {
        let Some(input) = self.take(id) else { return Vec::new() };
        let response = if allow { json!({ "behavior": "allow", "updatedInput": input }) } else { json!({ "behavior": "deny", "message": "The user declined." }) };
        vec![Self::reply(id, response)]
    }

    /// A question card's answers: { "<question>": "<answer>" }.
    pub fn answer(&mut self, id: &str, answers: &[(String, String)]) -> Vec<String> {
        let Some(mut input) = self.take(id) else { return Vec::new() };
        let map: serde_json::Map<String, Value> = answers.iter().map(|(k, a)| (k.clone(), Value::String(a.clone()))).collect();
        if let Value::Object(o) = &mut input {
            o.insert("answers".into(), Value::Object(map));
        } else {
            input = json!({ "answers": map });
        }
        vec![Self::reply(id, json!({ "behavior": "allow", "updatedInput": input }))]
    }

    pub fn stop(&mut self) -> Vec<String> {
        if self.in_turn {
            return vec![self.control(json!({ "subtype": "interrupt" }))];
        }
        // Sent, its turn not begun yet: stopped as soon as it begins.
        self.stop_wanted = self.asked;
        Vec::new()
    }
}

const UNSUPPORTED: i64 = -32601;

fn command_of(p: &Value) -> String {
    match p.get("command") {
        Some(Value::Array(a)) => a.iter().map(text_of).collect::<Vec<_>>().join(" "),
        Some(c) if truthy(c) => text_of(c),
        _ => String::new(),
    }
}

struct Pending {
    key: String,
    raw: Value,
    questions: Option<Vec<Question>>,
}

pub struct Codex {
    cwd: Option<String>,
    resume: Option<String>,
    pub(crate) id: u64,
    ready: bool,
    thread: Option<String>,
    turn: Option<String>,
    /// The message whose text is streaming now.
    live_item: Option<String>,
    /// Request ids sent → what for.
    pub(crate) calls: HashMap<u64, String>,
    /// Server requests waiting, in the order asked.
    pending: Vec<Pending>,
    /// Items whose text came as deltas.
    streamed: HashSet<String>,
    /// fileChange item id → its paths (the approval request itself does not name them).
    files: HashMap<String, Vec<String>>,
    /// A turn was asked for and its id is not known yet: a stop then waits for it.
    turn_pending: bool,
    stop_wanted: bool,
}

impl Codex {
    /// `resume`: a thread to continue (from an earlier program of this chat).
    pub fn new(cwd: Option<String>, resume: Option<String>) -> Self {
        Codex {
            cwd,
            resume,
            id: 0,
            ready: false,
            thread: None,
            turn: None,
            live_item: None,
            calls: HashMap::new(),
            pending: Vec::new(),
            streamed: HashSet::new(),
            files: HashMap::new(),
            turn_pending: false,
            stop_wanted: false,
        }
    }

    fn request(&mut self, method: &str, params: Value, what: &str) -> String {
        self.id += 1;
        self.calls.insert(self.id, what.to_string());
        json!({ "id": self.id, "method": method, "params": params }).to_string()
    }

    pub fn start(&mut self) -> Vec<String> {
        vec![self.request(
            "initialize",
            json!({ "clientInfo": { "name": "mine", "title": "mine", "version": "1" }, "capabilities": { "experimentalApi": false } }),
            "init",
        )]
    }

    pub fn line(&mut self, text: &str) -> Step {
        let mut st = Step::default();
        let Some(v) = parse(text) else { return st };
        if !v.is_object() {
            return st;
        }
        let has_id = v.get("id").is_some_and(|i| !i.is_null());
        match str_of(&v, "method") {
            Some(_) if has_id => self.server_request(&v, &mut st),
            Some(m) => {
                let p = v.get("params").cloned().unwrap_or_else(|| json!({}));
                self.notification(m, &p, &mut st)
            }
            None if has_id => self.response(&v, &mut st),
            None => {}
        }
        st
    }

    fn response(&mut self, v: &Value, st: &mut Step) {
        let what = v.get("id").and_then(Value::as_u64).and_then(|id| self.calls.remove(&id));
        if let Some(e) = v.get("error").filter(|e| truthy(e)) {
            let msg = e.get("message").filter(|m| truthy(m)).map(text_of).unwrap_or_else(|| e.to_string());
            st.events.push(Ev::Note(format!("{} 실패: {}", what.as_deref().unwrap_or("요청"), clip(&msg, 160))));
            match what.as_deref() {
                Some("turn") => {
                    self.turn_pending = false;
                    self.stop_wanted = false;
                    st.events.push(Ev::End { status: EndStatus::Error, error: clip(&e.get("message").map(text_of).unwrap_or_default(), 160) });
                }
                // No conversation to go on with.
                Some("init" | "thread") => st.events.push(Ev::Dead),
                _ => {}
            }
            return;
        }
        let r = v.get("result").cloned().unwrap_or(Value::Null);
        match what.as_deref() {
            Some("init") => {
                st.out.push(json!({ "method": "initialized" }).to_string());
                let mut params = json!({ "cwd": self.cwd, "approvalPolicy": "on-request", "sandbox": "read-only" });
                st.out.push(match self.resume.clone() {
                    Some(t) => {
                        params["threadId"] = Value::String(t);
                        self.request("thread/resume", params, "thread")
                    }
                    None => self.request("thread/start", params, "thread"),
                });
            }
            Some("thread") => {
                self.thread = r.get("thread").and_then(|t| str_of(t, "id")).filter(|s| !s.is_empty()).map(str::to_string);
                if self.thread.is_some() && !self.ready {
                    self.ready = true;
                    st.events.push(Ev::Ready);
                }
            }
            Some("turn") => {
                if let Some(t) = r.get("turn").and_then(|t| str_of(t, "id")).filter(|s| !s.is_empty()) {
                    self.turn = Some(t.to_string());
                    self.stop_if_wanted(&mut st.out);
                }
            }
            _ => {}
        }
    }

    /// Stop was pressed before the turn's id was known: now it is.
    fn stop_if_wanted(&mut self, out: &mut Vec<String>) {
        if self.turn.is_some() && std::mem::take(&mut self.stop_wanted) {
            out.extend(self.stop());
        }
    }

    fn notification(&mut self, method: &str, p: &Value, st: &mut Step) {
        let ev = &mut st.events;
        match method {
            "turn/started" => {
                if let Some(t) = p.get("turn").and_then(|t| str_of(t, "id")).filter(|s| !s.is_empty()) {
                    self.turn = Some(t.to_string());
                }
                ev.push(Ev::Turn);
                self.stop_if_wanted(&mut st.out);
            }
            "item/agentMessage/delta" => {
                if let Some(d) = p.get("delta").filter(|d| truthy(d)) {
                    let id = p.get("itemId").map(text_of).unwrap_or_default();
                    // Another message's text (a note while working, then the answer): a bubble of its own.
                    if self.live_item.as_deref() != Some(id.as_str()) {
                        if self.live_item.is_some() {
                            ev.push(Ev::Break);
                        }
                        self.live_item = Some(id.clone());
                    }
                    self.streamed.insert(id);
                    ev.push(Ev::Delta(text_of(d)));
                }
            }
            "item/started" => {
                let it = p.get("item").cloned().unwrap_or(Value::Null);
                let id = it.get("id").map(text_of).unwrap_or_default();
                match str_of(&it, "type").unwrap_or("") {
                    "commandExecution" => ev.push(Ev::Tool { id, name: "명령".into(), title: clip(&command_of(&it), 160) }),
                    "fileChange" => {
                        let paths: Vec<String> = it
                            .get("changes")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .filter_map(|c| c.get("path").filter(|x| truthy(x)).map(text_of))
                            .collect();
                        let title = clip(&paths.join(", "), 160);
                        self.files.insert(id.clone(), paths);
                        ev.push(Ev::Tool { id, name: "파일".into(), title });
                    }
                    k @ ("mcpToolCall" | "webSearch") => {
                        let name = if k == "webSearch" {
                            "검색".to_string()
                        } else {
                            Some(pick(&it, &["tool"])).filter(|s| !s.is_empty()).unwrap_or_else(|| "도구".into())
                        };
                        ev.push(Ev::Tool { id, name, title: clip(&pick(&it, &["query", "server"]), 160) });
                    }
                    _ => {}
                }
            }
            "item/completed" => {
                let it = p.get("item").cloned().unwrap_or(Value::Null);
                let id = it.get("id").map(text_of).unwrap_or_default();
                match str_of(&it, "type").unwrap_or("") {
                    "agentMessage" => {
                        if let Some(t) = str_of(&it, "text").filter(|t| !t.is_empty())
                            && !self.streamed.contains(&id)
                        {
                            ev.push(Ev::Say(t.to_string()));
                        }
                    }
                    "commandExecution" | "fileChange" | "mcpToolCall" | "webSearch" => {
                        let status = str_of(&it, "status").unwrap_or("");
                        let code = it.get("exitCode").and_then(Value::as_f64);
                        ev.push(Ev::ToolEnd { id, error: status == "failed" || status == "declined" || code.is_some_and(|c| c != 0.0) });
                    }
                    _ => {}
                }
            }
            "serverRequest/resolved" => {
                let raw = p.get("requestId").cloned().unwrap_or(Value::Null);
                let mut i = 0;
                while i < self.pending.len() {
                    if self.pending[i].raw == raw {
                        ev.push(Ev::AskGone(self.pending.remove(i).key));
                    } else {
                        i += 1;
                    }
                }
            }
            "turn/completed" => {
                let t = p.get("turn").cloned().unwrap_or(Value::Null);
                self.turn = None;
                self.turn_pending = false;
                self.stop_wanted = false;
                self.streamed.clear();
                self.live_item = None;
                for q in self.pending.drain(..) {
                    ev.push(Ev::AskGone(q.key));
                }
                match str_of(&t, "status") {
                    Some("interrupted") => ev.push(Ev::End { status: EndStatus::Stopped, error: String::new() }),
                    Some("failed") => {
                        let m = t.get("error").and_then(|e| e.get("message")).filter(|m| truthy(m)).map(text_of).unwrap_or_else(|| "실패".into());
                        ev.push(Ev::End { status: EndStatus::Error, error: clip(&m, 160) });
                    }
                    _ => ev.push(Ev::End { status: EndStatus::Done, error: String::new() }),
                }
            }
            "error" => {
                if let Some(m) = p.get("error").and_then(|e| e.get("message")).filter(|m| truthy(m)) {
                    ev.push(Ev::Note(clip(&text_of(m), 300)));
                }
            }
            _ => {}
        }
    }

    fn server_request(&mut self, v: &Value, st: &mut Step) {
        let p = v.get("params").cloned().unwrap_or_else(|| json!({}));
        let raw = v.get("id").cloned().unwrap_or(Value::Null);
        let key = format!("c{raw}");
        let refuse = |st: &mut Step, why: &str| st.out.push(json!({ "id": raw, "error": { "code": UNSUPPORTED, "message": why } }).to_string());
        let reason = clip(&pick(&p, &["reason"]), 300);
        match str_of(v, "method").unwrap_or("") {
            "item/commandExecution/requestApproval" => {
                self.pending.push(Pending { key: key.clone(), raw: raw.clone(), questions: None });
                st.events.push(Ev::Ask(Ask { id: key, title: "명령 실행".into(), detail: clip(&command_of(&p), 400), reason, questions: Vec::new() }));
            }
            "item/fileChange/requestApproval" => {
                let item = p.get("itemId").map(text_of).unwrap_or_default();
                let detail = clip(&self.files.get(&item).map(|f| f.join(", ")).unwrap_or_default(), 400);
                self.pending.push(Pending { key: key.clone(), raw: raw.clone(), questions: None });
                st.events.push(Ev::Ask(Ask { id: key, title: "파일 바꾸기".into(), detail, reason, questions: Vec::new() }));
            }
            "item/tool/requestUserInput" => {
                let qs = p.get("questions").and_then(Value::as_array).cloned().unwrap_or_default();
                // A secret question (a password …) is never shown or answered here.
                let bad = |q: &Value| q.get("isSecret").is_some_and(truthy) || str_of(q, "id").is_none() || str_of(q, "question").is_none();
                if qs.is_empty() || qs.iter().any(bad) {
                    refuse(st, "answer in the terminal");
                    st.events.push(Ev::Note("이 질문은 터미널에서 답해야 합니다".into()));
                    return;
                }
                let questions: Vec<Question> = qs
                    .iter()
                    .map(|q| Question {
                        key: str_of(q, "id").unwrap_or("").to_string(),
                        header: str_of(q, "header").unwrap_or("").to_string(),
                        question: str_of(q, "question").unwrap_or("").to_string(),
                        multi: false,
                        options: options_of(q),
                    })
                    .collect();
                self.pending.push(Pending { key: key.clone(), raw: raw.clone(), questions: Some(questions.clone()) });
                st.events.push(Ev::Ask(Ask { id: key, title: "질문".into(), detail: String::new(), reason: String::new(), questions }));
            }
            _ => refuse(st, "not supported here"),
        }
    }

    pub fn user(&mut self, text: &str) -> Vec<String> {
        let Some(th) = self.thread.clone() else { return Vec::new() };
        self.turn_pending = true;
        vec![self.request("turn/start", json!({ "threadId": th, "input": [{ "type": "text", "text": text, "text_elements": [] }] }), "turn")]
    }

    fn take(&mut self, id: &str) -> Option<Pending> {
        let i = self.pending.iter().position(|q| q.key == id)?;
        Some(self.pending.remove(i))
    }

    /// Allow once or deny a permission card; a question turned down gets no answers (as Aynx does).
    pub fn decide(&mut self, id: &str, allow: bool) -> Vec<String> {
        match self.pending.iter().find(|q| q.key == id) {
            None => return Vec::new(),
            Some(q) if q.questions.is_some() && allow => return Vec::new(),
            _ => {}
        }
        let q = self.take(id).unwrap();
        if q.questions.is_some() {
            return vec![json!({ "id": q.raw, "result": { "answers": {} } }).to_string()];
        }
        vec![json!({ "id": q.raw, "result": { "decision": if allow { "accept" } else { "decline" } } }).to_string()]
    }

    /// answers: (question id, answer).
    pub fn answer(&mut self, id: &str, answers: &[(String, String)]) -> Vec<String> {
        if !self.pending.iter().any(|q| q.key == id && q.questions.is_some()) {
            return Vec::new();
        }
        let q = self.take(id).unwrap();
        let mut result = serde_json::Map::new();
        for qq in q.questions.iter().flatten() {
            if let Some((_, a)) = answers.iter().find(|(k, _)| *k == qq.key) {
                result.insert(qq.key.clone(), json!({ "answers": [a] }));
            }
        }
        vec![json!({ "id": q.raw, "result": { "answers": result } }).to_string()]
    }

    pub fn stop(&mut self) -> Vec<String> {
        match (self.thread.clone(), self.turn.clone()) {
            (Some(th), Some(tu)) => vec![self.request("turn/interrupt", json!({ "threadId": th, "turnId": tu }), "stop")],
            _ => {
                // Asked for, its id not here yet: stopped when it comes.
                self.stop_wanted = self.turn_pending;
                Vec::new()
            }
        }
    }
}

/// Either protocol, as the panel uses it.
pub enum Proto {
    Claude(Claude),
    Codex(Codex),
}

impl Proto {
    pub fn start(&mut self) -> Vec<String> {
        match self {
            Proto::Claude(c) => c.start(),
            Proto::Codex(c) => c.start(),
        }
    }
    pub fn line(&mut self, text: &str) -> Step {
        match self {
            Proto::Claude(c) => c.line(text),
            Proto::Codex(c) => c.line(text),
        }
    }
    pub fn user(&mut self, text: &str) -> Vec<String> {
        match self {
            Proto::Claude(c) => c.user(text),
            Proto::Codex(c) => c.user(text),
        }
    }
    pub fn decide(&mut self, id: &str, allow: bool) -> Vec<String> {
        match self {
            Proto::Claude(c) => c.decide(id, allow),
            Proto::Codex(c) => c.decide(id, allow),
        }
    }
    pub fn answer(&mut self, id: &str, answers: &[(String, String)]) -> Vec<String> {
        match self {
            Proto::Claude(c) => c.answer(id, answers),
            Proto::Codex(c) => c.answer(id, answers),
        }
    }
    pub fn stop(&mut self) -> Vec<String> {
        match self {
            Proto::Claude(c) => c.stop(),
            Proto::Codex(c) => c.stop(),
        }
    }
    pub fn ready(&self) -> bool {
        match self {
            Proto::Claude(c) => c.ready,
            Proto::Codex(c) => c.ready,
        }
    }
    /// What continues this conversation in a new program.
    pub fn session(&self) -> Option<&str> {
        match self {
            Proto::Claude(c) => c.session.as_deref(),
            Proto::Codex(c) => c.thread.as_deref(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLAUDE: &str = include_str!("../../ui/tests/fixtures/chat/claude-2.1.309.jsonl");
    const CODEX_HELLO: &str = include_str!("../../ui/tests/fixtures/chat/codex-0.163.0-handshake.jsonl");
    const CODEX_TURNS: &str = include_str!("../../ui/tests/fixtures/chat/codex-0.163.0-turns.jsonl");

    /// Every line through `f`; runs of deltas joined, as the panel shows them.
    fn replay(text: &str, mut f: impl FnMut(&str) -> Step) -> (Vec<Ev>, Vec<String>) {
        let mut evs: Vec<Ev> = Vec::new();
        let mut out = Vec::new();
        for l in text.lines().filter(|l| !l.trim().is_empty()) {
            let st = f(l);
            for e in st.events {
                match (evs.last_mut(), e) {
                    (Some(Ev::Delta(a)), Ev::Delta(b)) => a.push_str(&b),
                    (_, e) => evs.push(e),
                }
            }
            out.extend(st.out);
        }
        (evs, out)
    }

    fn parsed(s: &str) -> Value {
        serde_json::from_str(s).unwrap()
    }

    #[test]
    fn claude_ready_streamed_tool_permission_stop() {
        let mut c = Claude::new();
        assert!(c.start()[0].contains(r#""subtype":"initialize""#));
        c.init_id = "r1".into(); // the recording's id for its initialize
        let (evs, _) = replay(CLAUDE, |l| c.line(l));
        assert_eq!(evs[0], Ev::Ready);
        assert_eq!(evs.iter().filter(|e| **e == Ev::Turn).count(), 4);
        let ends: Vec<EndStatus> = evs.iter().filter_map(|e| if let Ev::End { status, .. } = e { Some(*status) } else { None }).collect();
        assert_eq!(ends, [EndStatus::Done, EndStatus::Done, EndStatus::Done, EndStatus::Stopped]);
        let ask = evs.iter().find_map(|e| if let Ev::Ask(a) = e { Some(a) } else { None }).unwrap();
        assert!(!ask.is_question());
        assert_eq!(ask.detail, "https://example.com");
        assert!(evs.iter().any(|e| matches!(e, Ev::Delta(t) if t.contains("PELICAN-42"))));
        assert!(evs.iter().any(|e| matches!(e, Ev::Tool { name, .. } if name == "Read")));
    }

    #[test]
    fn claude_answers_in_its_own_shapes() {
        let mut c = Claude::new();
        c.start();
        let ask = c.line(r#"{"type":"control_request","request_id":"q1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"}}}"#);
        assert!(matches!(&ask.events[0], Ev::Ask(a) if a.detail == "ls"));
        assert_eq!(
            parsed(&c.decide("q1", true)[0]),
            json!({ "type": "control_response", "response": { "subtype": "success", "request_id": "q1", "response": { "behavior": "allow", "updatedInput": { "command": "ls" } } } })
        );
        assert!(c.decide("q1", true).is_empty(), "answered once");
        let input = json!({ "questions": [{ "question": "Which?", "header": "Pick", "options": [{ "label": "A" }, { "label": "B" }] }] });
        let q = c.line(&json!({ "type": "control_request", "request_id": "q2", "request": { "subtype": "can_use_tool", "tool_name": "AskUserQuestion", "input": input } }).to_string());
        let Ev::Ask(a) = &q.events[0] else { panic!() };
        assert!(a.is_question());
        assert_eq!(a.questions[0].options.iter().map(|o| o.label.as_str()).collect::<Vec<_>>(), ["A", "B"]);
        let ans = parsed(&c.answer("q2", &[("Which?".into(), "B".into())])[0]);
        let mut want = input.clone();
        want["answers"] = json!({ "Which?": "B" });
        assert_eq!(ans["response"]["response"], json!({ "behavior": "allow", "updatedInput": want }));
        let deny = c.line(r#"{"type":"control_request","request_id":"q3","request":{"subtype":"can_use_tool","tool_name":"Write","input":{"file_path":"a.txt"}}}"#);
        assert!(matches!(&deny.events[0], Ev::Ask(a) if a.detail == "a.txt"));
        assert_eq!(parsed(&c.decide("q3", false)[0])["response"]["response"]["behavior"], "deny");
        // Something it cannot answer is refused at once.
        let other = c.line(r#"{"type":"control_request","request_id":"x","request":{"subtype":"elicitation"}}"#);
        assert_eq!(parsed(&other.out[0])["response"]["subtype"], "error");
        assert!(c.user("hi")[0].contains(r#""content":"hi""#));
    }

    #[test]
    fn codex_handshake_turns_approvals_stop() {
        let mut c = Codex::new(Some(r"C:\fake\chat".into()), None);
        assert!(c.start()[0].contains(r#""method":"initialize""#));
        c.id = 2; // the recording asked for the model list as request 2
        let (evs, out) = replay(CODEX_HELLO, |l| c.line(l));
        assert_eq!(parsed(&out[0])["method"], "initialized");
        let thread = parsed(&out[1]);
        assert_eq!(thread["method"], "thread/start");
        assert_eq!(thread["params"], json!({ "cwd": r"C:\fake\chat", "approvalPolicy": "on-request", "sandbox": "read-only" }));
        assert_eq!(evs, [Ev::Ready]);
        let t = parsed(&c.user("hello")[0]);
        assert_eq!(t["method"], "turn/start");
        assert_eq!(t["params"]["input"], json!([{ "type": "text", "text": "hello", "text_elements": [] }]));
        for i in 4..30 {
            c.calls.insert(i, "turn".into());
        }
        let (evs, _) = replay(CODEX_TURNS, |l| c.line(l));
        let ends: Vec<EndStatus> = evs.iter().filter_map(|e| if let Ev::End { status, .. } = e { Some(*status) } else { None }).collect();
        assert_eq!(ends, [EndStatus::Done, EndStatus::Done, EndStatus::Done, EndStatus::Done, EndStatus::Stopped]);
        let asks: Vec<&Ask> = evs.iter().filter_map(|e| if let Ev::Ask(a) = e { Some(a) } else { None }).collect();
        assert_eq!(asks.iter().map(|a| a.title.as_str()).collect::<Vec<_>>(), ["명령 실행", "파일 바꾸기"]);
        assert!(asks[1].detail.ends_with("a.txt"));
        assert!(evs.iter().any(|e| matches!(e, Ev::Delta(t) if t.contains("OTTER-19"))));
    }

    #[test]
    fn each_message_is_its_own_bubble_and_shown_once() {
        // Codex: a note while working, then the answer (two items): a break between them; an id given as a number
        // is the same id when the item completes.
        let mut c = Codex::new(Some(r"D:\x".into()), None);
        let lines = [
            r#"{"method":"item/agentMessage/delta","params":{"itemId":"m1","delta":"Checking."}}"#,
            r#"{"method":"item/completed","params":{"item":{"type":"agentMessage","id":"m1","text":"Checking."}}}"#,
            r##"{"method":"item/agentMessage/delta","params":{"itemId":7,"delta":"# Result"}}"##,
            r##"{"method":"item/completed","params":{"item":{"type":"agentMessage","id":7,"text":"# Result"}}}"##,
        ];
        let (evs, _) = replay(&lines.join("\n"), |l| c.line(l));
        assert_eq!(evs, [Ev::Delta("Checking.".into()), Ev::Break, Ev::Delta("# Result".into())]);
        // Claude: a message with no id streamed, then its whole text: once; the next message is a bubble of its own.
        let mut c = Claude::new();
        let lines = [
            r#"{"type":"stream_event","event":{"type":"message_start","message":{}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hi"}}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Hi"}]}}"#,
            r#"{"type":"stream_event","event":{"type":"message_start","message":{"id":"m2"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Bye"}}}"#,
        ];
        let (evs, _) = replay(&lines.join("\n"), |l| c.line(l));
        assert_eq!(evs, [Ev::Break, Ev::Delta("Hi".into()), Ev::Break, Ev::Delta("Bye".into())]);
        // A message without an id that was not streamed, after a streamed one with an id: shown.
        let mut c = Claude::new();
        let lines = [
            r#"{"type":"stream_event","event":{"type":"message_start","message":{"id":"m1"}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hi"}}}"#,
            r#"{"type":"assistant","message":{"id":"m1","content":[{"type":"text","text":"Hi"}]}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Notice"}]}}"#,
        ];
        let (evs, _) = replay(&lines.join("\n"), |l| c.line(l));
        assert_eq!(evs, [Ev::Break, Ev::Delta("Hi".into()), Ev::Say("Notice".into())]);
        // A file change's id as a number: its paths reach the question.
        let mut c = Codex::new(Some(r"D:\x".into()), None);
        c.line(r#"{"method":"item/started","params":{"item":{"type":"fileChange","id":7,"changes":[{"path":"a.txt"}]}}}"#);
        let a = c.line(r#"{"id":1,"method":"item/fileChange/requestApproval","params":{"itemId":7}}"#);
        assert!(matches!(&a.events[..], [Ev::Ask(k)] if k.detail == "a.txt"));
    }

    #[test]
    fn codex_decisions_answers_secret_refused_unseen() {
        let mut c = Codex::new(Some(r"D:\x".into()), None);
        c.thread = Some("th".into());
        let a = c.line(r#"{"id":7,"method":"item/commandExecution/requestApproval","params":{"command":["git","status"],"reason":"why"}}"#);
        let Ev::Ask(ask) = &a.events[0] else { panic!() };
        assert_eq!(ask.detail, "git status");
        assert_eq!(parsed(&c.decide(&ask.id.clone(), false)[0]), json!({ "id": 7, "result": { "decision": "decline" } }));
        let q = c.line(r#"{"id":8,"method":"item/tool/requestUserInput","params":{"questions":[{"id":"k","header":"H","question":"Q?","options":[{"label":"yes"}]}]}}"#);
        let Ev::Ask(ask) = &q.events[0] else { panic!() };
        assert!(ask.is_question());
        assert!(c.decide(&ask.id.clone(), true).is_empty(), "a question is not allowed, only answered or turned down");
        assert_eq!(parsed(&c.answer(&ask.id.clone(), &[("k".into(), "yes".into())])[0]), json!({ "id": 8, "result": { "answers": { "k": { "answers": ["yes"] } } } }));
        let s = c.line(r#"{"id":9,"method":"item/tool/requestUserInput","params":{"questions":[{"id":"p","question":"Password?","isSecret":true}]}}"#);
        assert!(!s.events.iter().any(|e| matches!(e, Ev::Ask(_))));
        assert_eq!(parsed(&s.out[0])["error"]["code"], -32601);
        assert!(!format!("{:?}", s.events).contains("Password"), "the secret question is not shown");
        c.turn = Some("tu".into());
        assert_eq!(parsed(&c.stop()[0])["params"], json!({ "threadId": "th", "turnId": "tu" }));
    }

    #[test]
    fn a_pair_cut_between_lines_keeps_the_rest() {
        let mut c = Claude::new();
        let st = c.line(r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"12\ud83d"}}}"#);
        assert_eq!(st.events, [Ev::Delta("12\u{fffd}".into())]);
        let st = c.line(r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"\ude00 ok \\ud83d"}}}"#);
        assert_eq!(st.events, [Ev::Delta("\u{fffd} ok \\ud83d".into())], "an escaped backslash is text");
        let st = c.line(r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"\ud83d\ude00"}}}"#);
        assert_eq!(st.events, [Ev::Delta("😀".into())]);
    }

    #[test]
    fn a_stop_before_the_turn_waits_for_it() {
        let mut c = Claude::new();
        c.user("hi");
        assert!(c.stop().is_empty());
        let st = c.line(r#"{"type":"system","subtype":"init","session_id":"s"}"#);
        assert!(st.out.iter().any(|l| l.contains(r#""subtype":"interrupt""#)), "interrupted when it began: {:?}", st.out);
        let mut x = Codex::new(None, None);
        x.thread = Some("th".into());
        x.user("hi");
        assert!(x.stop().is_empty());
        let id = x.id;
        let st = x.line(&json!({ "id": id, "result": { "turn": { "id": "tu" } } }).to_string());
        assert!(st.out.iter().any(|l| l.contains("turn/interrupt")), "interrupted when its id came: {:?}", st.out);
        let mut d = Codex::new(None, None);
        d.start();
        let st = d.line(r#"{"id":1,"error":{"message":"no"}}"#);
        assert!(st.events.contains(&Ev::Dead), "a refused start ends it: {:?}", st.events);
    }

    #[test]
    fn clip_counts_characters() {
        assert_eq!(clip("  a \n b  ", 160), "a b");
        assert_eq!(clip("가나다라", 3), "가나…");
    }

    #[test]
    fn tool_titles_cover_the_tools_real_transcripts_use() {
        assert_eq!(tool_title(&json!({"command": "cargo test"})), "cargo test");
        assert_eq!(tool_title(&json!({"skill": "dev-pipeline", "args": "x"})), "dev-pipeline");
        assert_eq!(tool_title(&json!({"to": "astra", "summary": "review please", "message": "long"})), "review please");
        assert_eq!(tool_title(&json!({"action": "left_click", "action_summary": "Click Save", "tabId": 3})), "Click Save");
        assert_eq!(tool_title(&json!({"action": "screenshot", "tabId": 3})), "screenshot");
        assert_eq!(tool_title(&json!({"cron": "23 * * * *", "prompt": "go on", "recurring": true})), "go on");
        assert_eq!(tool_title(&json!({"task_id": "b123"})), "b123");
        assert_eq!(tool_title(&json!({"questions": [{"question": "Which one?", "options": []}]})), "Which one?");
        assert_eq!(tool_title(&json!({"tabId": 3})), "");
        assert_eq!(tool_title(&json!({"action_summary": "   ", "action": "screenshot"})), "screenshot");
        assert_eq!(tool_title(&json!("text")), "");
    }
}
