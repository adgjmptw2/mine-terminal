//! The settings window's 오케스트레이션 page: whether Claude Code is handed these settings (nook::orchestration puts
//! two lines into its settings.json, by a click), who plans, codes, reviews and looks for complaints with which model
//! and how deep, what Jev decides, and when a tool is left alone. What is not on this PC is said beside the choice.
//! A hook of the user's own knows only some of it: only that is offered then, by the earlier names it reads.
//! Looking for the tools and asking them for their models is done off the window's thread.

use super::settings_win::{Field, button, field, srow};
use super::*;
use crate::tracks::{Crew, Part};
use gpui::{AnyElement, App};
use nook::accounts::Vendor;
use nook::config::{Orchestration, default_model};
use nook::orchestration::{self as orch, Link, Tools, tool_label};
use serde_json::Value;

/// What was found on this PC.
#[derive(Clone, Debug, PartialEq)]
struct Found {
    tools: Tools,
    link: Link,
    /// The user's own hook speaks with every prompt, not only as a session begins.
    each: bool,
    /// Claude accounts with a settings.json of their own that does not have the line.
    others: usize,
    /// When settings.toml was last written (UTC, ms).
    since: i64,
}

#[derive(Default)]
pub struct Orch {
    found: Option<Found>,
    /// Being looked up (dropped with a newer one).
    look: Option<gpui::Task<()>>,
    /// Looked up since the window was opened.
    fresh: bool,
    /// The stage whose models are listed, by its model's key.
    picking: Option<&'static str>,
    /// Each tool's models; None: being asked.
    models: HashMap<&'static str, Option<Vec<String>>>,
    /// The name of the model picked is typed.
    typing: bool,
    /// The rules are shown as Claude gets them.
    rules: bool,
    /// Since when (UTC, ms) which choices are in force, as a hook of the user's own sees them.
    since: Vec<(i64, String)>,
}

impl Orch {
    pub fn new(o: &Orchestration) -> Orch {
        Orch { since: vec![(crate::tracks::now_utc(), orch::mark(&orch::of_own_hook(o)))], ..Orch::default() }
    }
}

/// A stage's keys in [orchestration], and the ids of its choices.
struct Stage {
    tool: &'static str,
    model: &'static str,
    effort: &'static str,
    ids: [&'static str; 3],
    /// It can be left out ("안 함").
    none: bool,
}

const PLAN: Stage = Stage { tool: "plan_tool", model: "plan_model", effort: "plan_depth", ids: ["o-pt", "o-pm", "o-pe"], none: false };
const REVIEW: Stage = Stage { tool: "review_tool", model: "review_model", effort: "review_effort", ids: ["o-rt", "o-rm", "o-re"], none: false };
const REVIEW2: Stage = Stage { tool: "review2_tool", model: "review2_model", effort: "review2_effort", ids: ["o-st", "o-sm", "o-se"], none: true };
const CRITIC: Stage = Stage { tool: "critic_tool", model: "critic_model", effort: "critic_effort", ids: ["o-ct", "o-cm", "o-ce"], none: true };

const TOOLS: [(&str, &str); 5] = [("none", "안 함"), ("claude", "Claude"), ("codex", "Codex"), ("agy", "agy"), ("opencode", "OpenCode")];
const CLAUDE: [(&str, &str); 5] = [("auto", "자동"), ("opus", "Opus"), ("sonnet", "Sonnet"), ("haiku", "Haiku"), ("fable", "Fable")];
/// The whole reviewer in one of the earlier names, for a hook of the user's own.
const EARLIER: [(&str, &str); 4] = [("auto", "큰 일만 Codex"), ("astra", "Codex"), ("neon", "agy"), ("astra+neon", "둘 다")];
const EFFORTS: [(&str, &str); 6] = [("auto", "자동"), ("low", "low"), ("medium", "medium"), ("high", "high"), ("xhigh", "xhigh"), ("max", "max")];

/// The user's own Claude Code settings may be read and written: not in a test run without a home of its own.
fn real_home() -> bool {
    crate::smoke::name().is_none() || nook::paths::env("FAKE_CLAUDE_SESSIONS").is_some()
}

/// The tools a test run is told are there (NOOK_SMOKE_TOOLS), whatever is on the PC it runs on.
fn smoke_tools() -> Option<Tools> {
    crate::smoke::name()?;
    Some(named_tools(&nook::paths::env("NOOK_SMOKE_TOOLS")?.to_string_lossy()))
}

fn named_tools(named: &str) -> Tools {
    let has = |t: &str| named.split(',').any(|x| x == t);
    let call = |t: &str| has(t).then(|| t.to_string());
    Tools { codex: call("codex"), agy: call("agy"), opencode: call("opencode"), headroom: call("headroom"), jev_key: has("jev") }
}

fn exe() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}

fn utc_ms(t: std::time::SystemTime) -> i64 {
    t.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// A line of its own under a row, as long as it needs to be.
fn say(text: impl Into<SharedString>) -> AnyElement {
    div().pb(px(6.)).text_size(px(12.)).text_color(hex(c().muted)).child(text.into()).into_any_element()
}

impl Workspace {
    /// Looks again which tools there are and how Claude Code gets the rules.
    pub(super) fn orch_look(&mut self, cx: &mut Context<Self>) {
        if crate::COMPANY {
            return;
        }
        let dirs: Vec<PathBuf> = self.accounts.iter().filter(|a| a.vendor == Vendor::Claude && !a.is_default).map(|a| a.dir.clone()).collect();
        self.orch.look = Some(cx.spawn(async move |ws: WeakEntity<Workspace>, cx: &mut AsyncApp| {
            let found = cx
                .background_executor()
                .spawn(async move {
                    let since = std::fs::metadata(nook::config::path()).and_then(|m| m.modified()).map_or(0, utc_ms);
                    if !real_home() {
                        return Found { tools: Tools::default(), link: Link::No, each: false, others: 0, since };
                    }
                    let exe = exe();
                    let link = orch::link(&Vendor::Claude.default_dir(), &exe);
                    let others = if link == Link::Yes { dirs.iter().filter(|d| orch::link(d, &exe) != Link::Yes).count() } else { 0 };
                    let each = link == Link::Own && orch::own_with_prompts(&Vendor::Claude.default_dir());
                    Found { tools: smoke_tools().unwrap_or_else(Tools::find), link, each, others, since }
                })
                .await;
            let _ = ws.update(cx, |ws, cx| {
                if ws.orch.found.as_ref() != Some(&found) {
                    ws.orch.found = Some(found);
                    ws.tracks_anew();
                    cx.notify();
                }
            });
        }));
    }

    /// The settings were read again: another choice counts from now on.
    pub(super) fn orch_noted(&mut self) {
        let mark = orch::mark(&orch::of_own_hook(&self.config.orchestration));
        if self.orch.since.last().is_some_and(|l| l.1 != mark) {
            self.orch.since.push((crate::tracks::now_utc(), mark));
        }
    }

    /// The session that did `p` works by choices that are others now. Only so with a hook of the user's own,
    /// which speaks as a session begins; mine's tells an open one with its next prompt.
    pub(super) fn orch_behind(&self, p: &Part) -> bool {
        self.orch.found.as_ref().is_some_and(|f| f.link == Link::Own && !f.each) && crate::tracks::behind(&self.orch.since, p)
    }

    /// The choices as whoever tells Claude has them.
    fn orch_now(&self) -> Orchestration {
        let o = &self.config.orchestration;
        if self.orch_own() { orch::of_own_hook(o) } else { o.clone() }
    }

    fn orch_own(&self) -> bool {
        self.orch.found.as_ref().is_some_and(|f| f.link == Link::Own)
    }

    pub(super) fn orch_opened(&mut self) {
        self.orch.fresh = false;
        self.orch.picking = None;
        self.orch.typing = false;
        self.orch.rules = false;
    }

    /// The page is on screen: what it says of this PC is as of now.
    pub(super) fn orch_shown(&mut self, cx: &mut Context<Self>) {
        if !std::mem::replace(&mut self.orch.fresh, true) {
            self.orch_look(cx);
        }
    }

    /// Who has a part of the work, for the sidebar. Not known yet: nobody but who worked.
    pub(super) fn orch_crew(&self) -> Crew {
        self.orch.found.as_ref().map_or(Crew::default(), |f| Crew::of(&self.config.orchestration, &f.tools, &f.link, f.since))
    }

    /// Hands Claude Code the settings from now on (or no more). `own`: instead of a hook of the user's own.
    pub fn orch_connect(&mut self, on: bool, own: bool, cx: &mut Context<Self>) {
        if !real_home() {
            return;
        }
        let exe = exe();
        match orch::set_link(&Vendor::Claude.default_dir(), on.then_some(exe.as_path()), own) {
            Err(e) => self.notice(e, cx),
            Ok(besides) => {
                // The accounts whose settings mine shares get it (or lose it) now, not at their next tab.
                self.accounts.iter().filter(|a| a.vendor == Vendor::Claude).for_each(accounts::provision);
                if let Some(besides) = besides {
                    self.notice(besides, cx);
                }
            }
        }
        self.orch_look(cx);
    }

    /// `values` of [orchestration], saved together.
    pub fn orch_save(&mut self, values: &[(&'static str, String)], window: &mut Window, cx: &mut Context<Self>) {
        let values: Vec<(&str, Value)> = values.iter().map(|(k, v)| (*k, Value::from(v.as_str()))).collect();
        self.save_settings_values("orchestration", &values, window, cx);
    }

    /// Opens (or closes) the list of `tool`'s models under the stage with the model key `key`.
    fn orch_pick(&mut self, key: &'static str, tool: &'static str, cx: &mut Context<Self>) {
        self.orch.picking = if self.orch.picking == Some(key) { None } else { Some(key) };
        self.orch.typing = false;
        cx.notify();
        // Asked once; a list that did not come is asked for again.
        let known = self.orch.models.get(tool).is_some_and(|m| m.as_ref().is_none_or(|m| !m.is_empty()));
        if self.orch.picking.is_none() || tool == "claude" || known || !real_home() {
            return;
        }
        self.orch.models.insert(tool, None);
        cx.spawn(async move |ws: WeakEntity<Workspace>, cx: &mut AsyncApp| {
            let list = cx.background_executor().spawn(async move { orch::models(tool) }).await;
            let _ = ws.update(cx, |ws, cx| {
                ws.orch.models.insert(tool, Some(list));
                cx.notify();
            });
        })
        .detach();
    }

    /// The model picked was typed: its list closes (the keyboard only left the field: it stays as it is, or a click
    /// would find another row under it).
    pub(super) fn orch_typed(&mut self, cx: &mut Context<Self>) {
        self.orch.picking = None;
        self.orch.typing = false;
        cx.notify();
    }

    /// How Claude Code gets the rules, once it was looked up: for smokes.
    pub fn orch_state(&self) -> Option<Link> {
        self.orch.found.as_ref().map(|f| f.link.clone())
    }

    /// The list of `tool`'s models under a stage, with these in it: for smokes (no tool is asked).
    pub fn orch_show_models(&mut self, key: &'static str, tool: &'static str, models: &[&str], cx: &mut Context<Self>) {
        self.orch.models.insert(tool, Some(models.iter().map(|m| m.to_string()).collect()));
        (self.orch.picking, self.orch.typing) = (Some(key), false);
        cx.notify();
    }

    /// As on a PC with only these tools: for smokes.
    pub fn orch_show_tools(&mut self, named: &str, cx: &mut Context<Self>) {
        if let Some(f) = self.orch.found.as_mut() {
            f.tools = named_tools(named);
        }
        self.tracks_anew();
        cx.notify();
    }

    fn orch_value(&self, key: &str) -> String {
        serde_json::to_value(self.orch_now()).ok().and_then(|v| v.get(key).and_then(Value::as_str).map(str::to_string)).unwrap_or_default()
    }

    /// The model in force, a button that lists what `tool` has under it; at the list's end one's own to type.
    fn model_row(&self, key: &'static str, tool: &'static str, id: &'static str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let open = self.orch.picking == Some(key);
        let now = self.orch_value(key);
        // The first of the list: nothing said.
        let (none, first) = match key {
            "coder" => ("auto", "자동"),
            "chat_model" => ("", "알아서 고름"),
            _ => ("", "도구가 고름"),
        };
        let shown = |m: &str| match CLAUDE.iter().find(|x| tool == "claude" && x.0 == m) {
            _ if m == none => first.to_string(),
            Some(c) => c.1.to_string(),
            None => m.to_string(),
        };
        let pick = button(id, format!("{}  {}", shown(&now), if open { "▾" } else { "▸" }), true).on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| {
            ws.settings_control(window, cx);
            ws.orch_pick(key, tool, cx);
        }));
        let mut rows = vec![srow("모델", None, vec![pick.into_any_element()])];
        if !open {
            return rows;
        }
        let found: Vec<String> = match self.orch.models.get(tool) {
            _ if tool == "claude" => CLAUDE[1..].iter().map(|c| c.0.to_string()).collect(),
            Some(Some(l)) => l.clone(),
            _ => vec![],
        };
        let asked = tool != "claude" && self.orch.models.get(tool).is_some_and(|m| m.is_none());
        let failed = tool != "claude" && !asked && found.is_empty();
        let typing = tool != "claude" && (self.orch.typing || failed);
        let line = |i: usize, on: bool, label: String| {
            div()
                .id(SharedString::from(format!("{id}-{i}")))
                .flex_none()
                .h(px(28.))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded(px(8.))
                .text_color(hex(if on { c().fg } else { c().fg2 }))
                .when(on, |d| d.bg(hex(c().surface_sel)).font_weight(FontWeight::SEMIBOLD))
                .hover(|s| s.bg(ink(0.05)))
                .child(label)
        };
        // Claude has no "the tool chooses" but where the settings leave it open.
        let open_end = (tool != "claude" || key == "coder").then(|| none.to_string());
        let mut all: Vec<AnyElement> = Vec::new();
        for (i, m) in open_end.into_iter().chain(found).enumerate() {
            let choose = cx.listener({
                let m = m.clone();
                move |ws: &mut Workspace, _: &ClickEvent, window: &mut Window, cx: &mut Context<Workspace>| {
                    ws.settings_control(window, cx);
                    ws.orch.picking = None;
                    ws.orch_save(&[(key, m.clone())], window, cx);
                }
            });
            all.push(line(i, m == now, shown(&m)).on_click(choose).into_any_element());
        }
        if asked {
            all.push(div().px(px(10.)).py(px(5.)).text_color(hex(c().muted)).child("모델을 찾는 중…").into_any_element());
        }
        if tool != "claude" && !typing {
            let write = cx.listener(move |ws: &mut Workspace, _: &ClickEvent, window: &mut Window, cx: &mut Context<Workspace>| {
                ws.settings_control(window, cx);
                ws.orch.typing = true;
                if let Some(input) = ws.field_input(Field::Model(key)) {
                    window.focus(&input.read(cx).focus_handle().clone(), cx);
                }
                cx.notify();
            });
            all.push(line(9999, false, "직접 적기".into()).on_click(write).into_any_element());
        }
        rows.push(div().id(SharedString::from(format!("{id}-list"))).max_h(px(190.)).overflow_y_scroll().flex().flex_col().mb(px(6.)).p(px(4.)).rounded(px(10.)).bg(hex(c().high)).text_size(px(12.)).children(all).into_any_element());
        if let Some(input) = self.field_input(Field::Model(key)).filter(|_| typing) {
            let example = match tool {
                "codex" => "예: gpt-6.3-astra. 적고 Enter",
                "agy" => "예: gemini-4-neon. 적고 Enter",
                _ => "예: 제공자/모델. 적고 Enter",
            };
            if failed {
                rows.push(say("모델 목록을 받지 못했어요. 이름을 적어 주세요."));
            }
            rows.push(srow("직접 적기", Some(example.into()), vec![field(input)]));
        }
        rows
    }

    /// Who does a stage: the tool, its model, how deep.
    fn stage_rows(&self, st: &Stage, label: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (tool, model, effort) = (self.orch_value(st.tool), self.orch_value(st.model), self.orch_value(st.effort));
        let found = self.orch.found.as_ref();
        let (tool_key, model_key) = (st.tool, st.model);
        let options = if st.none { &TOOLS[..] } else { &TOOLS[1..] };
        let choose = self.seg_with(st.ids[0], tool.clone(), options, cx, move |ws, v, window, cx| {
            if ws.orch_value(tool_key) != v {
                ws.orch.picking = None;
                // Its model with it: the other tool's means nothing to this one.
                ws.orch_save(&[(tool_key, v.into()), (model_key, default_model(v).into())], window, cx);
            }
        });
        let mut rows = vec![srow(label.to_string(), None, vec![choose])];
        let Some(tool) = TOOLS[1..].iter().map(|t| t.0).find(|t| *t == tool) else { return rows };
        if found.is_some_and(|f| !f.tools.has(tool)) {
            let instead = if st.tool == "review2_tool" { "이 검수는 건너뛰어요" } else { "Claude가 대신해요" };
            rows.push(say(format!("{}를 이 PC에서 찾지 못했어요. {instead}.", tool_label(tool))));
        }
        rows.extend(self.model_row(st.model, tool, st.ids[1], cx));
        // Some names say how deep already.
        if orch::said_by_name(tool, &model).is_some() {
            rows.push(srow("추론", Some("모델 이름에 들어 있음".into()), vec![]));
        } else if tool == "opencode" && model.is_empty() {
            rows.push(srow("추론", Some("모델을 고르면 정할 수 있음".into()), vec![]));
        } else {
            // agy has no "max": the deepest it has is what it is asked for.
            let options = if tool == "agy" { &EFFORTS[..5] } else { &EFFORTS[..] };
            let effort = if tool == "agy" && effort == "max" { "xhigh".into() } else { effort };
            rows.push(srow("추론", None, vec![self.sseg(st.ids[2], "orchestration", st.effort, effort, options, cx)]));
        }
        rows
    }

    /// Whether Claude Code is handed all this, and what is on this PC.
    fn link_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(f) = self.orch.found.as_ref() else { return vec![srow("Claude Code", Some("확인하는 중…".into()), vec![])] };
        let act = |id: &'static str, label: &'static str, on: bool, own: bool, cx: &mut Context<Self>| {
            button(id, label, true)
                .on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| {
                    ws.settings_control(window, cx);
                    ws.orch_connect(on, own, cx);
                }))
                .into_any_element()
        };
        let (state, about, buttons) = match f.link {
            Link::No => ("연결 안 됨", "아래에서 고른 것을 아직 Claude가 몰라요. 연결하면 Claude Code 설정에 두 줄이 들어가고, 언제든 끊을 수 있어요.", vec![act("o-link", "연결하기", true, false, cx)]),
            Link::Yes => ("연결됨", "mine에서 켠 Claude가 아래에서 고른 대로 일해요. 바꾸면 켜 둔 Claude에도 다음 말부터 전해져요.", vec![act("o-unlink", "연결 끊기", false, false, cx)]),
            Link::Moved => ("다시 연결해야 함", "mine을 옮겼거나 새 판으로 바꿨어요. 다시 연결하면 켜 둔 Claude에도 바뀐 설정이 전해져요.", vec![act("o-link", "다시 연결", true, false, cx), act("o-unlink", "연결 끊기", false, false, cx)]),
            Link::Own => (
                "직접 만든 훅을 쓰는 중",
                if f.each { "그 훅이 아는 것만 아래에 있어요. 기획 도구, 사용자 눈으로 점검, Jev, 한도까지 고르려면 이 설정으로 바꾸세요. 연결을 끊으면 다시 그 훅을 써요." } else { "그 훅이 아는 것만 아래에 있어요. 바꾼 것은 새로 켜거나 /clear한 Claude부터예요. 기획 도구, 사용자 눈으로 점검, Jev, 한도까지 고르려면 이 설정으로 바꾸세요. 연결을 끊으면 다시 그 훅을 써요." },
                vec![act("o-link", "이 설정으로 바꾸기", true, true, cx)],
            ),
            Link::Broken => ("확인하지 못함", "Claude Code 설정 파일을 읽지 못해 손대지 않아요.", vec![]),
        };
        let mut rows = vec![srow("Claude Code", Some(state.into()), buttons), say(about)];
        if f.link != Link::No {
            rows.push(say("Claude에게 하는 부탁이라 가끔 어길 수 있어요. 실제로 누가 일했는지는 왼쪽 아래 표시에 나와요."));
        }
        if f.others > 0 {
            rows.push(say(format!("설정을 따로 쓰는 Claude 계정 {}개에는 들어가지 않았어요.", f.others)));
        }
        let there: Vec<&str> = TOOLS[1..].iter().filter(|t| f.tools.has(t.0)).map(|t| t.1).chain(f.tools.headroom.as_ref().map(|_| "headroom")).collect();
        let fitted = if f.link == Link::Own { vec![] } else { orch::fitted(&self.config.orchestration, &f.tools) };
        let fit = (!fitted.is_empty()).then(|| {
            button("o-fit", "있는 도구로 맞추기", true)
                .on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| {
                    ws.settings_control(window, cx);
                    ws.orch.picking = None;
                    ws.orch_save(&fitted, window, cx);
                }))
                .into_any_element()
        });
        rows.push(srow("이 PC에 있는 도구", Some(there.join(" · ")), fit.into_iter().collect()));
        if f.link != Link::Own {
            let open = self.orch.rules;
            rows.push(srow("Claude가 받는 말", None, vec![button("o-rules", if open { "접기" } else { "보기" }, true)
                .on_click(cx.listener(|ws, _: &ClickEvent, window, cx| {
                    ws.settings_control(window, cx);
                    ws.orch.rules = !ws.orch.rules;
                    cx.notify();
                }))
                .into_any_element()]));
            if open {
                let text = orch::rules(&self.config.orchestration, &f.tools);
                rows.push(div().id("o-rules-text").max_h(px(240.)).overflow_y_scroll().mb(px(6.)).p(px(10.)).rounded(px(10.)).bg(hex(c().high)).text_size(px(12.)).text_color(hex(c().fg2)).child(text).into_any_element());
            }
        }
        rows
    }

    /// Windows' own window for the user's environment variables.
    fn open_variables(&mut self, cx: &mut Context<Self>) {
        use std::os::windows::process::CommandExt;
        let dir = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| "C:\\Windows".into()).join("System32");
        // (No console window; not waited for.)
        if std::process::Command::new(dir.join("rundll32.exe")).arg("sysdm.cpl,EditEnvironmentVariables").creation_flags(0x0800_0000).spawn().is_err() {
            self.notice("환경 변수 창을 열지 못했어요. 시작 메뉴에서 ‘환경 변수’를 찾아 주세요.", cx);
        }
    }

    pub(super) fn section_orchestration(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        const SEC: &str = "orchestration";
        let (own, o) = (self.orch_own(), self.orch_now());
        let tools = self.orch.found.as_ref().map(|f| f.tools.clone());
        let step = |key: &'static str, now: u32, by: i64, min: i64, max: i64| move |ws: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>| {
            ws.save_settings_values(SEC, &[(key, Value::from((now as i64 + by).clamp(min, max)))], window, cx);
        };
        let percent = |id: &'static str, key: &'static str, now: u32, cx: &mut Context<Self>| self.stepper(id, format!("{now}%"), step(key, now, -5, 10, 100), step(key, now, 5, 10, 100), cx);
        let modes: &[(&str, &str)] = &[("auto", "큰 일만"), ("always", "항상"), ("never", "안 함")];

        let mut plan = vec![srow("언제", None, vec![self.sseg("o-plan", SEC, "plan_mode", o.plan_mode.clone(), modes, cx)])];
        if own {
            plan.push(srow("추론", None, vec![self.sseg("o-pe", SEC, "plan_depth", o.plan_depth.clone(), &EFFORTS[..5], cx)]));
        } else if o.plan_mode != "never" {
            plan.extend(self.stage_rows(&PLAN, "누가", cx));
        }
        let rounds = |cx: &mut Context<Self>| srow("고치기 최대 횟수", None, vec![self.stepper("o-rounds", o.max_fix_rounds.to_string(), step("max_fix_rounds", o.max_fix_rounds, -1, 1, 3), step("max_fix_rounds", o.max_fix_rounds, 1, 1, 3), cx)]);
        let light = |cx: &mut Context<Self>| srow("사소한 변경은 가벼운 모델로", None, vec![self.sswitch(SEC, "allow_carbon", o.allow_carbon, cx)]);
        let mut review = Vec::new();
        if own {
            review.push(srow("누가", None, vec![self.sseg("o-early", SEC, "review", o.review.clone(), &EARLIER, cx)]));
            if o.review != "neon" {
                review.extend(self.model_row("astra_model", "codex", "o-am", cx));
                review.push(srow("추론", None, vec![self.sseg("o-ae", SEC, "astra_effort", o.astra_effort.clone(), &EFFORTS[1..], cx)]));
            }
            review.extend([light(cx), rounds(cx)]);
        } else {
            review.push(srow("언제", None, vec![self.sseg("o-review", SEC, "review_mode", o.review_mode.clone(), modes, cx)]));
        }
        if !own && o.review_mode != "never" {
            review.extend(self.stage_rows(&REVIEW, "누가", cx));
            if o.review_mode == "auto" {
                review.push(light(cx));
            }
            review.extend(self.stage_rows(&REVIEW2, "한 번 더", cx));
            review.push(rounds(cx));
        }
        let lacks_headroom = o.use_jev && tools.as_ref().is_some_and(|t| t.headroom.is_none());
        let lacks_key = o.use_jev && !lacks_headroom && tools.as_ref().is_some_and(|t| !t.jev_key);
        let jev = match &tools {
            _ if !o.use_jev => "‘자동’은 Claude가 일의 크기를 보고 정해요.",
            None => "확인하는 중…",
            _ if lacks_headroom => "지금은 Claude가 일의 크기를 보고 정해요. Jev에게 맡기려면 Headroom(사용량을 재는 프로그램)이 있어야 해요. 설치하고 mine을 껐다 켜 주세요.",
            _ if lacks_key => "지금은 Claude가 일의 크기를 보고 정해요. Jev에게 맡기려면 OpenCode 키가 있어야 해요. ① 키를 만들고 ② 윈도우 환경 변수에 이름은 OPENCODE_API_KEY, 값은 그 키로 넣고 ③ mine을 껐다 켜 주세요.",
            Some(t) if !orch::asks_jev(&o, t) => "‘자동’이나 ‘큰 일만’으로 둔 것이 없어서 지금은 정할 것이 없어요.",
            _ => "‘자동’과 ‘큰 일만’으로 둔 것을 일마다 Jev가 정해요. 할 일을 한두 문장으로 줄여 Jev에게 보내요.",
        };
        let mut judge = vec![srow("Jev에게 맡기기", None, vec![self.sswitch(SEC, "use_jev", o.use_jev, cx)]), say(jev)];
        let web = |id: &'static str, label: &'static str, url: &'static str| button(id, label, true).on_click(move |_: &ClickEvent, _: &mut Window, cx: &mut App| cx.open_url(url)).into_any_element();
        if lacks_headroom {
            judge.push(srow("Headroom", None, vec![web("o-headroom", "받는 곳 열기", "https://github.com/adgjmptw2/headroom")]));
        } else if lacks_key {
            let vars = button("o-vars", "환경 변수 열기", true).on_click(cx.listener(|ws, _: &ClickEvent, _, cx| ws.open_variables(cx))).into_any_element();
            judge.push(srow("OpenCode 키", None, vec![web("o-key", "키 만드는 곳 열기", "https://opencode.ai/auth"), vars]));
        }
        judge.push(srow(if o.use_jev { "Jev가 못 정했을 때 추론" } else { "크거나 위험한 일의 추론" }, None, vec![self.sseg("o-unsure", SEC, "jev_unsure", o.jev_unsure.clone(), &EFFORTS[1..], cx)]));
        let mut limit = vec![
            srow("주간", None, vec![percent("o-week", "max_weekly", o.max_weekly, cx)]),
            srow("Codex 주간", None, vec![percent("o-cweek", "max_weekly_codex", o.max_weekly_codex, cx)]),
            srow("5시간", None, vec![percent("o-five", "max_five_hour", o.max_five_hour, cx)]),
            srow("넘으면", None, vec![self.sseg("o-over", SEC, "over_limit", o.over_limit.clone(), &[("other", "다른 도구"), ("claude", "Claude"), ("ask", "물어보기")], cx)]),
        ];
        if tools.as_ref().is_some_and(|t| t.headroom.is_none()) {
            limit.insert(0, say("headroom이 없어서 미리 알 수는 없어요. 도구가 한도 때문에 멈추면 아래 ‘넘으면’대로 해요."));
        }
        let mut chat = vec![srow("AI들의 대화", Some("OpenCode가 연결됐을 때만".into()), vec![self.sswitch(SEC, "progress_chat", o.progress_chat, cx)])];
        chat.extend(self.model_row("chat_model", "opencode", "o-chat", cx));
        // (A hook of the user's own knows Opus, and otherwise lets Claude see.)
        let mut code = if own { vec![srow("모델", None, vec![self.sseg("o-coder", SEC, "coder", o.coder.clone(), &CLAUDE[..2], cx)])] } else { self.model_row("coder", "claude", "o-coder", cx) };
        code.push(srow("추론", None, vec![self.sseg("o-cdepth", SEC, "code_effort", o.code_effort.clone(), &EFFORTS, cx)]));
        code.push(say("Claude가 코딩을 서브에이전트에게 맡길 때 쓰여요. 대화 중인 Claude의 모델과 추론은 Claude Code에서 바꿔요."));
        let mut cards = vec![self.settings_card(Some("연결"), self.link_rows(cx)), self.settings_card(Some("기획"), plan), self.settings_card(Some("코딩"), code), self.settings_card(Some("검수"), review)];
        if !own {
            cards.extend([
                self.settings_card(Some("사용자 눈으로 점검"), self.stage_rows(&CRITIC, "누가", cx)),
                self.settings_card(Some("자동 판단"), judge),
                self.settings_card(Some("한도: 이만큼 쓰면 쉬게 하기"), limit),
            ]);
        }
        cards.extend([
            self.settings_card(Some("단톡방"), chat),
            self.settings_card(
                Some("왼쪽 아래 표시"),
                vec![
                    srow("누가 언제 일했는지 보이기", Some("펼친 사이드바 아래쪽".into()), vec![self.sswitch(SEC, "show_tracks", o.show_tracks, cx)]),
                    srow("모양", None, vec![self.sseg("o-tracks", SEC, "tracks_style", o.tracks_style.clone(), &[("today", "오늘 + 최근 15분"), ("one", "한 줄로 모으기")], cx)]),
                ],
            ),
        ]);
        cards
    }
}
