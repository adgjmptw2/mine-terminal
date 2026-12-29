//! The [orchestration] settings made into what they say: rules Claude Code is handed when it starts in one of mine's
//! tabs (who plans, codes and reviews, with which model and how deep), and the two lines in Claude Code's own
//! settings.json that fetch them.
//!
//! Claude Code asks for them itself: a SessionStart hook runs this program with [`ARG`], which prints them and ends
//! (nothing outside mine's tabs, where `MINE_SETTINGS` is not set). A UserPromptSubmit hook runs it with
//! [`ARG_CHANGED`]: a session already open gets them again with its next prompt once a choice is another, and nothing
//! otherwise. The lines are put in and taken out only by a click in the settings window; the rest of that file stays as
//! it was written, letter for letter.
//!
//! A tool that is not on this PC is never named to Claude: Claude does its part itself.

use crate::agents::{self, Kind};
use crate::config::{Orchestration, default_model};
use serde::de::{Deserialize, Deserializer, MapAccess, Visitor};
use serde_json::value::RawValue;
use std::path::{Path, PathBuf};

pub const ARG: &str = "--orchestration-rules";
pub const ARG_CHANGED: &str = "--orchestration-changed";
/// The events they are asked with.
const START: &str = "SessionStart";
const PROMPT: &str = "UserPromptSubmit";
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
        plan_depth: if o.plan_depth == "max" { "xhigh".into() } else { o.plan_depth.clone() },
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

/// Which of the settings the rules are made of, as a short word: another one when a choice is.
pub fn mark(o: &Orchestration) -> String {
    let mut v = serde_json::to_value(o).unwrap_or_default();
    if let Some(m) = v.as_object_mut() {
        // What is mine's own to show, and the earlier names (the new ones say it).
        for k in ["progress_chat", "chat_model", "show_tracks", "tracks_style", "review", "astra_model", "astra_effort"] {
            m.remove(k);
        }
    }
    // FNV-1a: the same in every build, unlike the standard library's.
    let h = v.to_string().bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    format!("{h:016x}")
}

/// What the hook prints: the rules for the tab it runs in, or nothing (outside mine's tabs, settings that cannot be
/// read, or a hook of the user's own that gives them already). `event`: [`ARG`] as a session starts, [`ARG_CHANGED`]
/// with each prompt, where they are given only if they are not the ones this session has. `input`: what Claude Code
/// says of the session, on stdin.
pub fn hook_output(event: &str, input: impl FnOnce() -> String) -> Option<Said> {
    let file = std::env::var_os("MINE_SETTINGS").map(PathBuf::from)?;
    let dir = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|d| !d.is_empty()).map(PathBuf::from).unwrap_or_else(|| crate::accounts::Vendor::Claude.default_dir());
    say(event == ARG_CHANGED, &file, &dir, &input(), Tools::find)
}

/// The rules on their way to a session.
pub struct Said {
    pub text: String,
    /// What says that it has them: written already, under a name that does not count yet, and the one that does.
    kept: Option<(PathBuf, PathBuf)>,
}

impl Said {
    /// They were handed over: not again until a choice is another.
    pub fn handed(self) {
        if let Some((new, told)) = self.kept {
            let _ = std::fs::rename(new, told);
        }
    }
}

fn say(changed: bool, file: &Path, dir: &Path, input: &str, tools: impl FnOnce() -> Tools) -> Option<Said> {
    let l = crate::config::parse(&std::fs::read_to_string(file).ok()?, None);
    let (o, now) = (&l.config.orchestration, mark(&l.config.orchestration));
    let told = told_file(file, input);
    if changed {
        // Most prompts end here. (A file being edited into something that does not parse says nothing new.)
        let told = told.as_deref()?;
        if !l.fresh {
            return None;
        }
        if std::fs::read_to_string(told).is_ok_and(|t| t == now) {
            // Still in use: [`tidy`] goes by its date.
            if older(told, 1) {
                let _ = std::fs::write(told, &now);
            }
            return None;
        }
    }
    if link(dir, Path::new("")) == Link::Own {
        return None;
    }
    let kept = told.and_then(|t| {
        let folder = t.parent().unwrap_or(file);
        if !changed {
            tidy(folder);
        }
        // (Two at once for one session: each its own.)
        let new = t.with_extension(format!("{}.new", std::process::id()));
        std::fs::create_dir_all(folder).and_then(|_| std::fs::write(&new, &now)).ok().map(|_| (new, t))
    });
    // Not kept, it would be said again with every prompt.
    if changed && kept.is_none() {
        return None;
    }
    let (name, first) = if changed { (PROMPT, "[mine 설정이 바뀜] 앞에서 받은 [mine 오케스트레이션]이 있으면 그것 대신 지금부터 아래를 따른다.\n") } else { (START, "") };
    let text = serde_json::json!({ "hookSpecificOutput": { "hookEventName": name, "additionalContext": format!("{first}{}", rules(o, &tools())) } }).to_string();
    Some(Said { text, kept })
}

/// Where it is kept which rules the session of `input` has: a small file beside settings.toml.
fn told_file(settings: &Path, input: &str) -> Option<PathBuf> {
    #[derive(serde::Deserialize)]
    struct Input {
        session_id: String,
    }
    let id = serde_json::from_str::<Input>(input).ok()?.session_id;
    let plain = !id.is_empty() && id.len() <= 80 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    plain.then(|| settings.with_file_name("orchestration").join(id))
}

fn older(file: &Path, days: u64) -> bool {
    std::fs::metadata(file).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e.as_secs() > days * 24 * 3600))
}

/// Sessions not heard of for a month are forgotten (only files with a mark in them, whatever else is put there).
fn tidy(folder: &Path) {
    for f in std::fs::read_dir(folder).into_iter().flatten().flatten().map(|f| f.path()) {
        if older(&f, 30) && std::fs::read(&f).is_ok_and(|t| t.len() == 16 && t.iter().all(u8::is_ascii_hexdigit)) {
            let _ = std::fs::remove_file(f);
        }
    }
}

// ---- the line in Claude Code's settings.json ---------------------------------------------------------------------

/// How Claude Code in the config folder gets the rules.
#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    /// It does not.
    No,
    Yes,
    /// From a mine that is not (or no longer) at this place, or as an earlier mine did it.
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

/// settings.json taken apart down to the two events' entries; each part is the file's own text.
#[derive(Default)]
struct Parts<'a> {
    top: Vec<(String, &'a RawValue)>,
    hooks: Vec<(String, &'a RawValue)>,
    start: Vec<&'a RawValue>,
    prompt: Vec<&'a RawValue>,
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
    let entries = |event: &str| match hooks.iter().find(|m| m.0 == event) {
        Some((_, v)) => serde_json::from_str::<Vec<&RawValue>>(v.get()).ok(),
        None => Some(Vec::new()),
    };
    let (start, prompt) = (entries(START)?, entries(PROMPT)?);
    // Written twice, only one of them counts, and which one is not for us to say.
    (one(&top, "hooks") && one(&hooks, START) && one(&hooks, PROMPT)).then_some(Parts { top, hooks, start, prompt })
}

/// The commands of an event's entry, each as its words: the program (or the whole line, written as one) and its
/// arguments.
fn commands(entry: &RawValue) -> Vec<Vec<String>> {
    let v: serde_json::Value = serde_json::from_str(entry.get()).unwrap_or_default();
    v.get("hooks").and_then(|h| h.as_array()).into_iter().flatten().map(words).collect()
}

fn words(hook: &serde_json::Value) -> Vec<String> {
    let args = hook.get("args").and_then(|a| a.as_array()).into_iter().flatten();
    hook.get("command").into_iter().chain(args).filter_map(|w| w.as_str()).map(str::to_string).collect()
}

/// `arg`: the one the event is asked with.
fn is_ours(entry: &RawValue, arg: &str) -> bool {
    let c = commands(entry);
    // (Alone in its entry, as it is put in: one that someone wrote others beside is theirs to change.)
    // Another program may have an option of that name: it is a mine that is called, or just what mine writes (its file
    // may have been given another name).
    let mine = |program: &str| {
        let name = program.rsplit(['/', '\\']).next().unwrap_or(program).to_ascii_lowercase();
        name.starts_with("mine") && name.ends_with(".exe")
    };
    // (Of a line, all before the option: one program, in quotes or without a space.)
    let one = |program: &str| match program.strip_prefix('"').and_then(|p| p.strip_suffix('"')) {
        Some(p) => !p.contains('"') && mine(p),
        None => !program.contains(['"', ' ', '\t']) && mine(program),
    };
    c.len() == 1
        && match c[0].as_slice() {
            [line] => line.strip_suffix(arg).is_some_and(|program| program.ends_with(' ') && one(program.trim())),
            [program, a] => a == arg && (mine(program) || serde_json::from_str::<serde_json::Value>(entry.get()).is_ok_and(|v| v == line(program, arg))),
            _ => false,
        }
}

/// The entry mine puts in.
fn line(exe: &str, arg: &str) -> serde_json::Value {
    serde_json::json!({ "hooks": [{ "type": "command", "command": exe, "args": [arg], "timeout": 20 }] })
}

fn has_ours(p: &Parts) -> bool {
    p.start.iter().any(|e| is_ours(e, ARG)) || p.prompt.iter().any(|e| is_ours(e, ARG_CHANGED))
}

fn is_own(entry: &RawValue) -> bool {
    commands(entry).iter().any(|c| names_own(&c.join(" ")))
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
    read_whole(file).map(|t| plain(&t).to_string())
}

/// Without the mark some editors begin a file with.
fn plain(text: &str) -> &str {
    text.trim_start_matches('\u{feff}')
}

fn read_whole(file: &Path) -> Result<String, String> {
    match std::fs::read_to_string(file) {
        Ok(t) => Ok(t),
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
    if p.start.iter().chain(&p.prompt).any(|e| is_own(e)) {
        return Link::Own;
    }
    let ours = |entries: &[&RawValue], arg: &str| -> Vec<String> { entries.iter().filter(|e| is_ours(e, arg)).flat_map(|e| commands(e)).map(|c| c.join(" ")).collect() };
    let whole = |arg: &str| format!("{} {arg}", spelled(exe));
    match (ours(&p.start, ARG).as_slice(), ours(&p.prompt, ARG_CHANGED).as_slice()) {
        ([], []) => Link::No,
        ([a], [b]) if a.eq_ignore_ascii_case(&whole(ARG)) && b.eq_ignore_ascii_case(&whole(ARG_CHANGED)) => Link::Yes,
        _ => Link::Moved,
    }
}

/// The user's own hook speaks with every prompt, too: no session is left with what it was told as it began.
pub fn own_with_prompts(dir: &Path) -> bool {
    read(&settings_file(dir)).is_ok_and(|t| parts(&t).is_some_and(|p| p.prompt.iter().any(|e| is_own(e))))
}

/// Puts the two lines in (`exe`) or takes them out (`None`), those of an earlier place replaced. `own`: the user's own hook
/// goes too (it is replaced: its script stays where it is). The file as it was is kept beside it.
/// What it could not do besides is said in what comes back.
pub fn set_link(dir: &Path, exe: Option<&Path>, own: bool) -> Result<Option<String>, String> {
    if exe.is_some_and(|e| !e.is_absolute()) {
        return Err("mine의 위치를 알 수 없어 연결하지 않았습니다".into());
    }
    // (Only in the place of it; what is taken out leaves the user's own where it is.)
    let own = own && exe.is_some();
    let file = settings_file(dir);
    let kept = file.with_file_name("settings.json.before-mine");
    let whole = read_whole(&file)?;
    let text = plain(&whole).to_string();
    let p = parts(&text).ok_or("Claude Code 설정(settings.json)의 모양이 예상과 달라 손대지 않았습니다")?;
    if exe.is_some() && !own && p.start.iter().chain(&p.prompt).any(|e| is_own(e)) {
        return Err("직접 만든 훅이 이미 있어 연결하지 않았습니다. 설정 창을 다시 열어 주세요".into());
    }
    // The user's own hook that the lines take the place of is put aside, and goes back in as they are taken out.
    let aside = file.with_file_name("settings.json.own-hook");
    let own_now = p.start.iter().chain(&p.prompt).any(|e| is_own(e));
    let own_in = |p: &Parts| OwnHook { start: own_of(&p.start), prompt: own_of(&p.prompt) };
    let there = own_in(&p);
    let kept_now = std::fs::read(&kept).ok();
    let before = std::fs::read_to_string(&kept).ok();
    let used = exe.is_none() || own && own_now;
    let aside_now = match std::fs::read(&aside) {
        Ok(b) => Some(b),
        Err(e) if used && e.kind() != std::io::ErrorKind::NotFound => return Err(format!("적어 둔 훅(settings.json.own-hook)을 읽지 못해 손대지 않았습니다: {e}")),
        Err(_) => None,
    };
    let was_aside = aside_now.as_deref().map(|b| std::str::from_utf8(b).ok().and_then(|t| serde_json::from_str::<OwnHook>(plain(t)).ok()));
    // (Left as it is where nothing is done with it.)
    let broken = used && matches!(was_aside, Some(None));
    // Then the file from before the lines went in may still have it.
    let from_before = before.as_deref().filter(|_| broken).and_then(|b| parts(plain(b)).filter(|q| !has_ours(q)).map(|q| own_in(&q))).unwrap_or_default();
    let came = !from_before.is_empty();
    let was_aside = was_aside.flatten().unwrap_or(from_before);
    let back = if exe.is_none() { was_aside.without(&there) } else { OwnHook::default() };
    let mut new = edited(&text, &p, exe, own, &back)?;
    // The file from before the lines went in, still saying all that it says without them (a hook of the user's own they
    // took the place of aside): it stays the one kept, and is what comes back when they are taken out.
    let before = match before {
        // (One that has the lines itself is from no such time.)
        // (Nor one without a hook that was put aside later.)
        Some(b) if has_ours(&p) && parts(plain(&b)).is_some_and(|q| !has_ours(&q) && back.without(&own_in(&q)).is_empty()) => {
            let bare = edited(&text, &p, None, false, &OwnHook::default())?;
            let without_own = parts(plain(&b)).and_then(|q| edited(plain(&b), &q, None, true, &OwnHook::default()).ok()).filter(|_| !own_now);
            (alike(plain(&b), &bare) || without_own.is_some_and(|w| alike(&w, &bare))).then_some(b)
        }
        _ => None,
    };
    let stays = before.is_some();
    if exe.is_none()
        && let Some(before) = before
    {
        new = before;
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    // One that says nothing any more is kept under another name, over none that is there.
    let kept_broken = match aside_now.as_deref().filter(|_| broken) {
        Some(bytes) => {
            let name = (1..).map(|n| if n == 1 { "settings.json.own-hook.broken".to_string() } else { format!("settings.json.own-hook.broken{n}") }).find(|n| !file.with_file_name(n).exists()).unwrap_or_default();
            std::fs::write(file.with_file_name(&name), bytes).map_err(|e| format!("깨진 훅 파일(settings.json.own-hook)을 따로 남기지 못해 손대지 않았습니다: {e}"))?;
            Some(name)
        }
        None => None,
    };
    // Where it cannot be done all is as it was, to be said (and done) the next time.
    let undo = |e: String| {
        let _ = match kept_now.as_deref().filter(|b| *b != whole.as_bytes()) {
            Some(b) if !stays => crate::accounts::share::write_atomic(&kept, b),
            _ => Ok(()),
        };
        if own && own_now {
            let _ = match &aside_now {
                Some(b) => crate::accounts::share::write_atomic(&aside, b),
                None => std::fs::remove_file(&aside),
            };
        }
        if let Some(name) = &kept_broken {
            let _ = std::fs::remove_file(file.with_file_name(name));
        }
        e
    };
    if !text.is_empty() && !stays {
        crate::accounts::share::write_atomic(&kept, whole.as_bytes()).map_err(|e| undo(format!("고치기 전 사본을 남기지 못해 손대지 않았습니다: {e}")))?;
    }
    if own && own_now {
        // One put aside before, and another made since: both come back.
        let mut all = was_aside.without(&there);
        all.start.extend(there.start);
        all.prompt.extend(there.prompt);
        serde_json::to_vec_pretty(&all).map_err(|e| e.to_string()).and_then(|t| crate::accounts::share::write_atomic(&aside, &t).map_err(|e| e.to_string())).map_err(|e| undo(format!("직접 만든 훅을 따로 적어 두지 못해 손대지 않았습니다: {e}")))?;
    }
    crate::accounts::share::write_atomic(&file, new.as_bytes()).map_err(|e| undo(format!("Claude Code 설정(settings.json)에 쓰지 못했습니다: {e}")))?;
    if exe.is_none() {
        let _ = std::fs::remove_file(&aside);
    }
    Ok(kept_broken.map(|name| match exe {
        None if came => format!("연결을 끊고 전에 쓰던 훅을 되돌렸어요. 다만 적어 둔 파일이 깨져 있어 {name}으로 남겨 뒀어요. 빠진 훅이 없는지 확인해 주세요."),
        None => format!("연결은 끊었지만 전에 쓰던 훅은 되돌리지 못했어요. 적어 둔 파일이 깨져 있어 {name}으로 남겨 뒀어요. 훅을 Claude Code 설정에 다시 넣어 주세요."),
        Some(_) => format!("전에 적어 둔 훅 파일이 깨져 있어 {name}으로 남겨 뒀어요. 나중에 연결을 끊으면 빠진 훅이 없는지 확인해 주세요."),
    }))
}

/// The entries of a hook of the user's own, for each event.
#[derive(Default, serde::Deserialize, serde::Serialize)]
struct OwnHook {
    start: Vec<serde_json::Value>,
    prompt: Vec<serde_json::Value>,
}

impl OwnHook {
    /// What `other` does not have: each hook by itself, for the same occasion ("matcher").
    fn without(&self, other: &OwnHook) -> OwnHook {
        let left = |a: &[serde_json::Value], b: &[serde_json::Value]| {
            let has = |on: &Option<serde_json::Value>, h: &serde_json::Value| b.iter().any(|o| o.get("matcher") == on.as_ref() && o["hooks"].as_array().is_some_and(|x| x.contains(h)));
            let mut a = a.to_vec();
            a.retain_mut(|e| {
                let on = e.get("matcher").cloned();
                e.get_mut("hooks").and_then(|h| h.as_array_mut()).is_none_or(|h| {
                    h.retain(|h| !has(&on, h));
                    !h.is_empty()
                })
            });
            a
        };
        OwnHook { start: left(&self.start, &other.start), prompt: left(&self.prompt, &other.prompt) }
    }

    fn is_empty(&self) -> bool {
        self.start.is_empty() && self.prompt.is_empty()
    }
}

/// Of these entries what is the user's own hook (the others in an entry stay where they are).
fn own_of(entries: &[&RawValue]) -> Vec<serde_json::Value> {
    let own = |e: &&&RawValue| {
        let mut v: serde_json::Value = serde_json::from_str(e.get()).ok()?;
        v.get_mut("hooks")?.as_array_mut()?.retain(|h| names_own(&words(h).join(" ")));
        Some(v)
    };
    entries.iter().filter(|e| is_own(e)).filter_map(|e| own(&e)).collect()
}

/// Two settings.json that say the same (an event without entries, or no hooks at all, however it is written).
fn alike(a: &str, b: &str) -> bool {
    let bare = |t: &str| {
        let mut v = serde_json::from_str::<serde_json::Value>(t).ok()?;
        let top = v.as_object_mut()?;
        if let Some(hooks) = top.get_mut("hooks").and_then(|h| h.as_object_mut()) {
            for event in [START, PROMPT] {
                if hooks.get(event).and_then(|e| e.as_array()).is_some_and(|e| e.is_empty()) {
                    hooks.remove(event);
                }
            }
            if hooks.is_empty() {
                top.remove("hooks");
            }
        }
        Some(v)
    };
    bare(a).is_some_and(|a| bare(b) == Some(a))
}

/// `text` (`p`: taken apart) with the two lines for `exe`, or without them; `own`: without the user's own hook, too;
/// `back`: with this one.
fn edited(text: &str, p: &Parts, exe: Option<&Path>, own: bool, back: &OwnHook) -> Result<String, String> {
    let mut start: Vec<String> = Vec::new();
    let mut prompt: Vec<String> = Vec::new();
    let all = p.start.iter().map(|e| (e, ARG)).chain(p.prompt.iter().map(|e| (e, ARG_CHANGED)));
    for (e, arg) in all {
        if is_ours(e, arg) {
            continue;
        }
        let to = if arg == ARG { &mut start } else { &mut prompt };
        if own && is_own(e) {
            // The others in its entry stay.
            let mut v: serde_json::Value = serde_json::from_str(e.get()).map_err(|e| e.to_string())?;
            let list = v.get_mut("hooks").and_then(|h| h.as_array_mut()).ok_or("hooks")?;
            list.retain(|h| !names_own(&words(h).join(" ")));
            if !list.is_empty() {
                to.push(serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?.replace('\n', "\n      "));
            }
            continue;
        }
        to.push(e.get().to_string());
    }
    for (entries, back) in [(&mut start, &back.start), (&mut prompt, &back.prompt)] {
        for v in back {
            entries.push(serde_json::to_string_pretty(v).map_err(|e| e.to_string())?.replace('\n', "\n      "));
        }
    }
    if let Some(exe) = exe {
        for (entries, arg) in [(&mut start, ARG), (&mut prompt, ARG_CHANGED)] {
            entries.push(serde_json::to_string_pretty(&line(&spelled(exe), arg)).map_err(|e| e.to_string())?.replace('\n', "\n      "));
        }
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
    // (An event that has none of ours before or after stays as it is written.)
    let list = |event: &str, was: &[&RawValue], now: Vec<String>| -> Option<String> {
        if was.iter().map(|e| e.get()).eq(now.iter().map(String::as_str)) {
            return p.hooks.iter().find(|m| m.0 == event).map(|m| m.1.get().to_string());
        }
        (!now.is_empty()).then(|| format!("[\n      {}\n    ]", now.join(",\n      ")))
    };
    let mut hooks: Vec<(String, String)> = with(&p.hooks, START, list(START, &p.start, start));
    let prompt = list(PROMPT, &p.prompt, prompt);
    match hooks.iter().position(|h| h.0 == PROMPT) {
        Some(i) => match prompt {
            Some(v) => hooks[i].1 = v,
            None => drop(hooks.remove(i)),
        },
        None => hooks.extend(prompt.map(|v| (PROMPT.to_string(), v))),
    }
    let top = with(&p.top, "hooks", (!hooks.is_empty()).then(|| object(hooks, "  ")));
    let mut new = if top.is_empty() { "{}".to_string() } else { object(top, "") };
    new.push('\n');
    if text.contains("\r\n") {
        new = new.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    // Read back before it is written: nothing but the lines may be another.
    let same = parts(&new).is_some_and(|n| {
        let rest = |p: &Parts| -> Vec<(String, serde_json::Value)> { p.top.iter().filter(|m| m.0 != "hooks").chain(p.hooks.iter().filter(|m| m.0 != START && m.0 != PROMPT)).map(|(k, v)| (k.clone(), serde_json::from_str(v.get()).unwrap_or_default())).collect() };
        rest(&n) == rest(p)
    });
    if !same {
        return Err("Claude Code 설정(settings.json)을 안전하게 고칠 수 없어 손대지 않았습니다".into());
    }
    Ok(new)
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
        // Again, and from another place: one line for each event, not two.
        set_link(&d, Some(Path::new("D:\\m.exe")), false).unwrap();
        let now = std::fs::read_to_string(&f).unwrap();
        assert_eq!((now.matches(ARG).count(), now.matches(ARG_CHANGED).count()), (1, 1));
        assert_eq!(link(&d, Path::new("d:\\M.exe")), Link::Yes);
        set_link(&d, None, false).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), text, "taken out, the file is what it was");
        // As an earlier mine put it in (one line): seen, made two, and gone again.
        let early = "{\n  \"hooks\": {\n    \"SessionStart\": [\n      {\"hooks\": [{\"type\": \"command\", \"command\": \"C:/Mine Dir/mine-native.exe\", \"args\": [\"--orchestration-rules\"], \"timeout\": 20}]}\n    ]\n  }\n}\n";
        std::fs::write(&f, early).unwrap();
        assert_eq!(link(&d, exe), Link::Moved);
        set_link(&d, Some(exe), false).unwrap();
        assert_eq!(link(&d, exe), Link::Yes);
        set_link(&d, None, false).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "{}\n");
        // However it is written, and with prompts of the user's own: letter for letter as before.
        for text in [
            "{\"model\":\"opus\",\"hooks\":{\"UserPromptSubmit\":[{\"hooks\":[{\"type\":\"command\",\"command\":\"p\"}]}]}}",
            "{\r\n\t\"hooks\": {\r\n\t\t\"UserPromptSubmit\": [ ],\r\n\t\t\"SessionStart\": [{\"hooks\": []}]\r\n\t},\r\n\t\"n\": 1.50\r\n}",
            "{\n    \"hooks\": {}\n}",
            "\u{feff}{ \"model\": \"opus\" }",
        ] {
            std::fs::write(&f, text).unwrap();
            set_link(&d, Some(exe), false).unwrap();
            assert_eq!(link(&d, exe), Link::Yes, "{text}");
            assert!(!text.contains("\"p\"") || std::fs::read_to_string(&f).unwrap().contains("{\"type\":\"command\",\"command\":\"p\"}"));
            // (Moved and connected again meanwhile, too.)
            set_link(&d, Some(Path::new("D:\\m.exe")), false).unwrap();
            set_link(&d, None, false).unwrap();
            assert_eq!(link(&d, exe), Link::No);
            assert_eq!(std::fs::read_to_string(&f).unwrap(), text);
        }
        // Something else changed while it was connected: that stays, and the file from right before is kept.
        std::fs::write(&f, "{\"model\":\"opus\"}").unwrap();
        set_link(&d, Some(exe), false).unwrap();
        let changed = std::fs::read_to_string(&f).unwrap().replace("opus", "haiku");
        std::fs::write(&f, &changed).unwrap();
        set_link(&d, None, false).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "{\n  \"model\": \"haiku\"\n}\n");
        assert_eq!(std::fs::read_to_string(d.join("settings.json.before-mine")).unwrap(), changed);
        // Another program's words are not ours.
        let other = "{\"hooks\":{\"UserPromptSubmit\":[{\"hooks\":[{\"type\":\"command\",\"command\":\"o.exe\",\"args\":[\"no --orchestration-changed\"]}]}]}}";
        std::fs::write(&f, other).unwrap();
        assert_eq!(link(&d, exe), Link::No);
        set_link(&d, None, false).unwrap();
        assert!(std::fs::read_to_string(&f).unwrap().contains("no --orchestration-changed"));
        // Nor is another program with an option of that very name, connected and taken out beside it.
        for args in [r#""args":["-File","C:/hooks/log.ps1","--orchestration-rules"]"#, r#""args":["--orchestration-rules"]"#, r#""timeout":5,"args":["--orchestration-rules"]"#] {
            let other = format!("{{\"hooks\":{{\"SessionStart\":[{{\"hooks\":[{{\"type\":\"command\",\"command\":\"C:/hooks/log.exe\",{args}}}]}}]}}}}");
            std::fs::write(&f, &other).unwrap();
            assert_eq!(link(&d, exe), Link::No);
            set_link(&d, Some(exe), false).unwrap();
            assert!(link(&d, exe) == Link::Yes && std::fs::read_to_string(&f).unwrap().contains("log.exe"));
            set_link(&d, None, false).unwrap();
            assert_eq!(std::fs::read_to_string(&f).unwrap(), other);
        }
        for (command, args) in [("C:/hooks/other.exe C:/dir/mine.exe --orchestration-rules", ""), (r#"\"C:/hooks/other.exe\" \"C:/dir/mine.exe\" --orchestration-rules"#, ""), ("C:/hooks/mine-tool.exe --run helper.exe --orchestration-rules", ""), ("C:/hooks/examine.exe", r#","args":["--orchestration-rules"]"#)] {
            std::fs::write(&f, format!("{{\"hooks\":{{\"SessionStart\":[{{\"hooks\":[{{\"type\":\"command\",\"command\":\"{command}\"{args}}}]}}]}}}}")).unwrap();
            assert_eq!(link(&d, exe), Link::No, "{command}");
        }
        // Ours still, whatever its file is called, its time changed by hand, or written as one line.
        for ours in [r#""command":"C:/x/term.exe","args":["--orchestration-rules"],"timeout":20"#, r#""command":"C:/x/mine-native.exe","args":["--orchestration-rules"],"timeout":60"#, r#""command":"\"C:/x y/mine-native.exe\" --orchestration-rules""#] {
            std::fs::write(&f, format!("{{\"hooks\":{{\"SessionStart\":[{{\"hooks\":[{{\"type\":\"command\",{ours}}}]}}]}}}}")).unwrap();
            assert_eq!(link(&d, exe), Link::Moved, "{ours}");
            set_link(&d, None, false).unwrap();
            assert_eq!(std::fs::read_to_string(&f).unwrap(), "{}\n");
        }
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
    fn a_session_is_told_once_and_again_when_a_choice_is_another() {
        let d = dir("told");
        let f = d.join("settings.toml");
        let set = |t: &str| std::fs::write(&f, format!("[orchestration]\n{t}\n")).unwrap();
        let said = |changed: bool, id: &str| {
            let s = say(changed, &f, &d, &format!("{{\"session_id\":\"{id}\",\"prompt\":\"x\"}}"), all)?;
            let v: serde_json::Value = serde_json::from_str(&s.text).unwrap();
            s.handed();
            let h = &v["hookSpecificOutput"];
            Some((h["hookEventName"].as_str().unwrap().to_string(), h["additionalContext"].as_str().unwrap().to_string()))
        };
        set("plan_depth = \"high\"");
        assert_eq!(said(false, "a-1").unwrap().0, "SessionStart");
        assert_eq!(said(true, "a-1"), None, "it has them");
        // What is not in the rules is nothing new; a choice is, once.
        set("plan_depth = \"high\"\nshow_tracks = true");
        assert_eq!(said(true, "a-1"), None);
        set("plan_depth = \"low\"");
        let (event, text) = said(true, "a-1").unwrap();
        assert!(event == "UserPromptSubmit" && text.starts_with("[mine 설정이 바뀜]") && text.contains("--effort low") && text.chars().count() < 6000, "{text}");
        assert_eq!(said(true, "a-1"), None);
        // One that was open before it was connected gets them with its next prompt.
        assert!(said(true, "b").is_some() && said(true, "b").is_none());
        // Nothing where it cannot be kept (or it would come every time), nor from a file being written.
        assert_eq!(said(true, "../x"), None);
        assert!(say(true, &f, &d, "", all).is_none());
        // Made but never handed over (ended in between): said again.
        assert!(say(true, &f, &d, "{\"session_id\":\"c\"}", all).is_some() && said(true, "c").is_some() && said(true, "c").is_none());
        // Forgotten after a month unless still in use; what is not ours in that folder is let be.
        let kept = |n: &str| d.join("orchestration").join(n);
        std::fs::write(kept("notes.txt"), "mine").unwrap();
        let date = |n: &str, days: u64| std::fs::File::options().write(true).open(kept(n)).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(days * 86400)).unwrap();
        for (n, days) in [("notes.txt", 40), ("b", 40), ("c", 20)] {
            date(n, days);
        }
        assert_eq!(said(true, "c"), None);
        date("a-1", 29);
        assert!(!older(&kept("c"), 1) && said(false, "d").is_some());
        assert_eq!(["notes.txt", "b", "c", "a-1"].map(|n| kept(n).exists()), [true, false, true, true]);
        assert!(say(false, &f, &d, "", all).is_some(), "a start is told all the same");
        std::fs::write(&f, "[orchestration\nplan").unwrap();
        assert_eq!(said(true, "a-1"), None);
        // A hook of the user's own speaks for itself.
        set("plan_depth = \"max\"");
        std::fs::write(d.join("settings.json"), "{\"hooks\":{\"SessionStart\":[{\"hooks\":[{\"type\":\"command\",\"command\":\"x mine-orchestration.ps1\"}]}]}}").unwrap();
        assert_eq!((said(true, "a-1"), said(false, "a-1")), (None, None));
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
        // Taken out: the file is as it was, and so is the hook.
        let (f, was) = (d.join("settings.json"), text.replace("mine-orch", "Mine-Orch"));
        set_link(&d, None, false).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), was);
        // Other settings changed and mine moved in between: those stay, and the hook comes back all the same.
        set_link(&d, Some(exe), true).unwrap();
        std::fs::write(&f, std::fs::read_to_string(&f).unwrap().replacen('{', "{\n  \"model\": \"haiku\",", 1)).unwrap();
        set_link(&d, Some(Path::new("D:\\m.exe")), false).unwrap();
        set_link(&d, None, false).unwrap();
        let now = std::fs::read_to_string(&f).unwrap();
        assert!(link(&d, exe) == Link::Own && now.contains("haiku") && now.matches("note.py").count() == 1 && now.matches("Mine-Orch").count() == 1, "{now}");
        assert!(!d.join("settings.json.own-hook").exists() && !own_with_prompts(&d));
        // Under the other event, beside a program that only speaks of it.
        let text = "{\"hooks\":{\"UserPromptSubmit\":[{\"hooks\":[{\"type\":\"command\",\"command\":\"x mine-orchestration.ps1\"},{\"type\":\"command\",\"command\":\"o.exe\",\"statusMessage\":\"mine-orchestration\"}]}]}}";
        std::fs::write(&f, text).unwrap();
        assert!(link(&d, exe) == Link::Own && own_with_prompts(&d) && set_link(&d, Some(exe), false).is_err());
        set_link(&d, Some(exe), true).unwrap();
        assert!(link(&d, exe) == Link::Yes && std::fs::read_to_string(&f).unwrap().contains("o.exe"));
        set_link(&d, None, false).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), text);
        // One replaced, another made meanwhile and replaced, too: both come back, each once.
        let first = "{\"hooks\":{\"SessionStart\":[{\"hooks\":[{\"type\":\"command\",\"command\":\"x mine-orchestration.ps1\"}]}]}}";
        let add = |event: &str, name: &str| {
            let mut v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
            v["hooks"][event].as_array_mut().unwrap().push(serde_json::json!({"hooks": [{"type": "command", "command": format!("x {name}")}]}));
            std::fs::write(&f, v.to_string()).unwrap();
        };
        let count = |name: &str| std::fs::read_to_string(&f).unwrap().matches(name).count();
        for event in ["SessionStart", "UserPromptSubmit"] {
            std::fs::write(&f, first).unwrap();
            set_link(&d, Some(exe), true).unwrap();
            add(event, "mine-orchestration-2.ps1");
            add("SessionStart", "mine-orchestration.ps1");
            set_link(&d, Some(exe), true).unwrap();
            assert!(link(&d, exe) == Link::Yes && count("mine-orchestration") == 0);
            assert_eq!(set_link(&d, None, false), Ok(None));
            assert_eq!((count("mine-orchestration.ps1"), count("mine-orchestration-2.ps1"), count("--orchestration")), (1, 1, 0));
        }
        // What was put aside cannot be read: said, and kept to look at. (Nothing else changed: the file from before
        // has the hook.)
        for (changed, back) in [(true, true), (false, true), (true, false)] {
            std::fs::write(&f, first).unwrap();
            set_link(&d, Some(exe), true).unwrap();
            if !back {
                std::fs::remove_file(d.join("settings.json.before-mine")).unwrap();
            }
            if changed {
                std::fs::write(&f, std::fs::read_to_string(&f).unwrap().replacen('{', "{\"n\": 1,", 1)).unwrap();
            }
            std::fs::write(d.join("settings.json.own-hook"), "{ bro").unwrap();
            let _ = std::fs::remove_file(d.join("settings.json.own-hook.broken"));
            // Connected anew: nothing is done with it, and nothing said.
            if !back {
                assert_eq!(set_link(&d, Some(exe), false), Ok(None));
            }
            assert!(d.join("settings.json.own-hook").exists() && !d.join("settings.json.own-hook.broken").exists());
            let said = set_link(&d, None, false).unwrap();
            assert_eq!((said.unwrap().contains("훅을 되돌렸어요"), link(&d, exe) == Link::Own), (back, back));
            assert_eq!(std::fs::read_to_string(d.join("settings.json.own-hook.broken")).unwrap(), "{ bro");
        }
        std::fs::write(&f, first).unwrap();
        std::fs::write(d.join("settings.json.own-hook"), "{ bro2").unwrap();
        assert!(set_link(&d, Some(exe), true).unwrap().unwrap().contains("own-hook.broken2"));
        assert_eq!(["broken", "broken2"].map(|n| std::fs::read_to_string(d.join(format!("settings.json.own-hook.{n}"))).unwrap()), ["{ bro", "{ bro2"]);
        // One of two that are in an entry is there again: the other alone is to come back.
        let hook = |names: &[&str], on: &str| serde_json::json!({ "matcher": on, "hooks": names.iter().map(|n| serde_json::json!({"type": "command", "command": n})).collect::<Vec<_>>() });
        let own = |start: Vec<serde_json::Value>| OwnHook { start, prompt: vec![] };
        assert_eq!(own(vec![hook(&["a", "b"], "startup"), hook(&["a"], "resume")]).without(&own(vec![hook(&["a", "c"], "startup")])).start, [hook(&["b"], "startup"), hook(&["a"], "resume")]);
        // As a text editor may write it.
        let kept = std::fs::read_to_string(d.join("settings.json.own-hook")).unwrap();
        std::fs::write(d.join("settings.json.own-hook"), format!("\u{feff}{kept}")).unwrap();
        assert_eq!(set_link(&d, None, false), Ok(None));
        assert_eq!(count("mine-orchestration.ps1"), 1);
        // The settings cannot be written: all is as it was, and it is said the next time.
        std::fs::write(d.join("settings.json.own-hook"), "{ bro3").unwrap();
        let read_only = |on: bool| {
            let mut p = std::fs::metadata(&f).unwrap().permissions();
            p.set_readonly(on);
            std::fs::set_permissions(&f, p).unwrap();
        };
        read_only(true);
        let failed = set_link(&d, Some(exe), true);
        read_only(false);
        if failed.is_err() {
            assert!(std::fs::read_to_string(d.join("settings.json.own-hook")).unwrap() == "{ bro3" && !d.join("settings.json.own-hook.broken3").exists());
            assert!(set_link(&d, Some(exe), true).unwrap().unwrap().contains("own-hook.broken3"));
        }
        eprintln!("not writable: {failed:?}");
    }

    #[test]
    fn the_models_a_tool_lists() {
        assert_eq!(agy_models("Fetching available models...\ngemini-4-neon-high\tNeon (High)\ngemini-4-neon-low\tNeon (Low)\ngemini-pro-orchestrator\tO\nbad name\tx\n"), ["gemini-4-neon", "gemini-pro-orchestrator"]);
        assert_eq!(opencode_models("a/b\nnot one\nc/d$(x)\na/b\n"), ["a/b"]);
        assert_eq!(codex_models(r#"{"models":[{"slug":"gpt-7","visibility":"list"},{"slug":"gpt-r","visibility":"hide"},{"slug":"x y"}]}"#), ["gpt-7"]);
        assert!(codex_models("").is_empty());
    }
}
