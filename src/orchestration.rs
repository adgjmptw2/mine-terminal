//! The [orchestration] settings made into what they say: rules Claude Code is handed when it starts in one of mine's
//! tabs (who plans, codes and reviews, with which model and how deep), and the one line in Claude Code's own
//! settings.json that fetches them.
//!
//! Claude Code asks for them itself: a SessionStart hook runs this program with [`ARG`], which prints them and ends
//! (nothing outside mine's tabs, where `MINE_SETTINGS` is not set). The line is put in and taken out only by a click
//! in the settings window; the rest of that file stays as it was written, letter for letter.
//!
//! A tool that is not on this PC is never named to Claude: Claude does its part itself.

use crate::agents::{self, Kind};
use crate::config::{Orchestration, default_model};
use serde::de::{Deserialize, Deserializer, MapAccess, Visitor};
use serde_json::value::RawValue;
use std::path::{Path, PathBuf};

pub const ARG: &str = "--orchestration-rules";
/// A hook of the user's own that does the same (the rules must not come twice).
const OWN_HOOK: &str = "mine-orchestration";

// ---- what is on this PC ------------------------------------------------------------------------------------------

/// How each tool is called from Claude Code's shell; `None`: it is not on this PC.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tools {
    pub codex: Option<String>,
    pub agy: Option<String>,
    pub opencode: Option<String>,
    pub headroom: Option<String>,
    /// OPENCODE_API_KEY is set (its value is not looked at): Headroom asks Jev with it.
    pub jev_key: bool,
}

impl Tools {
    pub fn find() -> Tools {
        let path: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
        // By its name where the shell finds it, else by its place.
        let call = |name: &str, p: PathBuf| {
            if p.parent().is_some_and(|d| path.iter().any(|x| x == d)) { name.to_string() } else { format!("\"{}\"", p.display().to_string().replace('\\', "/")) }
        };
        let agent = |k: Kind, name: &str| agents::locate(k).ok().map(|p| call(name, p));
        Tools {
            codex: agent(Kind::Codex, "codex"),
            agy: agent(Kind::Agy, "agy"),
            opencode: agent(Kind::Opencode, "opencode"),
            headroom: crate::usage::headroom_exe().map(|p| call("headroom", p)),
            jev_key: std::env::var_os("OPENCODE_API_KEY").is_some_and(|k| !k.is_empty()),
        }
    }

    pub fn has(&self, tool: &str) -> bool {
        tool == "claude" || self.call(tool).is_some()
    }

    fn call(&self, tool: &str) -> Option<&str> {
        match tool {
            "codex" => self.codex.as_deref(),
            "agy" => self.agy.as_deref(),
            "opencode" => self.opencode.as_deref(),
            _ => None,
        }
    }

    /// Jev can be asked here.
    pub fn jev(&self) -> bool {
        self.headroom.is_some() && self.jev_key
    }
}

/// The tools as they are called in the settings window and in the rules.
pub fn tool_label(tool: &str) -> &'static str {
    match tool {
        "codex" => "Codex",
        "agy" => "agy",
        "opencode" => "OpenCode",
        _ => "Claude",
    }
}

// ---- who does what -----------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Plan,
    Code,
    Review,
    Review2,
    Critic,
}

/// A part of the work, and who has it here.
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub stage: Stage,
    pub tool: &'static str,
    /// "": the tool's own choice.
    pub model: String,
    /// "": the tool's own.
    pub effort: String,
    /// The tool the settings name, which is not on this PC: Claude stands in for it.
    pub instead_of: Option<&'static str>,
}

fn known_tool(tool: &str) -> Option<&'static str> {
    crate::config::TOOLS.into_iter().find(|t| *t == tool)
}

/// The deepest agy goes is xhigh.
fn fit(tool: &str, effort: &str) -> String {
    if tool == "agy" && effort == "max" { "xhigh".into() } else { effort.into() }
}

/// How deep a model's name says itself ("gemini-4-neon-high", "provider/model#high"): that is what counts then.
pub fn said_by_name(tool: &str, model: &str) -> Option<&'static str> {
    let said = match tool {
        "agy" => model.rsplit_once('-')?.1,
        "opencode" => model.split_once('#')?.1,
        _ => return None,
    };
    // (Something else after the "#" is said too, only not in our words: "".)
    crate::config::EFFORTS.into_iter().find(|e| *e == said && *e != "auto" && !(tool == "agy" && *e == "max")).or((tool == "opencode").then_some(""))
}

/// The settings' parts of the work that are not turned off, with the tools of this PC.
pub fn jobs(o: &Orchestration, t: &Tools) -> Vec<Job> {
    let job = |stage, tool: &str, model: &str, effort: &str| {
        let tool = known_tool(tool)?;
        if t.has(tool) {
            // OpenCode takes a depth only with a model's name.
            let said = said_by_name(tool, model).or((tool == "opencode" && model.is_empty()).then_some(""));
            return Some(Job { stage, tool, model: model.into(), effort: said.map_or_else(|| fit(tool, effort), Into::into), instead_of: None });
        }
        // Not worth a second Claude.
        (stage != Stage::Review2).then(|| Job { stage, tool: "claude", model: default_model("claude").into(), effort: effort.into(), instead_of: Some(tool) })
    };
    let review = o.review_mode != "never";
    [
        (o.plan_mode != "never").then(|| job(Stage::Plan, &o.plan_tool, &o.plan_model, &o.plan_depth)),
        Some(job(Stage::Code, "claude", if o.coder == "auto" { "" } else { &o.coder }, &o.code_effort)),
        review.then(|| job(Stage::Review, &o.review_tool, &o.review_model, &o.review_effort)),
        review.then(|| job(Stage::Review2, &o.review2_tool, &o.review2_model, &o.review2_effort)),
        Some(job(Stage::Critic, &o.critic_tool, &o.critic_model, &o.critic_effort)),
    ]
    .into_iter()
    .flatten()
    .flatten()
    .collect()
}

/// What the user's own hook makes of the settings: only the earlier names, and agy's Neon always plans.
pub fn of_own_hook(o: &Orchestration) -> Orchestration {
    let d = Orchestration::default();
    let (tool, model, effort) = if o.review == "neon" { ("agy", &d.plan_model, &d.review_effort) } else { ("codex", &o.astra_model, &o.astra_effort) };
    let second = if o.review == "astra+neon" { "agy" } else { "none" };
    Orchestration {
        plan_tool: d.plan_tool.clone(),
        plan_model: d.plan_model.clone(),
        coder: if o.coder == "opus" { o.coder.clone() } else { "auto".into() },
        review_mode: if o.review == "auto" { "auto".into() } else { "always".into() },
        review_tool: tool.into(),
        review_model: model.clone(),
        review_effort: effort.clone(),
        review2_tool: second.into(),
        review2_model: default_model(second).into(),
        review2_effort: d.review_effort.clone(),
        critic_tool: "none".into(),
        use_jev: true,
        ..o.clone()
    }
}

/// Jev decides something here: it is wanted, it can be asked, and something is left to it.
pub fn asks_jev(o: &Orchestration, t: &Tools) -> bool {
    let auto = |s: &str| s == "auto";
    o.use_jev && t.jev() && (auto(&o.plan_mode) || o.review_mode == "auto" || jobs(o, t).iter().any(|j| auto(&j.effort)))
}

/// The settings with every part given to a tool of this PC (as they are where nothing is missing).
pub fn fitted(o: &Orchestration, t: &Tools) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    let first = |not: &str| ["codex", "agy", "opencode"].into_iter().find(|x| *x != not && t.has(x)).unwrap_or("claude");
    let mut set = |tool_key, model_key, tool: &str| out.extend([(tool_key, tool.to_string()), (model_key, default_model(tool).to_string())]);
    let plan = if t.has(&o.plan_tool) { o.plan_tool.clone() } else { first(&o.review_tool).to_string() };
    if plan != o.plan_tool {
        set("plan_tool", "plan_model", &plan);
    }
    if !t.has(&o.review_tool) {
        // Someone else than the planner, where there is another.
        set("review_tool", "review_model", first(&plan));
    }
    for (tool, tool_key, model_key) in [(&o.review2_tool, "review2_tool", "review2_model"), (&o.critic_tool, "critic_tool", "critic_model")] {
        if tool != "none" && !t.has(tool) {
            out.extend([(tool_key, "none".to_string()), (model_key, String::new())]);
        }
    }
    out
}

// ---- the rules ---------------------------------------------------------------------------------------------------

/// How a job is handed to its tool: a command with the request in a file, or a helper agent of Claude's own.
fn handing(j: &Job, t: &Tools, effort: &str) -> String {
    let Some(exe) = t.call(j.tool) else {
        let model = if j.model.is_empty() { String::new() } else { format!("model은 {}, ", j.model) };
        return format!("Agent 도구로 새 서브에이전트에게 맡긴다({model}effort는 {effort}). 파일은 고치지 말고 답만 하라고 적는다.");
    };
    let model = &j.model;
    let command = match j.tool {
        "codex" => {
            let m = if model.is_empty() { String::new() } else { format!(" -m {model}") };
            format!("{exe} exec --skip-git-repo-check --sandbox read-only -c approval_policy=\"never\"{m} -c model_reasoning_effort={effort} -o \"<답 파일>\" - < \"<요청 파일>\"")
        }
        "agy" => {
            let said = said_by_name("agy", model).is_some();
            let m = if model.is_empty() { String::new() } else { format!(" --model {model}") };
            let e = if said { String::new() } else { format!(" --effort {effort}") };
            format!("{exe}{m}{e} --sandbox --print-timeout 9m -p \"$(cat \"<요청 파일>\")\" </dev/null")
        }
        _ => {
            let m = if model.is_empty() {
                String::new()
            } else if model.contains('#') || effort.is_empty() {
                format!(" -m \"{model}\"")
            } else {
                format!(" -m \"{model}#{effort}\"")
            };
            format!("{exe} run --agent plan{m} \"$(cat \"<요청 파일>\")\" </dev/null")
        }
    };
    let note = if j.tool == "opencode" && !model.is_empty() && !model.contains('#') { " 모델이 #추론을 모른다고 하면 #부터 빼고 다시 부른다." } else { "" };
    format!("Bash로 부른다(제한 시간 10분): {command}{note}")
}

/// What Claude Code is told when it starts in one of mine's tabs. Kept well under the 10,000 letters a hook may add.
pub fn rules(o: &Orchestration, t: &Tools) -> String {
    let jobs = jobs(o, t);
    let of = |s: Stage| jobs.iter().find(|j| j.stage == s);
    let jev = asks_jev(o, t);
    let unsure = o.jev_unsure.as_str();
    // How deep, where the settings leave it open; `answer`: Jev's name for it.
    let effort = |j: &Job, answer: &str| match j.effort.as_str() {
        "auto" if jev => (format!("<{answer}>"), format!(" <{answer}>는 위 판단의 {answer} 값이다.")),
        "auto" => ("<추론>".to_string(), format!(" <추론>은 일의 크기를 보고 low, medium, high 가운데 고르고, 크거나 위험한 일이면 {}로 한다.", fit(j.tool, unsure))),
        e => (e.to_string(), String::new()),
    };
    let hand = |j: &Job, answer: &str| {
        let (e, why) = effort(j, answer);
        let who = match j.instead_of {
            Some(tool) => format!("설정에는 {}가 맡게 되어 있지만 이 PC에 없어 Claude가 대신한다(보고에 적는다). ", tool_label(tool)),
            None => String::new(),
        };
        format!("{who}{}{why}", handing(j, t, &e))
    };
    let mut out = String::from(
        "[mine 오케스트레이션] 이 세션은 mine 터미널에서 시작됐고, 사용자가 mine 설정에서 아래처럼 일을 나누기로 골랐다. 코드를 만들거나 고치는 작업에 따른다. 질문에 답하거나 조회만 하는 일에는 쓰지 않는다. 사용자가 이 대화에서 다르게 말하면 그 말을 따른다.\n",
    );
    // Someone but Claude has a part of it (the light model for small changes, too).
    let outside = jobs.iter().any(|j| j.tool != "claude") || o.review_mode == "auto" && o.allow_carbon && t.has("agy");
    if let Some(h) = t.headroom.as_deref().filter(|_| jev || outside) {
        let ask = if jev { " --use-jev" } else { "" };
        out += &format!(
            "- 맡기기 전에: {h} route --task \"<할 일을 한두 문장으로>\" --tool <맡길 도구: codex, agy, opencode, claude> --json{ask} --max-weekly {} --max-weekly-codex {} --max-five-hour {} 를 실행한다(종료 코드 3은 오류가 아니다). tool.over가 true면 그 도구는 한도를 넘은 것이다. 명령이 실패하면 한도를 모르는 채로 맡기고 보고에 적는다.",
            o.max_weekly, o.max_weekly_codex, o.max_five_hour
        );
        if jev {
            let less = if unsure == "max" && jobs.iter().any(|j| j.tool == "agy" && j.effort == "auto") { "(agy는 xhigh까지)" } else { "" };
            out += &format!(" why에 'jev 채택'이 있으면 거기에 적힌 항목은 answers의 값(need_plan, plan_depth, code_depth, review)을 쓴다. 없는 항목은 Jev가 정하지 못한 것이니 추론은 {unsure}로 하고{less} 나머지는 직접 판단한다. --task의 글은 Jev에게 보내지므로 비밀번호, 키, 개인정보를 적지 않는다.");
        }
        out.push('\n');
    }
    match of(Stage::Plan) {
        Some(j) => {
            let when = match o.plan_mode.as_str() {
                "always" => "코드를 고치는 작업은 언제나 먼저 기획한다.",
                _ if jev => "문구나 숫자 바꾸기 같은 작은 수정이 아니고 위 판단의 need_plan이 true면(판단이 없으면 직접 보고) 코딩 전에 먼저 기획한다.",
                _ => "문구나 숫자 바꾸기, 원인이 분명한 한 곳 고치기 같은 작은 수정이 아니면 코딩 전에 먼저 기획한다.",
            };
            out += &format!("- 기획: {when} {} 요청에는 사용자가 한 말, 지금 상태, 지킬 것을 적고 할 일의 순서, 바꿀 곳, 위험한 점, 확인 방법을 묻는다. 받은 계획은 실제 코드와 맞는지 확인하고 쓴다.\n", hand(j, "plan_depth"));
        }
        None => out += "- 기획: 따로 하지 않고 바로 코딩한다.\n",
    }
    if let Some(j) = of(Stage::Code) {
        let who = match j.model.as_str() {
            "" => "작은 일은 서브에이전트(model: sonnet)에게 맡겨도 되고, 큰 일은 이 세션이 직접 한다.".to_string(),
            m => format!("{m}가 한다. 이 세션의 모델이 {m}가 아니면 Agent 도구로 넘긴다(model: {m})."),
        };
        let (e, why) = effort(j, "code_depth");
        out += &format!("- 코딩: {who} 서브에이전트로 넘길 때 effort는 {e}로 한다.{why}\n");
    }
    match of(Stage::Review) {
        Some(j) => {
            let when = match o.review_mode.as_str() {
                "auto" if jev => "위 판단의 review가 claude면 맡기지 않고 직접 확인하고 끝낸다. 그 밖에는 의미 있는 변경이면",
                "auto" => "의미 있는 변경이면",
                _ => "코드를 바꿨으면",
            };
            out += &format!("- 검수: {when} 끝내기 전에 맡긴다. {} 요청에는 무엇을 왜 바꿨는지와 git diff, 확인할 점을 적는다.", hand(j, "code_depth"));
            if o.review_mode == "auto" && o.allow_carbon {
                let (tool, model) = if t.has("agy") { ("agy", "gemini-4-carbon") } else { ("claude", "haiku") };
                let light = Job { stage: Stage::Review, tool, model: model.into(), effort: "medium".into(), instead_of: None };
                out += &format!(" 사소한 변경은 가벼운 모델에 맡겨도 된다: {}", handing(&light, t, "medium"));
            }
            if let Some(two) = of(Stage::Review2) {
                let also = if o.review_mode == "auto" && jev { "review 값에 둘이 적혀 있으면 " } else { "" };
                out += &format!(" {also}두 번째 검수도 따로 맡겨 지적을 합친다. {}", hand(two, "code_depth"));
            }
            out += &format!(" 실제 문제만 고치고 다시 검수한다. 고치기는 최대 {}번이고, 그래도 남는 문제는 그대로 보고한다.\n", o.max_fix_rounds);
        }
        None => out += "- 검수: 다른 AI에게 맡기지 않는다. 직접 확인하고 끝낸다.\n",
    }
    if let Some(j) = of(Stage::Critic) {
        out += &format!("- 사용자 눈으로 점검: 화면, 쓰는 순서, 속도처럼 쓰는 사람이 느끼는 것이 바뀌었으면 검수 뒤에 맡긴다. {} 요청에는 무엇이 어떻게 달라졌는지 쓰는 사람의 말로 적고(코드는 넣지 않는다), 까다로운 사용자로서 불만을 심각한 것부터 말해 달라고 한다. 나온 지적은 고치지 말고 보고에 옮겨 사용자가 고르게 한다.\n", hand(j, "code_depth"));
    }
    out += "- 맡길 때 명령이나 서브에이전트의 설명(description)에 기획, 검수, 점검 가운데 무엇인지 적는다(mine이 누가 일하는지 보일 때 쓴다).\n";
    if outside {
        out += "- 한도를 넘었거나 부르지 못했으면: ";
        out += &match o.over_limit.as_str() {
            "ask" => "멈추고 사용자에게 어떻게 할지 묻는다.".to_string(),
            "claude" => "Agent 도구의 서브에이전트가 대신한다.".to_string(),
            _ => {
                // Each tool the jobs use, and the next one for it.
                let mut used: Vec<&str> = jobs.iter().map(|j| j.tool).filter(|t| *t != "claude").collect();
                used.sort_unstable();
                used.dedup();
                let next = |tool: &str| {
                    let other = ["agy", "codex", "opencode"].into_iter().find(|x| *x != tool && t.has(x))?;
                    let j = jobs.iter().find(|j| j.tool == other).cloned().unwrap_or(Job { stage: Stage::Review, tool: other, model: default_model(other).into(), effort: unsure.into(), instead_of: None });
                    let e = fit(other, if j.effort == "auto" { unsure } else { &j.effort });
                    Some(format!("{} 대신 {}({})", tool_label(tool), tool_label(other), handing(&j, t, &e)))
                };
                let others: Vec<String> = used.iter().filter_map(|u| next(u)).collect();
                if others.is_empty() { "Agent 도구의 서브에이전트가 대신한다.".to_string() } else { format!("{}. 그것도 안 되면 Agent 도구의 서브에이전트가 대신한다.", others.join(", ")) }
            }
        };
        out += " 누가 왜 대신했는지 보고에 적는다.\n- 요청 파일: 임시 폴더에 UTF-8로, 2만 자 안으로 쓴다. 비밀번호, 키, 개인정보는 넣지 않고, 파일은 고치지 말고 답만 하라고 적는다. 답이 비었거나 종료 코드가 0이 아니면 실패로 본다.\n";
    }
    out += "- 보고: 끝나면 단계마다 누가 했는지와 검수에서 나온 것을 짧게 알린다.";
    out
}

/// What the hook prints: the rules for the tab it runs in, or nothing (outside mine's tabs, settings that cannot be
/// read, or a hook of the user's own that gives them already).
pub fn hook_output() -> Option<String> {
    let file = std::env::var_os("MINE_SETTINGS").map(PathBuf::from)?;
    let text = std::fs::read_to_string(&file).ok()?;
    let dir = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|d| !d.is_empty()).map(PathBuf::from).unwrap_or_else(|| crate::accounts::Vendor::Claude.default_dir());
    if link(&dir, Path::new("")) == Link::Own {
        return None;
    }
    let o = crate::config::parse(&text, None).config.orchestration;
    let out = serde_json::json!({ "hookSpecificOutput": { "hookEventName": "SessionStart", "additionalContext": rules(&o, &Tools::find()) } });
    Some(out.to_string())
}

// ---- the line in Claude Code's settings.json ---------------------------------------------------------------------

/// How Claude Code in the config folder gets the rules.
#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    /// It does not.
    No,
    Yes,
    /// From a mine that is not (or no longer) at this place.
    Moved,
    /// A hook of the user's own does it.
    Own,
    /// Its settings.json cannot be read: it is left alone.
    Broken,
}

/// A JSON object's members as they are written, in their order.
struct Members<'a>(Vec<(String, &'a RawValue)>);

impl<'de: 'a, 'a> Deserialize<'de> for Members<'a> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Vec<(String, &'de RawValue)>;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut m: A) -> Result<Self::Value, A::Error> {
                let mut out = Vec::new();
                while let Some(e) = m.next_entry::<String, &'de RawValue>()? {
                    out.push(e);
                }
                Ok(out)
            }
        }
        d.deserialize_map(V).map(Members)
    }
}

/// settings.json taken apart down to SessionStart's entries; each part is the file's own text.
#[derive(Default)]
struct Parts<'a> {
    top: Vec<(String, &'a RawValue)>,
    hooks: Vec<(String, &'a RawValue)>,
    start: Vec<&'a RawValue>,
}

fn parts(text: &str) -> Option<Parts<'_>> {
    if text.trim().is_empty() {
        return Some(Parts::default());
    }
    let top = serde_json::from_str::<Members>(text).ok()?.0;
    let one = |m: &[(String, &'_ RawValue)], k: &str| m.iter().filter(|x| x.0 == k).count() <= 1;
    let hooks = match top.iter().find(|m| m.0 == "hooks") {
        Some((_, v)) => serde_json::from_str::<Members>(v.get()).ok()?.0,
        None => Vec::new(),
    };
    let start = match hooks.iter().find(|m| m.0 == "SessionStart") {
        Some((_, v)) => serde_json::from_str::<Vec<&RawValue>>(v.get()).ok()?,
        None => Vec::new(),
    };
    // Written twice, only one of them counts, and which one is not for us to say.
    (one(&top, "hooks") && one(&hooks, "SessionStart")).then_some(Parts { top, hooks, start })
}

/// The commands of a SessionStart entry: the program, and all of it with its arguments.
fn commands(entry: &RawValue) -> Vec<(String, String)> {
    let v: serde_json::Value = serde_json::from_str(entry.get()).unwrap_or_default();
    let list = v.get("hooks").and_then(|h| h.as_array()).cloned().unwrap_or_default();
    list.iter()
        .map(|h| {
            let program = h.get("command").and_then(|c| c.as_str()).unwrap_or("").to_string();
            let args = h.get("args").and_then(|a| a.as_array()).into_iter().flatten().filter_map(|a| a.as_str());
            let all = std::iter::once(program.as_str()).chain(args).collect::<Vec<_>>().join(" ");
            (program, all)
        })
        .collect()
}

fn is_ours(entry: &RawValue) -> bool {
    let c = commands(entry);
    // (Alone in its entry, as it is put in: one that someone wrote others beside is theirs to change.)
    c.len() == 1 && c[0].1.ends_with(ARG)
}

fn is_own(entry: &RawValue) -> bool {
    commands(entry).iter().any(|c| names_own(&c.1))
}

/// (Windows does not tell letters' cases apart in a file's name.)
fn names_own(text: &str) -> bool {
    text.to_ascii_lowercase().contains(OWN_HOOK)
}

fn settings_file(dir: &Path) -> PathBuf {
    let p = dir.join("settings.json");
    // Kept elsewhere and linked here: the file itself is written, not the link replaced.
    std::fs::canonicalize(&p).unwrap_or(p)
}

/// The file's text ("" when there is none).
fn read(file: &Path) -> Result<String, String> {
    match std::fs::read_to_string(file) {
        Ok(t) => Ok(t.trim_start_matches('\u{feff}').to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("Claude Code 설정(settings.json)을 읽지 못했습니다: {e}")),
    }
}

fn spelled(exe: &Path) -> String {
    exe.display().to_string().replace('\\', "/")
}

/// How Claude Code with the config folder `dir` gets the rules, for a mine at `exe`.
pub fn link(dir: &Path, exe: &Path) -> Link {
    let Ok(text) = read(&settings_file(dir)) else { return Link::Broken };
    let Some(p) = parts(&text) else { return Link::Broken };
    if p.start.iter().any(|e| is_own(e)) {
        return Link::Own;
    }
    let exe = spelled(exe);
    let ours: Vec<String> = p.start.iter().filter(|e| is_ours(e)).flat_map(|e| commands(e)).map(|c| c.0).collect();
    match ours.as_slice() {
        [] => Link::No,
        [one] if one.eq_ignore_ascii_case(&exe) => Link::Yes,
        _ => Link::Moved,
    }
}

/// Puts the line in (`exe`) or takes it out (`None`), one of an earlier place replaced. `own`: the user's own hook
/// goes too (it is replaced: its script stays where it is). The file as it was is kept beside it.
pub fn set_link(dir: &Path, exe: Option<&Path>, own: bool) -> Result<(), String> {
    if exe.is_some_and(|e| !e.is_absolute()) {
        return Err("mine의 위치를 알 수 없어 연결하지 않았습니다".into());
    }
    let file = settings_file(dir);
    let text = read(&file)?;
    let p = parts(&text).ok_or("Claude Code 설정(settings.json)의 모양이 예상과 달라 손대지 않았습니다")?;
    if exe.is_some() && !own && p.start.iter().any(|e| is_own(e)) {
        return Err("직접 만든 훅이 이미 있어 연결하지 않았습니다. 설정 창을 다시 열어 주세요".into());
    }
    let mut start: Vec<String> = Vec::new();
    for e in &p.start {
        if is_ours(e) {
            continue;
        }
        if own && is_own(e) {
            // The others in its entry stay.
            let mut v: serde_json::Value = serde_json::from_str(e.get()).map_err(|e| e.to_string())?;
            let list = v.get_mut("hooks").and_then(|h| h.as_array_mut()).ok_or("hooks")?;
            list.retain(|h| !names_own(&h.to_string()));
            if !list.is_empty() {
                start.push(serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?.replace('\n', "\n      "));
            }
            continue;
        }
        start.push(e.get().to_string());
    }
    if let Some(exe) = exe {
        let line = serde_json::json!({ "hooks": [{ "type": "command", "command": spelled(exe), "args": [ARG], "timeout": 20 }] });
        start.push(serde_json::to_string_pretty(&line).map_err(|e| e.to_string())?.replace('\n', "\n      "));
    }
    // Each level as Claude Code writes it, two spaces deeper than the one around it; what is inside stays as it was.
    let object = |m: Vec<(String, String)>, deep: &str| {
        let lines: Vec<String> = m.iter().map(|(k, v)| format!("{deep}  {}: {v}", serde_json::Value::from(k.as_str()))).collect();
        format!("{{\n{}\n{deep}}}", lines.join(",\n"))
    };
    let with = |m: &[(String, &RawValue)], k: &str, v: Option<String>| {
        let mut out: Vec<(String, String)> = m.iter().filter(|x| x.0 != k || v.is_some()).map(|(n, old)| (n.clone(), if n == k { v.clone().unwrap_or_default() } else { old.get().to_string() })).collect();
        if let Some(v) = v.filter(|_| !m.iter().any(|x| x.0 == k)) {
            out.push((k.to_string(), v));
        }
        out
    };
    let start = (!start.is_empty()).then(|| format!("[\n      {}\n    ]", start.join(",\n      ")));
    let hooks = with(&p.hooks, "SessionStart", start);
    let top = with(&p.top, "hooks", (!hooks.is_empty()).then(|| object(hooks, "  ")));
    let mut new = if top.is_empty() { "{}".to_string() } else { object(top, "") };
    new.push('\n');
    if text.contains("\r\n") {
        new = new.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    // Read back before it is written: nothing but the line may be another.
    let same = parts(&new).is_some_and(|n| {
        let rest = |p: &Parts| -> Vec<(String, serde_json::Value)> { p.top.iter().filter(|m| m.0 != "hooks").chain(p.hooks.iter().filter(|m| m.0 != "SessionStart")).map(|(k, v)| (k.clone(), serde_json::from_str(v.get()).unwrap_or_default())).collect() };
        rest(&n) == rest(&p)
    });
    if !same {
        return Err("Claude Code 설정(settings.json)을 안전하게 고칠 수 없어 손대지 않았습니다".into());
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    if !text.is_empty() {
        std::fs::write(file.with_file_name("settings.json.before-mine"), &text).map_err(|e| format!("고치기 전 사본을 남기지 못해 손대지 않았습니다: {e}"))?;
    }
    crate::accounts::share::write_atomic(&file, new.as_bytes()).map_err(|e| format!("Claude Code 설정(settings.json)에 쓰지 못했습니다: {e}"))
}

// ---- the models there are ----------------------------------------------------------------------------------------

/// The models `tool` can be asked for, as this PC's tool lists them (it may be asked: some seconds; not for the
/// window's thread). Empty: not known.
pub fn models(tool: &str) -> Vec<String> {
    match tool {
        "codex" => {
            let dir = std::env::var_os("CODEX_HOME").filter(|d| !d.is_empty()).map(PathBuf::from).unwrap_or_else(|| crate::accounts::Vendor::Codex.default_dir());
            codex_models(&std::fs::read_to_string(dir.join("models_cache.json")).unwrap_or_default())
        }
        "agy" => ask(Kind::Agy).map(|t| agy_models(&t)).unwrap_or_default(),
        "opencode" => ask(Kind::Opencode).map(|t| opencode_models(&t)).unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn codex_models(text: &str) -> Vec<String> {
    let v: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
    let list = v.get("models").and_then(|m| m.as_array()).cloned().unwrap_or_default();
    let shown = list.iter().filter(|m| m.get("visibility").and_then(|v| v.as_str()) != Some("hide"));
    only_ok("codex", shown.filter_map(|m| m.get("slug").and_then(|s| s.as_str())))
}

/// "gemini-4-neon-high\tGemini Neon (High)": the names without how deep (that is chosen beside them).
fn agy_models(text: &str) -> Vec<String> {
    let names = text.lines().filter(|l| l.contains('\t')).filter_map(|l| l.split('\t').next()).map(|n| {
        let n = n.trim();
        ["-low", "-medium", "-high", "-xhigh"].iter().find_map(|e| n.strip_suffix(e)).unwrap_or(n)
    });
    only_ok("agy", names)
}

fn opencode_models(text: &str) -> Vec<String> {
    only_ok("opencode", text.lines().map(str::trim).filter(|l| l.contains('/')))
}

fn only_ok<'a>(tool: &str, names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for n in names.filter(|n| !n.is_empty() && crate::config::model_ok(tool, n)) {
        if !out.iter().any(|o| o == n) {
            out.push(n.to_string());
        }
    }
    out
}

/// `<tool> models`, run hidden, 15 s at most.
fn ask(kind: Kind) -> Option<String> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut child = Command::new(agents::locate(kind).ok()?)
        .arg("models")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut s = Vec::new();
        let _ = std::io::Read::read_to_end(&mut out, &mut s);
        let _ = tx.send(String::from_utf8_lossy(&s).into_owned());
    });
    let said = rx.recv_timeout(std::time::Duration::from_secs(15)).ok();
    let _ = child.kill();
    let _ = child.wait();
    said
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Tools {
        let s = |x: &str| Some(x.to_string());
        Tools { codex: s("codex"), agy: s("agy"), opencode: s("\"C:/a b/opencode.exe\""), headroom: s("headroom"), jev_key: true }
    }

    #[test]
    fn the_rules_say_what_was_chosen() {
        let o = Orchestration::default();
        let r = rules(&o, &all());
        for part in ["agy --model gemini-4-neon --effort <plan_depth>", "codex exec", "-m gpt-6.3-astra -c model_reasoning_effort=high", "--use-jev --max-weekly 70 --max-weekly-codex 90 --max-five-hour 85", "최대 2번"] {
            assert!(r.contains(part), "{part} not in:\n{r}");
        }
        assert!(!r.contains("사용자 눈으로") && !r.contains("두 번째 검수"), "{r}");
        // Another tool, model, depth and limit for each.
        let o = Orchestration {
            plan_tool: "opencode".into(),
            plan_model: "x/kimi-k3".into(),
            plan_depth: "low".into(),
            coder: "sonnet".into(),
            code_effort: "max".into(),
            review_tool: "claude".into(),
            review_model: "haiku".into(),
            review_effort: "medium".into(),
            critic_tool: "agy".into(),
            critic_model: "gemini-helium".into(),
            critic_effort: "max".into(),
            max_weekly: 55,
            over_limit: "ask".into(),
            max_fix_rounds: 3,
            ..o
        };
        let r = rules(&o, &all());
        for part in ["run --agent plan -m \"x/kimi-k3#low\"", "model: sonnet", "effort는 max", "model은 haiku, effort는 medium", "--model gemini-helium --effort xhigh", "--max-weekly 55", "멈추고 사용자에게", "최대 3번"] {
            assert!(r.contains(part), "{part} not in:\n{r}");
        }
        assert!(!r.contains("codex exec") && !r.contains("gpt-"), "a tool that was not chosen is named:\n{r}");
        // Off is off.
        let r = rules(&Orchestration { plan_mode: "never".into(), review_mode: "never".into(), ..Orchestration::default() }, &all());
        assert!(r.contains("바로 코딩한다") && r.contains("다른 AI에게 맡기지 않는다") && !r.contains("codex exec") && !r.contains("agy --"), "{r}");
    }

    #[test]
    fn jev_and_missing_tools() {
        let o = Orchestration::default();
        // Not wanted, no key, no Headroom: not asked, and how deep is still said.
        for (o, t) in [(Orchestration { use_jev: false, ..o.clone() }, all()), (o.clone(), Tools { jev_key: false, ..all() }), (o.clone(), Tools { headroom: None, ..all() })] {
            let r = rules(&o, &t);
            assert!(!asks_jev(&o, &t) && !r.contains("--use-jev") && !r.contains("Jev") && r.contains("--effort <추론>"), "{r}");
            assert_eq!(r.contains("headroom route"), t.headroom.is_some());
        }
        // Nothing is left to it.
        let set = Orchestration { plan_mode: "always".into(), plan_depth: "high".into(), code_effort: "high".into(), ..o.clone() };
        assert!(!asks_jev(&set, &all()));
        // Claude alone: every part is Claude's, and no other tool is named as something to run.
        let r = rules(&o, &Tools::default());
        assert!(["headroom", "codex exec", "agy --", "opencode", "요청 파일"].iter().all(|w| !r.contains(w)), "{r}");
        assert_eq!(r.matches("이 PC에 없어 Claude가 대신한다").count(), 2, "{r}");
        assert_eq!(jobs(&o, &Tools::default()).iter().map(|j| (j.stage, j.tool)).collect::<Vec<_>>(), [(Stage::Plan, "claude"), (Stage::Code, "claude"), (Stage::Review, "claude")]);
        // Fitted to what there is: only what is missing changes.
        assert!(fitted(&o, &all()).is_empty());
        let only = |t: Tools| fitted(&o, &t).into_iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(" ");
        assert_eq!(only(Tools::default()), "plan_tool=claude plan_model=opus review_tool=claude review_model=opus");
        assert_eq!(only(Tools { codex: Some("codex".into()), ..Tools::default() }), "plan_tool=claude plan_model=opus");
        assert_eq!(only(Tools { agy: Some("agy".into()), ..Tools::default() }), "review_tool=claude review_model=opus");
    }

    #[test]
    fn how_deep_is_said_once_and_in_the_tools_own_words() {
        // The model's name says it: no option beside it, nothing left to Jev, and the sidebar has it too.
        let named = Orchestration { plan_mode: "always".into(), plan_model: "gemini-4-neon-high".into(), code_effort: "high".into(), ..Orchestration::default() };
        let r = rules(&named, &all());
        assert!(!asks_jev(&named, &all()) && r.contains("--model gemini-4-neon-high --sandbox") && !r.contains("<plan_depth>"), "{r}");
        assert_eq!(jobs(&named, &all())[0].effort, "high");
        // OpenCode without a model has no place for it.
        let open = Orchestration { plan_mode: "always".into(), plan_tool: "opencode".into(), plan_model: String::new(), code_effort: "high".into(), ..Orchestration::default() };
        let r = rules(&open, &all());
        assert!(!asks_jev(&open, &all()) && r.contains("run --agent plan \"$(cat"), "{r}");
        assert_eq!([said_by_name("opencode", "a/b#high"), said_by_name("opencode", "a/b#minimal"), said_by_name("opencode", "a/b-high"), said_by_name("agy", "gemini-4-neon"), said_by_name("codex", "gpt-high")], [Some("high"), Some(""), None, None, None]);
        // agy goes no deeper than xhigh, whoever's place it takes.
        let deep = Orchestration { jev_unsure: "max".into(), review_effort: "auto".into(), ..Orchestration::default() };
        for t in [all(), Tools { jev_key: false, ..all() }] {
            let r = rules(&deep, &t);
            assert!(!r.contains("--effort max") && r.contains("--effort xhigh"), "{r}");
            assert!(r.contains("(agy는 xhigh까지)") || r.contains("위험한 일이면 xhigh로"), "{r}");
        }
        // (Also where agy has no part of its own.)
        let deep = Orchestration { plan_mode: "never".into(), ..deep };
        let r = rules(&deep, &all());
        assert!(r.contains("Codex 대신 agy(") && !r.contains("--effort max"), "{r}");
        // A small change's light model: all of its command, and Jev's word on whether to ask anyone.
        let light = Orchestration { review_mode: "auto".into(), allow_carbon: true, plan_mode: "never".into(), review_tool: "claude".into(), review_model: "opus".into(), ..Orchestration::default() };
        let r = rules(&light, &all());
        for part in ["--model gemini-4-carbon --effort medium --sandbox", "review가 claude면", "요청 파일: "] {
            assert!(r.contains(part), "{part} not in:\n{r}");
        }
        assert!(rules(&light, &Tools::default()).contains("model은 haiku, effort는 medium"));
    }

    #[test]
    fn the_rules_stay_short() {
        // A hook may add 10,000 letters; beyond that Claude sees only their beginning.
        let long = "p/".to_string() + &"m".repeat(90);
        for limit in ["other", "claude", "ask"] {
            for mode in ["auto", "always"] {
                let s = |x: &str| x.to_string();
                let o = Orchestration {
                    plan_tool: s("opencode"),
                    plan_model: long.clone(),
                    review_mode: s(mode),
                    review2_tool: s("opencode"),
                    review2_model: long.clone(),
                    critic_tool: s("agy"),
                    critic_model: "m".repeat(64),
                    allow_carbon: true,
                    over_limit: s(limit),
                    ..Orchestration::default()
                };
                let n = rules(&o, &all()).chars().count();
                assert!(n < 6000, "{n}");
            }
        }
    }

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mine-link-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_line_goes_in_and_out_and_nothing_else_changes() {
        let (exe, d) = (Path::new("C:\\Mine Dir\\mine-native.exe"), dir("a"));
        let f = d.join("settings.json");
        let text = "{\n  \"zeta\": 1,\n  \"model\": \"opus\",\n  \"hooks\": {\n    \"Stop\": [{ \"hooks\": [ {\"type\":\"command\",\"command\":\"x\"} ] }],\n    \"SessionStart\": [\n      {\"hooks\":[{\"type\":\"command\",\"command\":\"other.exe\"}]}\n    ]\n  },\n  \"alpha\": {\"b\": 1.50, \"a\": \"\\u00e9\"}\n}\n";
        std::fs::write(&f, text).unwrap();
        assert_eq!(link(&d, exe), Link::No);
        set_link(&d, Some(exe), false).unwrap();
        assert_eq!(link(&d, exe), Link::Yes);
        assert_eq!(link(&d, Path::new("C:\\other\\mine-native.exe")), Link::Moved);
        let now = std::fs::read_to_string(&f).unwrap();
        assert!(now.contains("\"alpha\": {\"b\": 1.50, \"a\": \"\\u00e9\"}") && now.contains("[{ \"hooks\": [ {\"type\":\"command\",\"command\":\"x\"} ] }]") && now.find("zeta") < now.find("model"), "{now}");
        assert_eq!(std::fs::read_to_string(d.join("settings.json.before-mine")).unwrap(), text, "kept as it was");
        // Again, and from another place: one line, not two.
        set_link(&d, Some(Path::new("D:\\m.exe")), false).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap().matches(ARG).count(), 1);
        assert_eq!(link(&d, Path::new("d:\\M.exe")), Link::Yes);
        set_link(&d, None, false).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), text, "taken out, the file is what it was");
        // No file, no hooks: made, and gone again without a trace of ours.
        let d = dir("b");
        set_link(&d, Some(exe), false).unwrap();
        assert_eq!(link(&d, exe), Link::Yes);
        set_link(&d, None, false).unwrap();
        assert_eq!(std::fs::read_to_string(d.join("settings.json")).unwrap(), "{}\n");
        // A file that cannot be understood is left alone.
        for bad in ["{ not json", "[]", "{\"hooks\": []}", "{\"hooks\": {\"SessionStart\": {}}}", "{\"hooks\": {}, \"hooks\": {}}"] {
            std::fs::write(d.join("settings.json"), bad).unwrap();
            assert_eq!(link(&d, exe), Link::Broken, "{bad}");
            assert!(set_link(&d, Some(exe), true).is_err());
            assert_eq!(std::fs::read_to_string(d.join("settings.json")).unwrap(), bad);
        }
    }

    #[test]
    fn a_hook_of_the_users_own_is_seen_and_replaced_only_when_asked() {
        let (exe, d) = (Path::new("C:\\m\\mine-native.exe"), dir("own"));
        let text = "{\n  \"hooks\": {\n    \"SessionStart\": [\n      {\n        \"hooks\": [\n          {\"type\": \"command\", \"command\": \"powershell.exe -File C:/h/mine-orchestration.ps1\"},\n          {\"type\": \"command\", \"command\": \"python\", \"args\": [\"note.py\"]}\n        ]\n      }\n    ]\n  }\n}\n";
        std::fs::write(d.join("settings.json"), text).unwrap();
        assert_eq!(link(&d, exe), Link::Own);
        // Put in beside it, both would speak.
        assert!(set_link(&d, Some(exe), false).is_err());
        assert_eq!(std::fs::read_to_string(d.join("settings.json")).unwrap(), text);
        std::fs::write(d.join("settings.json"), text.replace("mine-orch", "Mine-Orch")).unwrap();
        assert_eq!(link(&d, exe), Link::Own);
        set_link(&d, Some(exe), true).unwrap();
        let now = std::fs::read_to_string(d.join("settings.json")).unwrap();
        assert!(link(&d, exe) == Link::Yes && now.contains("note.py") && !names_own(&now), "{now}");
    }

    #[test]
    fn the_models_a_tool_lists() {
        assert_eq!(agy_models("Fetching available models...\ngemini-4-neon-high\tNeon (High)\ngemini-4-neon-low\tNeon (Low)\ngemini-pro-orchestrator\tO\nbad name\tx\n"), ["gemini-4-neon", "gemini-pro-orchestrator"]);
        assert_eq!(opencode_models("a/b\nnot one\nc/d$(x)\na/b\n"), ["a/b"]);
        assert_eq!(codex_models(r#"{"models":[{"slug":"gpt-7","visibility":"list"},{"slug":"gpt-r","visibility":"hide"},{"slug":"x y"}]}"#), ["gpt-7"]);
        assert!(codex_models("").is_empty());
    }
}
