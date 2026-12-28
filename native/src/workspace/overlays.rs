//! What is drawn over the panes (mine's ui/overlays.js and ui/toasts.js): the pane's right-click menu and the ▾ list
//! of tabs out of sight, a question box (closing a tab of several panes, the window with several), the shortcut
//! list (Ctrl+Shift+/), and notices in the bottom-right corner (three at most, gone after 7 s).

use std::time::{Duration, Instant};

use super::*;
use gpui::{AnyElement, ClipboardItem, Point, deferred, anchored};

const MAX_TOASTS: usize = 3;
/// The right button's release picks a row only this far from where the menu was opened and this long after: the
/// release of the press that opened it never does, even where the menu flipped round the pointer (Astra 12/14).
const RELEASE_MOVE: f32 = 10.;
const RELEASE_AFTER: Duration = Duration::from_millis(250);
const TOAST_FOR: Duration = Duration::from_secs(7);

/// mine's raised look (menus, dialogs, the find bar, notices): a hairline border and a deep shadow.
pub(super) fn raised() -> Vec<BoxShadow> {
    // Glass: its rim inside instead of the border (mine's glass rule for floating chrome).
    if let Some(rim) = c().rim() {
        return vec![rim, BoxShadow { color: c().shadow_modal(), offset: point(px(0.), px(8.)), blur_radius: px(32.), spread_radius: px(0.), inset: false }];
    }
    vec![
        BoxShadow { color: hex(c().border), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(1.), inset: false },
        BoxShadow { color: c().shadow_modal(), offset: point(px(0.), px(8.)), blur_radius: px(32.), spread_radius: px(0.), inset: false },
    ]
}

#[derive(Clone)]
enum Act {
    Copy(PaneId),
    Paste(PaneId),
    Find(PaneId),
    Split(PaneId, Dir),
    Recent(PaneId),
    Reset(PaneId),
    Close(PaneId),
    Show(u32),
    WsOpen(String),
    WsRename(String),
    WsCopyPath(String),
    WsClose(String),
    /// The account menu's rows.
    Account(nook::accounts::Vendor, String),
    AddAccount(nook::accounts::Vendor),
    NewTab,
    /// Claude's /limit-reset in a new tab of that account; one of a Codex account's GPT resets (asked first).
    ClaudeReset(String),
    UseReset(String),
    /// 복사 on a chat bubble: its text.
    CopyText(String),
}

/// The rows the account menu is built from (accounts.rs).
pub(super) enum MenuItem {
    Sep,
    Header(String),
    Pick(String, nook::accounts::Vendor, String),
    Add(String, nook::accounts::Vendor),
    NewTab(String, String),
    /// (label, Claude account)
    ClaudeReset(String, String),
    /// (label, Codex account, enabled)
    UseReset(String, String, bool),
}

enum Item {
    Sep,
    /// A muted title row (not a choice).
    Header(String),
    Row { label: String, keys: String, enabled: bool, act: Act },
}

pub(super) struct Menu {
    /// Which opening this is: rows drawn for an earlier menu (still hit until the next frame) do nothing.
    generation: u64,
    at: Point<Pixels>,
    opened: Instant,
    /// The pane it was opened on (it goes with the pane).
    owner: Option<PaneId>,
    items: Vec<Item>,
    /// Closing it gives the keyboard back to the pane (the pane menu; the tab list leaves it).
    refocus: bool,
    /// The list of tabs that do not fit ("▾ N", which also closes it).
    pub(super) from_more: bool,
}

pub(super) enum Then {
    CloseTab(u32),
    /// The window, with what its panes would leave running (ended too when that was chosen).
    CloseWindow(super::programs::Left),
    /// Programs of this pane from its list (programs.rs).
    EndPrograms(PaneId, Vec<nook::procs::Pick>),
    /// Take a workspace out of the list, its tabs closed.
    CloseWs(String),
    /// A multi-line paste into this pane, asked first (confirm_multiline_paste).
    Paste(PaneId, String),
    /// One of this Codex account's GPT resets (usage.rs): its name and folder when asked.
    UseReset(String, std::path::PathBuf),
}

pub(super) enum Modal {
    /// `detail`: a few lines shown in a box under the question (the paste's first lines). `also`: a third button, a yes
    /// that does more.
    Confirm { text: String, detail: Option<String>, ok: &'static str, also: Option<&'static str>, then: Then },
    /// A question with a text box (mine's promptBox): Enter or OK answers with the text.
    Prompt { title: &'static str, ok: &'static str, input: Entity<crate::text_input::TextInput>, then: super::spaces::Prompted, _sub: Subscription },
}

/// A question's buttons, left to right.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Choice {
    No,
    Also,
    Yes,
}

/// The menu's rows (label, enabled), the question box ("shortcuts" or its text), the notices.
pub type Overlays = (Option<Vec<(String, bool)>>, Option<String>, Vec<String>);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ToastKind {
    /// A setting that could not be used, a limit reached (mine's "warn").
    Warn,
    /// An agent asks (mine's "agent-wait").
    Wait,
    /// An agent finished (mine's "agent-done").
    Done,
    /// Just saying what happened (mine's notice kind "").
    Plain,
}

pub(super) struct Toast {
    id: u32,
    body: String,
    kind: ToastKind,
    title: Option<String>,
    /// An agent's notice: its logo, and 보기 / 나중에 for its pane.
    agent: Option<nook::agents::Kind>,
    owner: Option<PaneId>,
    /// What a closed pane left running: 끝내기 / 그대로 두기 for it.
    left: Option<std::sync::Arc<super::programs::Left>>,
}

impl Toast {
    pub(super) fn left(title: String, body: String, left: std::sync::Arc<super::programs::Left>) -> Toast {
        Toast { id: 0, body, kind: ToastKind::Plain, title: Some(title), agent: None, owner: None, left: Some(left) }
    }

    pub(super) fn agent(agent: nook::agents::Kind, title: String, body: String, kind: ToastKind, owner: PaneId) -> Toast {
        Toast { id: 0, body, kind, title: Some(title), agent: Some(agent), owner: Some(owner), left: None }
    }
}



impl Workspace {
    /// A notice in the bottom-right corner (a setting that could not be used, a limit reached).
    pub fn notice(&mut self, body: impl Into<String>, cx: &mut Context<Self>) {
        self.notice_as(body, ToastKind::Warn, cx);
    }

    pub(super) fn notice_as(&mut self, body: impl Into<String>, kind: ToastKind, cx: &mut Context<Self>) {
        let t = Toast { id: 0, body: body.into(), kind, title: None, agent: None, owner: None, left: None };
        self.toast(t, TOAST_FOR, cx);
    }

    /// A notice card for `wait` (three at most: the oldest goes).
    pub(super) fn toast(&mut self, mut t: Toast, wait: Duration, cx: &mut Context<Self>) {
        while self.toasts.len() >= MAX_TOASTS {
            self.toasts.remove(0);
        }
        let id = self.next_toast;
        self.next_toast += 1;
        t.id = id;
        self.toasts.push(t);
        cx.spawn(async move |ws: WeakEntity<Workspace>, cx: &mut AsyncApp| {
            cx.background_executor().timer(wait).await;
            let _ = ws.update(cx, |ws, cx| {
                ws.toasts.retain(|t| t.id != id);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// A menu of account rows at `at` (it goes back to the pane when closed).
    pub(super) fn open_menu_items(&mut self, at: Point<Pixels>, rows: Vec<MenuItem>, cx: &mut Context<Self>) {
        let items = rows
            .into_iter()
            .map(|r| match r {
                MenuItem::Sep => Item::Sep,
                MenuItem::Header(t) => Item::Header(t),
                MenuItem::Pick(label, v, name) => Item::Row { label, keys: String::new(), enabled: true, act: Act::Account(v, name) },
                MenuItem::Add(label, v) => Item::Row { label, keys: String::new(), enabled: true, act: Act::AddAccount(v) },
                MenuItem::NewTab(label, keys) => Item::Row { label, keys, enabled: true, act: Act::NewTab },
                MenuItem::ClaudeReset(label, name) => Item::Row { label, keys: String::new(), enabled: true, act: Act::ClaudeReset(name) },
                MenuItem::UseReset(label, name, enabled) => Item::Row { label, keys: String::new(), enabled, act: Act::UseReset(name) },
            })
            .collect();
        self.menu_generation += 1;
        self.menu = Some(Menu { generation: self.menu_generation, at, opened: Instant::now(), owner: None, items, refocus: true, from_more: false });
        cx.notify();
    }

    /// A bubble's menu: 복사 (the keyboard stays where it is).
    pub(super) fn open_copy_menu(&mut self, at: Point<Pixels>, text: String, cx: &mut Context<Self>) {
        let label = crate::keymap::ACTIONS.iter().find(|(k, _)| *k == "copy").map_or("복사", |(_, l)| l).to_string();
        let items = vec![Item::Row { label, keys: String::new(), enabled: true, act: Act::CopyText(text) }];
        self.menu_generation += 1;
        self.menu = Some(Menu { generation: self.menu_generation, at, opened: Instant::now(), owner: None, items, refocus: false, from_more: false });
        cx.notify();
    }

    /// The notice about pane `id` (its agent's), if one shows.
    pub(super) fn dismiss_toast_of(&mut self, id: PaneId, cx: &mut Context<Self>) {
        let before = self.toasts.len();
        self.toasts.retain(|t| t.owner != Some(id));
        if self.toasts.len() != before {
            cx.notify();
        }
    }

    fn close_toast(&mut self, id: u32, cx: &mut Context<Self>) {
        self.toasts.retain(|t| t.id != id);
        cx.notify();
    }

    /// The pane's right-click menu at `at` (mine's paneMenu).
    pub fn pane_menu(&mut self, id: PaneId, at: Point<Pixels>, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.panes.get(&id) else { return };
        let selected = p.view.read(cx).has_selection();
        // Each row with the first key set for it in [keys] (none: no key shown).
        let row = |label: &str, action: &str, enabled: bool, act: Act| {
            let keys = self.keymap.working(action).into_iter().next().unwrap_or_default();
            Item::Row { label: label.into(), keys, enabled, act }
        };
        let items = vec![
            row("복사", "copy", selected, Act::Copy(id)),
            row("붙여넣기", "paste", true, Act::Paste(id)),
            row("찾기", "find", true, Act::Find(id)),
            Item::Sep,
            row("오른쪽으로 분할", "split-right", true, Act::Split(id, Dir::Row)),
            row("아래로 분할", "split-down", true, Act::Split(id, Dir::Col)),
            Item::Sep,
            row("최근 출력 복사", "", true, Act::Recent(id)),
            row("터미널 초기화", "reset-terminal", true, Act::Reset(id)),
            Item::Sep,
            row("칸 닫기", "close-pane", true, Act::Close(id)),
        ];
        self.menu_generation += 1;
        let generation = self.menu_generation;
        self.menu = Some(Menu { generation, at, opened: Instant::now(), owner: Some(id), items, refocus: true, from_more: false });
        cx.notify();
    }

    /// A workspace's menu (right click on it in the sidebar or on home; mine's wsMenu).
    pub(super) fn ws_menu(&mut self, id: &str, at: Point<Pixels>, cx: &mut Context<Self>) {
        let row = |label: &str, enabled: bool, act: Act| Item::Row { label: label.into(), keys: String::new(), enabled, act };
        let items = vec![
            row("이 작업 공간 열기", true, Act::WsOpen(id.into())),
            row("이름 바꾸기", true, Act::WsRename(id.into())),
            row("폴더 경로 복사", true, Act::WsCopyPath(id.into())),
            Item::Sep,
            row("목록에서 빼기", self.spaces.len() > 1, Act::WsClose(id.into())),
        ];
        self.menu_generation += 1;
        self.menu = Some(Menu { generation: self.menu_generation, at, opened: Instant::now(), owner: None, items, refocus: true, from_more: false });
        cx.notify();
    }

    /// "▾ N": the tabs out of sight, to pick one.
    pub fn tabs_menu(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(b) = self.more_box.get() else { return };
        let boxes = self.tab_boxes.borrow();
        let items: Vec<Item> = self
            .tabs
            .iter()
            .filter(|t| t.ws == self.active_ws && !boxes.contains_key(&t.id))
            .map(|t| Item::Row { label: self.tab_title(t), keys: String::new(), enabled: true, act: Act::Show(t.id) })
            .collect();
        drop(boxes);
        // Open already: "▾ N" closes it.
        if self.menu.as_ref().is_some_and(|m| m.from_more) {
            self.menu = None;
            return cx.notify();
        }
        if !items.is_empty() {
            self.menu_generation += 1;
            let generation = self.menu_generation;
            let at = point(b.left(), b.bottom() + px(4.));
            self.menu = Some(Menu { generation, at, opened: Instant::now(), owner: None, items, refocus: false, from_more: true });
            cx.notify();
        }
    }

    /// Pane `id` is going: its menu goes too.
    pub(super) fn drop_menu_of(&mut self, id: PaneId) {
        if self.menu.as_ref().is_some_and(|m| m.owner == Some(id)) {
            self.menu = None;
        }
    }

    pub(super) fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(m) = self.menu.take() {
            if m.refocus {
                self.focus_active(window, cx);
            }
            cx.notify();
        }
    }

    /// A row of menu `generation` was chosen; nothing if that menu is not the one open (closed or replaced).
    fn pick(&mut self, generation: u64, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.as_ref().is_none_or(|m| m.generation != generation) {
            return;
        }
        self.menu = None;
        cx.notify();
        // Each names its pane or tab, which may have gone while the menu was open: then nothing happens.
        match act {
            Act::Copy(id) => {
                if let Some(v) = self.view(id) {
                    v.update(cx, |v, cx| v.copy(cx));
                }
            }
            Act::Paste(id) => {
                if let Some(v) = self.view(id) {
                    v.update(cx, |v, cx| v.paste(cx));
                }
            }
            Act::Find(id) => return self.open_find(id, window, cx),
            Act::Split(id, dir) => {
                if let Some(tab) = self.panes.get(&id).map(|p| p.tab) {
                    self.split_pane(tab, id, dir, window, cx);
                    return;
                }
            }
            Act::Recent(id) => {
                if let Some(e) = self.engine(id) {
                    cx.write_to_clipboard(ClipboardItem::new_string(e.recent_text(200)));
                }
            }
            Act::Reset(id) => self.reset_pane(id, cx),
            Act::Close(id) => return self.close_pane(id, window, cx),
            Act::Show(tab) => return self.activate_id(tab, window, cx),
            Act::WsOpen(id) => return self.switch_ws(&id, window, cx),
            Act::WsRename(id) => return self.ask_rename_ws(&id, window, cx),
            Act::WsCopyPath(id) => self.copy_ws_path(&id, cx),
            Act::WsClose(id) => return self.ask_close_ws(&id, window, cx),
            Act::Account(v, name) => self.select_account(v, &name, window, cx),
            Act::AddAccount(v) => return self.ask_add_account(v, window, cx),
            Act::ClaudeReset(name) => return self.claude_limit_reset(&name, window, cx),
            Act::UseReset(name) => return self.ask_use_reset(&name, window, cx),
            Act::NewTab => {
                self.new_tab(window, cx);
                return;
            }
            Act::CopyText(t) => {
                cx.write_to_clipboard(ClipboardItem::new_string(t));
                return;
            }
        }
        self.focus_active(window, cx);
    }

    /// Closes tab `tab_id`, asking first when it has more than one pane (its ✕, a middle click; mine's closeTab).
    pub fn ask_close_tab(&mut self, tab_id: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.tab_index(tab_id) else { return };
        let n = self.tabs[i].root.pane_ids().len();
        if n > 1 {
            let text = format!("칸 {n}개가 있는 탭을 닫을까요?");
            self.open_modal(Modal::Confirm { text, detail: None, ok: "닫기", also: None, then: Then::CloseTab(tab_id) }, window, cx);
        } else {
            self.close_tab(i, window, cx);
        }
    }

    /// The window's ✕ or Alt+F4: with more than one pane open it asks first (mine's closeWindow), and when programs
    /// would run on without it.
    pub fn should_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let n = self.panes.len();
        // Asked already, or answered and about to go (programs.rs end_and_close).
        if !self.close_ok && (self.modal.is_some() || self.closing_programs) {
            return false;
        }
        let (stay, left) = if self.close_ok { Default::default() } else { self.would_stay() };
        if self.close_ok || (n <= 1 && stay.is_empty()) {
            // Changes still waiting for their save are written now (a rename just before closing); with none, the file
            // is left as it is (it may be one this run could not read).
            self.save_pending_now();
            return true;
        }
        let (text, ok) = if n > 1 { (format!("탭 {}개, 칸 {n}개를 모두 닫을까요?", self.tabs.len()), "모두 닫기") } else { ("창을 닫을까요?".to_string(), "닫기") };
        let detail = (!stay.is_empty()).then(|| format!("닫아도 계속 켜져 있을 수 있는 프로그램 {}개\n{}", stay.len(), nook::procs::names(&stay.iter().collect::<Vec<_>>())));
        let also = detail.is_some().then_some("프로그램도 끝내고 닫기");
        self.open_modal(Modal::Confirm { text, detail, ok, also, then: Then::CloseWindow(left) }, window, cx);
        false
    }

    pub(super) fn close_window(&mut self, window: &mut Window) {
        self.close_ok = true;
        self.save_pending_now();
        crate::before_close(window);
        window.remove_window();
    }

    pub(super) fn open_modal(&mut self, m: Modal, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        // Nothing floats over a question (its Esc would close that first and hand the keyboard to the pane behind).
        self.theme_panel_close(false, window, cx);
        self.chip_list = false;
        // The list of programs stays under its own question.
        if !matches!(m, Modal::Confirm { then: Then::EndPrograms(..), .. }) {
            self.programs = None;
        }
        // A divider or tab being dragged stops here (its release must not hand the keyboard to a terminal).
        self.drag = None;
        self.tab_drag = None;
        self.modal = Some(m);
        self.modal_at = Choice::Yes;
        window.focus(&self.modal_focus, cx);
        cx.notify();
    }

    /// Answers the question box; the keyboard goes back to the pane.
    pub fn answer(&mut self, ok: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.choose(if ok { Choice::Yes } else { Choice::No }, window, cx);
    }

    pub fn choose(&mut self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.modal.take() else { return };
        cx.notify();
        if choice == Choice::No {
            return self.focus_active(window, cx);
        }
        match m {
            Modal::Prompt { input, then, .. } => {
                let text = input.read(cx).text().to_string();
                // (An account just added opens its login tab: the keyboard goes there below.)
                self.prompted(then, &text, window, cx);
            }
            Modal::Confirm { then, .. } => match then {
                // The tab may have closed while the question was open (its shells ended).
                Then::CloseTab(id) => {
                    if let Some(i) = self.tab_index(id) {
                        return self.close_tab(i, window, cx);
                    }
                }
                Then::CloseWindow(left) => {
                    if choice == Choice::Also {
                        self.end_and_close(left, window, cx);
                    } else {
                        return self.close_window(window);
                    }
                }
                Then::CloseWs(id) => self.close_ws(&id, window, cx),
                // The pane may have closed meanwhile (then nothing), or ended (paste_text sends nothing).
                Then::Paste(id, text) => {
                    if let Some(v) = self.view(id) {
                        v.update(cx, |v, cx| v.paste_text(&text, cx));
                    }
                }
                Then::UseReset(name, dir) => self.use_reset(name, dir, cx),
                Then::EndPrograms(id, picked) => self.end_programs(id, picked, cx),
            },
        }
        self.focus_active(window, cx);
    }

    fn modal_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // A held key repeating is not an answer: a shortcut held down (Ctrl+Enter pasting) must not also say yes.
        if ev.is_held {
            return cx.stop_propagation();
        }
        // A syllable being composed in the question's text box: its keys are the IME's (the box lets them through).
        if let Some(Modal::Prompt { input, .. }) = &self.modal
            && input.read(cx).is_composing()
        {
            return;
        }
        match ev.keystroke.key.as_str() {
            "escape" => self.answer(false, window, cx),
            // The button chosen (OK at first): Tab, Shift+Tab and the arrows move along them (mine's dialog).
            "enter" => self.choose(self.modal_at, window, cx),
            key @ ("tab" | "left" | "right") => {
                let all: &[Choice] = if matches!(self.modal, Some(Modal::Confirm { also: Some(_), .. })) { &[Choice::No, Choice::Also, Choice::Yes] } else { &[Choice::No, Choice::Yes] };
                let at = all.iter().position(|c| *c == self.modal_at).unwrap_or(0);
                let back = key == "left" || (key == "tab" && ev.keystroke.modifiers.shift);
                self.modal_at = all[(at + if back { all.len() - 1 } else { 1 }) % all.len()];
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    /// The text box of the question open now (a workspace's name). For smokes.
    pub fn modal_input(&self) -> Option<Entity<crate::text_input::TextInput>> {
        match &self.modal {
            Some(Modal::Prompt { input, .. }) => Some(input.clone()),
            _ => None,
        }
    }

    /// Chooses the open menu's first enabled row whose label has `words` in it, as a click would. For smokes.
    pub fn pick_menu(&mut self, words: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(m) = self.menu.as_ref() else { return false };
        let found = m.items.iter().find_map(|i| match i {
            Item::Row { label, enabled: true, act, .. } if label.contains(words) => Some(act.clone()),
            _ => None,
        });
        let Some(act) = found else { return false };
        self.pick(m.generation, act, window, cx);
        true
    }

    /// The question's third button, and the button Enter presses. For smokes.
    pub fn modal_choice(&self) -> (Option<&'static str>, Choice) {
        (match &self.modal {
            Some(Modal::Confirm { also, .. }) => *also,
            _ => None,
        }, self.modal_at)
    }

    /// 끝내기, or 그대로 두기 (not `end`), on the notice about what a closed pane left. For smokes.
    pub fn answer_left_behind(&mut self, end: bool, cx: &mut Context<Self>) -> bool {
        let Some((id, left)) = self.toasts.iter().find_map(|t| Some((t.id, t.left.clone()?))) else { return false };
        self.close_toast(id, cx);
        if end {
            self.end_in(left, cx);
        } else {
            self.let_be(&left);
        }
        true
    }

    /// What is open over the panes, for smokes.
    pub fn overlay_state(&self) -> Overlays {
        let menu = self.menu.as_ref().map(|m| {
            m.items
                .iter()
                .filter_map(|i| match i {
                    Item::Row { label, enabled, .. } => Some((label.clone(), *enabled)),
                    Item::Sep | Item::Header(_) => None,
                })
                .collect()
        });
        let modal = self.modal.as_ref().map(|m| match m {
            Modal::Confirm { text, .. } => text.clone(),
            Modal::Prompt { title, .. } => title.to_string(),
        });
        (menu, modal, self.toasts.iter().map(|t| t.body.clone()).collect())
    }

    pub(super) fn render_toasts(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.toasts.is_empty() {
            return None;
        }
        // In the corner of the panes (mine's #panes): above the status bar and left of the side chat or the pipeline
        // panel, whose boxes and buttons stay usable under them.
        let right = 12. + if self.right_open() { self.right_width(f32::from(window.viewport_size().width)) + 8. } else { 0. };
        let bottom = 12. + if self.status_bar_shown() { super::status::STATUS_H } else { 0. };
        let cards = self.toasts.iter().map(|t| {
            let (id, owner) = (t.id, t.owner);
            let body_color = match t.kind {
                ToastKind::Warn => hex(c().warn),
                ToastKind::Wait => hex(c().accent),
                ToastKind::Done => hex(c().ok),
                ToastKind::Plain => hex(c().fg2),
            };
            let button = |key: &'static str, label: &'static str, primary: bool| {
                div()
                    .id((key, id as usize))
                    .h(px(26.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .rounded_full()
                    .when(primary, |d| d.bg(hex(c().accent)).text_color(hex(c().on_accent)).font_weight(FontWeight::SEMIBOLD))
                    .when(!primary, |d| d.bg(hex(c().high)).text_color(hex(c().fg)).hover(|s| s.bg(hex(c().highest))))
                    .child(label)
            };
            let left = t.left.clone();
            let main = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(4.))
                .children(t.title.clone().map(|title| div().font_weight(FontWeight::SEMIBOLD).text_color(hex(c().fg)).child(title)))
                .child(div().text_color(body_color).when(matches!(t.kind, ToastKind::Wait | ToastKind::Done), |d| d.font_weight(FontWeight::SEMIBOLD)).child(t.body.clone()))
                .when_some(left, |d, left| {
                    let leave = left.clone();
                    d.child(
                        div()
                            .flex()
                            .gap(px(6.))
                            .mt(px(6.))
                            .child(button("toast-end", "끝내기", true).on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| {
                                ws.close_toast(id, cx);
                                ws.end_in(left.clone(), cx);
                                ws.refocus(window, cx);
                            })))
                            .child(button("toast-leave", "그대로 두기", false).on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| {
                                ws.close_toast(id, cx);
                                ws.let_be(&leave);
                                ws.refocus(window, cx);
                            }))),
                    )
                })
                .when_some(owner, |d, pane| {
                    d.child(
                        div()
                            .flex()
                            .gap(px(6.))
                            .mt(px(6.))
                            .child(button("toast-see", "보기", true).on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| {
                                ws.close_toast(id, cx);
                                ws.go_to_pane(pane, window, cx);
                            })))
                            .child(button("toast-later", "나중에", false).on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| {
                                ws.close_toast(id, cx);
                                ws.refocus(window, cx);
                            }))),
                    )
                });
            div()
                .flex()
                .gap(px(10.))
                .px(px(14.))
                .py(px(12.))
                .rounded(px(12.))
                .bg(c().float())
                .shadow(raised())
                .occlude()
                .children(t.agent.map(|k| div().flex_none().pt(px(1.)).child(crate::assets::logo_round(k, 22., 0.5))))
                .child(main)
        });
        let stack = div().absolute().right(px(right)).bottom(px(bottom)).w(px(300.)).flex().flex_col().gap(px(8.));
        Some(stack.font_family(ui_font()).text_size(px(13.)).children(cards).into_any_element())
    }

    pub(super) fn render_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = self.menu.as_ref()?;
        let (at, opened, generation) = (m.at, m.opened, m.generation);
        let mut list = div()
            .id("menu")
            // A long tab list scrolls inside the window.
            .max_h(window.viewport_size().height - px(16.))
            .overflow_y_scroll()
            .min_w(px(210.))
            .p(px(4.))
            .rounded(px(12.))
            .bg(c().float())
            .shadow(raised())
            .font_family(ui_font())
            .text_size(px(13.))
            .text_color(hex(c().fg))
            .occlude()
            // A press anywhere else closes it, and still does what it does there (mine).
            .on_mouse_down_out(cx.listener(|ws, ev: &MouseDownEvent, window, cx| {
                // "▾ N" itself toggles its list (closing here would let its click open it again).
                if ws.more_box.get().is_some_and(|b| b.contains(&ev.position)) && ws.menu.as_ref().is_some_and(|m| m.from_more) {
                    return;
                }
                ws.close_menu(window, cx)
            }));
        for (k, item) in m.items.iter().enumerate() {
            list = list.child(match item {
                Item::Sep => div().h(px(1.)).mx(px(6.)).my(px(4.)).bg(hex(c().line)).into_any_element(),
                Item::Header(t) => div().px(px(10.)).pt(px(5.)).pb(px(3.)).text_size(px(12.)).text_color(hex(c().muted)).child(t.clone()).into_any_element(),
                Item::Row { label, keys, enabled, act } => {
                    let act = act.clone();
                    let r = div()
                        .id(("menu-row", k))
                        .flex()
                        .justify_between()
                        .gap(px(24.))
                        .px(px(10.))
                        .py(px(6.))
                        .rounded(px(7.))
                        // A long label (a tab's title in the ▾ list) ends in … rather than widening the menu off the
                        // window.
                        .child(div().min_w_0().max_w(px(420.)).overflow_hidden().whitespace_nowrap().text_ellipsis().child(label.clone()))
                        .when(!keys.is_empty(), |d| d.child(div().flex_none().text_size(px(12.)).text_color(hex(c().muted)).child(keys.clone())));
                    if *enabled {
                        let left_act = act.clone();
                        let pick = move |ws: &mut Workspace, _: &MouseUpEvent, window: &mut Window, cx: &mut Context<Workspace>| ws.pick(generation, left_act.clone(), window, cx);
                        let right = move |ws: &mut Workspace, ev: &MouseUpEvent, window: &mut Window, cx: &mut Context<Workspace>| {
                            let moved = f32::from((ev.position.x - at.x).abs().max((ev.position.y - at.y).abs()));
                            if moved >= RELEASE_MOVE && opened.elapsed() >= RELEASE_AFTER {
                                ws.pick(generation, act.clone(), window, cx);
                            }
                        };
                        r.hover(|s| s.bg(hex(c().accent).opacity(0.14)))
                            .on_mouse_up(MouseButton::Left, cx.listener(pick))
                            .on_mouse_up(MouseButton::Right, cx.listener(right))
                            .into_any_element()
                    } else {
                        r.text_color(hex(c().muted)).into_any_element()
                    }
                }
            });
        }
        // Where it does not fit it flips to the other side of the pointer (gpui's default), never slides under it: the
        // release of the right button that opened it must not land on a row.
        Some(deferred(anchored().position(m.at).child(list)).with_priority(1).into_any_element())
    }

    pub(super) fn render_modal(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = self.modal.as_ref()?;
        let at = self.modal_at;
        let button = |id: &'static str, label: &str, choice: Choice| {
            let primary = choice == Choice::Yes;
            // The one Enter presses has a ring.
            let ring = BoxShadow { color: hex(if primary { c().fg } else { c().accent }), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(2.), inset: false };
            div()
                .id(id)
                .min_w(px(72.))
                .h(px(32.))
                .px(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .when(primary, |d| d.bg(hex(c().accent)).text_color(hex(c().on_accent)).font_weight(FontWeight::SEMIBOLD))
                .when(!primary, |d| d.bg(hex(c().high)).hover(|s| s.bg(hex(c().highest))))
                .when(choice == at, |d| d.shadow(vec![ring]))
                .child(label.to_string())
        };
        let title = |t: &str| div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).mb(px(14.)).child(t.to_string());
        let body = match m {
            Modal::Confirm { text, detail, ok, also, then } => div().flex().flex_col().child(title(text)).children(detail.as_ref().map(|d| {
                div()
                    .id("modal-detail")
                    .max_h(px(120.))
                    .overflow_y_scroll()
                    .mb(px(14.))
                    .px(px(12.))
                    .py(px(10.))
                    .rounded(px(12.))
                    .bg(hex(c().field))
                    .text_color(hex(c().fg2))
                    // Sentences read as such; what goes to a shell as it will there.
                    .map(|d| match then {
                        Then::CloseWindow(_) | Then::EndPrograms(..) => d.max_w(px(440.)),
                        _ => d.font_family("Cascadia Mono").text_size(px(12.)).whitespace_nowrap(),
                    })
                    .child(d.clone())
            })).child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(button("modal-cancel", "취소", Choice::No).on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.answer(false, window, cx))))
                    .children(also.map(|label| button("modal-also", label, Choice::Also).on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.choose(Choice::Also, window, cx)))))
                    .child(button("modal-ok", ok, Choice::Yes).on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.answer(true, window, cx)))),
            ),
            Modal::Prompt { title: t, ok, input, .. } => {
                let focused = input.read(cx).focus_handle().is_focused(window);
                div()
                    .flex()
                    .flex_col()
                    .child(title(t))
                    .child(
                        div()
                            .h(px(34.))
                            .mb(px(14.))
                            .px(px(12.))
                            .rounded(px(7.))
                            .border_1()
                            .border_color(if focused { hex(c().accent) } else { hex(c().border) })
                            .bg(hex(c().field))
                            .line_height(px(32.))
                            .child(input.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(button("modal-cancel", "취소", Choice::No).on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.answer(false, window, cx))))
                            .child(button("modal-ok", ok, Choice::Yes).on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.answer(true, window, cx)))),
                    )
            }
        };
        let dialog = div()
            .id("modal")
            .track_focus(&self.modal_focus)
            .on_key_down(cx.listener(Self::modal_key))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .min_w(px(320.))
            .max_w(relative(0.7))
            .p(px(20.))
            .rounded(px(16.))
            .bg(c().float())
            .shadow(raised())
            .font_family(ui_font())
            .text_size(px(13.))
            .text_color(hex(c().fg))
            .child(body);
        let back = div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(c().scrim())
            .occlude()
            // A press outside the box is "no" (mine).
            .on_mouse_down(MouseButton::Left, cx.listener(|ws, _: &MouseDownEvent, window, cx| ws.answer(false, window, cx)))
            .child(dialog);
        Some(deferred(back).with_priority(2).into_any_element())
    }
}
