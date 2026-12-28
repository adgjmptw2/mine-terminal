//! The palette (mine's ui/palette.js): Ctrl+Shift+K searches everything (commands, open tabs, workspaces),
//! Ctrl+Shift+P commands only (">" in front does the same). ↑↓ choose, Enter runs, Tab on a command records a new
//! shortcut for it (saved into settings.toml's [keys]). Korean initial consonants match (commands.rs).

use super::*;
use crate::commands::{self, command_list};
use crate::text_input::{InputEvent, TextInput};
use crate::keymap;
use gpui::{AnyElement, App, HighlightStyle, ScrollHandle, StyledText, deferred};
use std::time::Duration;

/// Rows shown (mine's 60): the keys move and run within these only.
const SHOWN: usize = 60;

const GROUPS: [(&str, &str); 4] = [("all", "전체"), ("cmd", "명령"), ("tab", "세션"), ("ws", "작업 공간")];

#[derive(Clone, PartialEq, Debug)]
enum Target {
    Cmd(&'static str),
    /// Picks that account (open Claude sessions move to it, as from the account menu).
    Account(nook::accounts::Vendor, String),
    Tab(u32),
    Ws(String),
}

impl Target {
    fn group(&self) -> &'static str {
        match self {
            Target::Cmd(_) | Target::Account(..) => "cmd",
            Target::Tab(_) => "tab",
            Target::Ws(_) => "ws",
        }
    }
}

struct Row {
    target: Target,
    label: String,
    hits: Vec<usize>,
}

/// A shortcut being recorded for command `id`, and what the last key press came to (text, refused).
struct Capture {
    id: &'static str,
    msg: Option<(String, bool)>,
}

pub(super) struct Palette {
    input: Entity<TextInput>,
    filter: &'static str,
    sel: usize,
    capture: Option<Capture>,
    /// "Ctrl+Y로 바꿈" on a row for a moment after recording.
    flash: Option<(&'static str, String, u64)>,
    flash_n: u64,
    scroll: ScrollHandle,
    _sub: Subscription,
}

impl Workspace {
    /// Opens the palette (`all`: everything; else commands only), or closes it when open (mine's openPalette).
    pub fn toggle_palette(&mut self, all: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() {
            return self.close_palette(true, window, cx);
        }
        // One floating thing at a time.
        self.menu = None;
        self.programs = None;
        self.theme_panel_close(false, window, cx);
        // Its account rows from the list as it is now (Headroom's window edits it too; the account menu reads it too).
        self.reload_accounts(cx);
        let input = cx.new(|cx| TextInput::new("", "명령, 탭, 작업 공간", window, cx));
        // Commands only: ">" in front, the caret after it.
        if !all {
            input.update(cx, |i, cx| i.set_text(">", cx));
        }
        let sub = cx.subscribe_in(&input, window, |ws, _, ev: &InputEvent, _, cx| {
            if let (InputEvent::Changed, Some(p)) = (ev, ws.palette.as_mut()) {
                p.sel = 0;
                p.capture = None;
                p.scroll.set_offset(point(px(0.), px(0.)));
                cx.notify();
            }
        });
        let handle = input.read(cx).focus_handle().clone();
        window.focus(&handle, cx);
        self.palette = Some(Palette { input, filter: "all", sel: 0, capture: None, flash: None, flash_n: 0, scroll: ScrollHandle::new(), _sub: sub });
        cx.notify();
    }

    /// The palette's box, to keep the keyboard in while it is open.
    pub fn palette_focus(&self, cx: &App) -> Option<FocusHandle> {
        self.palette.as_ref().map(|p| p.input.read(cx).focus_handle().clone())
    }

    pub(super) fn close_palette(&mut self, refocus: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.take().is_some() {
            cx.notify();
            if refocus {
                self.focus_active(window, cx);
            }
        }
    }

    /// Commands, every tab (all workspaces), the workspaces: (target, label, words).
    fn palette_items(&self) -> Vec<(Target, String, String)> {
        let mut out: Vec<(Target, String, String)> = command_list().into_iter().map(|c| (Target::Cmd(c.id), c.label.to_string(), c.words.to_string())).collect();
        let ws_name = |id: &str| self.spaces.iter().find(|s| s.id == id).map_or(String::new(), |s| s.name.clone());
        // Each account of a tool that has more than one (the account menu's picks, without opening it).
        for (v, label) in [(nook::accounts::Vendor::Claude, "Claude"), (nook::accounts::Vendor::Codex, "Codex")] {
            let of_v: Vec<&nook::accounts::Account> = self.accounts.iter().filter(|a| a.vendor == v).collect();
            if of_v.len() > 1 {
                out.extend(of_v.iter().map(|a| {
                    (Target::Account(v, a.name.clone()), format!("{label} 계정 · {}", accounts::display_name(&a.name)), format!("account switch login {} 계정 바꾸기 로그인", v.key()))
                }));
            }
        }
        out.extend(self.tabs.iter().map(|t| (Target::Tab(t.id), self.tab_title(t), ws_name(&t.ws))));
        out.extend(self.spaces.iter().map(|s| (Target::Ws(s.id.clone()), s.name.clone(), s.path.clone())));
        out
    }

    /// The rows shown, the count per group, and whether ">" forces commands.
    fn palette_rows(&self, cx: &App) -> (Vec<Row>, [usize; 4], bool) {
        let Some(p) = self.palette.as_ref() else { return (Vec::new(), [0; 4], false) };
        let text = p.input.read(cx).text().to_string();
        let forced = text.starts_with('>');
        let (query, filter) = if forced { (&text[1..], "cmd") } else { (text.as_str(), p.filter) };
        let items = self.palette_items();
        let pairs: Vec<(String, String)> = items.iter().map(|i| (i.1.clone(), i.2.clone())).collect();
        let found = commands::search(query, &pairs);
        let mut counts = [found.len(), 0, 0, 0];
        for (i, _, _) in &found {
            let g = items[*i].0.group();
            counts[GROUPS.iter().position(|x| x.0 == g).unwrap_or(0)] += 1;
        }
        let rows = found
            .into_iter()
            .filter(|(i, _, _)| filter == "all" || items[*i].0.group() == filter)
            .take(SHOWN)
            .map(|(i, hits, _)| Row { target: items[i].0.clone(), label: items[i].1.clone(), hits })
            .collect();
        (rows, counts, forced)
    }

    /// Keys while the palette is open (before the box sees them); true when taken.
    pub(super) fn palette_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(p) = self.palette.as_ref() else { return false };
        // A syllable being composed: its keys are the IME's, but a shortcut (Ctrl) ends it where it is and goes on.
        if p.input.read(cx).is_composing() {
            if !(ev.keystroke.modifiers.control && !ev.keystroke.modifiers.alt) {
                return false;
            }
            let input = p.input.clone();
            input.update(cx, |i, cx| i.end_composition(cx));
        }
        let Some(p) = self.palette.as_ref() else { return false };
        let k = &ev.keystroke;
        if p.capture.is_some() {
            self.capture_key(k, window, cx);
            return true;
        }
        // Its own key again closes it.
        if matches!(self.keymap.find(k), Some(Action::Palette(_))) {
            self.close_palette(true, window, cx);
            return true;
        }
        let (rows, _, _) = self.palette_rows(cx);
        let sel = p.sel.min(rows.len().saturating_sub(1));
        match k.key.as_str() {
            "escape" => return { self.close_palette(true, window, cx); true },
            "enter" => return { self.palette_run(sel, window, cx); true },
            _ => {}
        }
        let Some(p) = self.palette.as_mut() else { return false };
        match k.key.as_str() {
            "down" => p.sel = (sel + 1).min(rows.len().saturating_sub(1)),
            "up" => p.sel = sel.saturating_sub(1),
            "tab" => {
                if let Some(Row { target: Target::Cmd(id), .. }) = rows.get(p.sel)
                    && commands::label_of(id).is_some()
                    && keymap::action_of(id).is_some()
                {
                    p.capture = Some(Capture { id, msg: None });
                }
            }
            _ => return false,
        }
        // The list's children are its rows with a heading before each group: scroll to the row's own child.
        if let Some(p) = self.palette.as_ref() {
            let headings = rows.iter().take(p.sel + 1).enumerate().filter(|(i, r)| *i == 0 || rows[i - 1].target.group() != r.target.group()).count();
            p.scroll.scroll_to_item(p.sel + headings);
        }
        cx.notify();
        true
    }

    /// The next key press as the shortcut of the command being recorded; refused when another action has it.
    fn capture_key(&mut self, k: &gpui::Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.palette.as_ref().and_then(|p| p.capture.as_ref()).map(|c| c.id) else { return };
        cx.notify();
        if k.key == "escape" {
            if let Some(p) = self.palette.as_mut() {
                p.capture = None;
            }
            return;
        }
        let Some(r) = self.record_shortcut(id, k, window, cx) else { return };
        let Some(p) = self.palette.as_mut() else { return };
        match r {
            Err(msg) => {
                if let Some(c) = p.capture.as_mut() {
                    c.msg = Some((msg, true));
                }
            }
            Ok(None) => p.capture = None,
            Ok(Some(combo)) => {
                p.flash_n += 1;
                let n = p.flash_n;
                p.capture = None;
                p.flash = Some((id, format!("{combo}로 바꿈"), n));
                cx.spawn(async move |ws: WeakEntity<Workspace>, cx: &mut AsyncApp| {
                    cx.background_executor().timer(Duration::from_millis(900)).await;
                    let _ = ws.update(cx, |ws, cx| {
                        if let Some(p) = ws.palette.as_mut()
                            && p.flash.as_ref().is_some_and(|f| f.2 == n)
                        {
                            p.flash = None;
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
        }
    }

    /// Key press `k` as action `id`'s shortcut (the palette's Tab and the settings window's 단축키): None for a lone
    /// modifier (keep waiting); Err(what to say) when refused (no Ctrl/Alt, another action has it, the file is
    /// refused); Ok(Some(combo)) saved and in force; Ok(None) saved but another action runs it after all.
    pub(super) fn record_shortcut(&mut self, id: &str, k: &gpui::Keystroke, window: &mut Window, cx: &mut Context<Self>) -> Option<Result<Option<String>, String>> {
        if ["shift", "control", "alt", "platform", "function"].contains(&k.key.as_str()) || k.key.is_empty() {
            return None;
        }
        let Some(combo) = keymap::combo_of(k).and_then(|c| commands::combo_text(&c.key, c.ctrl, c.shift, c.alt)) else {
            return Some(Err("Ctrl이나 Alt와 같이 누르세요".into()));
        };
        // Checked against the file as it is now (an edit the watcher has not brought in yet counts too).
        let keys = nook::config::load(&nook::config::path(), Some(&self.config)).config.keys;
        if let Some(other) = commands::conflict(&keys, id, &combo) {
            let label = commands::label_of(&other).unwrap_or("");
            return Some(Err(format!("{combo}: {label}에서 씀")));
        }
        let mut values = serde_json::Map::new();
        values.insert(id.to_string(), serde_json::Value::from(combo.clone()));
        if let Err(e) = nook::config::patch_section(&nook::config::path(), "keys", &values) {
            return Some(Err(e));
        }
        // In force at once (the watcher's reload says the same); said only once the key really runs it.
        self.reload(window, cx);
        if !self.keymap.working(id).contains(&combo) {
            if let Some(other) = commands::conflict(&self.config.keys, id, &combo) {
                let label = commands::label_of(&other).unwrap_or("");
                return Some(Err(format!("{combo}: {label}에서 씀")));
            }
            return Some(Ok(None));
        }
        Some(Ok(Some(combo)))
    }

    /// Runs row `i` (mine's runSelected): a command, a tab (its workspace comes forward), a workspace.
    fn palette_run(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (rows, _, _) = self.palette_rows(cx);
        let Some(row) = rows.into_iter().nth(i) else { return };
        self.close_palette(true, window, cx);
        match row.target {
            Target::Cmd(id) => self.run_command(id, window, cx),
            // Its workspace comes with it (activate brings it to the front; no stop at that workspace's last tab first,
            // which would mark that tab seen).
            Target::Tab(id) => self.activate_id(id, window, cx),
            Target::Ws(id) => self.switch_ws(&id, window, cx),
            Target::Account(v, name) => self.select_account(v, &name, window, cx),
        }
    }

    /// A command by its [keys] name or one of the palette's own (mine's EXTRA).
    pub fn run_command(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        match id {
            "settings-file" => {
                if let Some(h) = crate::hwnd_of(window) {
                    nook::app::open_settings(h as isize);
                }
            }
            "add-workspace" => self.add_ws(window, cx),
            "toggle-status-bar" => self.toggle_status_bar(window, cx),
            "programs" => {
                if let Some(id) = self.focused() {
                    self.toggle_programs(id, cx);
                }
            }
            _ => {
                if let Some(kind) = id.strip_prefix("split-").and_then(|k| match k {
                    "claude" => Some(Kind::Claude),
                    "codex" => Some(Kind::Codex),
                    "agy" => Some(Kind::Agy),
                    "opencode" => Some(Kind::Opencode),
                    _ => None,
                }) {
                    if let Some((tab, at)) = self.active_tab().map(|t| (t.id, t.focus)) {
                        self.split_pane_kind(tab, at, Dir::Row, kind, window, cx);
                    } else {
                        self.new_tab_kind(kind, window, cx);
                    }
                } else if let Some(a) = keymap::action_of(id) {
                    self.run(a, window, cx);
                }
            }
        }
    }

    /// The palette's "아래 상태줄 보이기·숨기기" (mine's toggleStatusBar): shown now → hidden in this layout, and back.
    pub fn toggle_status_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wide = self.sidebar_wide;
        let next = match (self.status_bar_shown(), wide) {
            (true, true) => "never",
            (true, false) | (false, true) => "expanded",
            (false, false) => "always",
        };
        let mut values = serde_json::Map::new();
        values.insert("status_bar".into(), serde_json::Value::from(next));
        match nook::config::patch_section(&nook::config::path(), "terminal", &values) {
            Ok(()) => self.reload(window, cx),
            Err(e) => self.notice(e, cx),
        }
    }

    pub(super) fn render_palette(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.palette.as_ref()?;
        let (rows, counts, forced) = self.palette_rows(cx);
        let sel = p.sel.min(rows.len().saturating_sub(1));
        let (filter, scroll) = (if forced { "cmd" } else { p.filter }, p.scroll.clone());
        let input = p.input.clone();
        let capture = p.capture.as_ref().map(|c| (c.id, c.msg.clone()));
        let flash = p.flash.clone();
        let kbd = |t: String| div().flex_none().h(px(20.)).px(px(6.)).flex().items_center().rounded(px(5.)).bg(hex(c().high)).text_color(hex(c().fg2)).text_size(px(11.)).whitespace_nowrap().child(t);
        let dim = |t: String| div().flex_none().text_size(px(12.)).text_color(hex(c().muted)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(t);
        let chips = GROUPS.iter().enumerate().map(|(i, (g, label))| {
            let on = filter == *g;
            let g = *g;
            div()
                .id(("pchip", i))
                .h(px(26.))
                .px(px(12.))
                .flex()
                .items_center()
                .rounded_full()
                .text_size(px(12.))
                .bg(hex(if on { c().accent_soft } else { c().high }))
                .text_color(hex(if on { c().fg } else { c().fg2 }))
                .child(format!("{label} {}", counts[i]))
                .on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| {
                    if let Some(p) = ws.palette.as_mut() {
                        p.capture = None;
                        p.filter = g;
                        p.sel = 0;
                        p.scroll.set_offset(point(px(0.), px(0.)));
                        // A chip other than 명령 drops the ">".
                        let text = p.input.read(cx).text().to_string();
                        if g != "cmd" && text.starts_with('>') {
                            p.input.update(cx, |i, cx| i.set_text(&text[1..], cx));
                        }
                        let h = p.input.read(cx).focus_handle().clone();
                        window.focus(&h, cx);
                    }
                    cx.notify();
                }))
        });
        let mut list = div().id(SharedString::from(format!("plist-{filter}"))).flex_1().min_h_0().overflow_y_scroll().track_scroll(&scroll).flex().flex_col().gap(px(1.)).px(px(8.)).pt(px(4.)).pb(px(8.));
        let mut last = "";
        let shown = rows.len();
        for (i, r) in rows.iter().enumerate() {
            let g = r.target.group();
            if g != last {
                let name = match g {
                    "cmd" => "명령",
                    "tab" => "세션",
                    _ => "작업 공간",
                };
                list = list.child(div().px(px(10.)).pt(px(10.)).pb(px(4.)).text_size(px(12.)).text_color(hex(c().muted)).child(name));
                last = g;
            }
            // The label with the matched characters lit.
            let mut bytes = Vec::new();
            for (ci, (b, ch)) in r.label.char_indices().enumerate() {
                if r.hits.contains(&ci) {
                    bytes.push((b..b + ch.len_utf8(), HighlightStyle { color: Some(hex(c().accent)), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() }));
                }
            }
            let label = div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(StyledText::new(r.label.clone()).with_highlights(bytes));
            let (icon, right): (AnyElement, AnyElement) = match &r.target {
                Target::Cmd(id) => {
                    let keys = self.keymap.working(id).into_iter().next();
                    let right = match (&capture, &flash) {
                        (Some((cid, msg)), _) if cid == id => match msg {
                            Some((t, bad)) => div().flex_none().text_size(px(12.)).text_color(hex(if *bad { c().err } else { c().muted })).child(t.clone()).into_any_element(),
                            None => dim("새 키를 누르세요 · Esc 취소".into()).into_any_element(),
                        },
                        (_, Some((fid, t, _))) if fid == id => dim(t.clone()).into_any_element(),
                        _ => match keys {
                            Some(k) => kbd(k).into_any_element(),
                            None => dim("키 없음".into()).into_any_element(),
                        },
                    };
                    // A command that starts an agent shows that agent's mark.
                    let kind = match id.strip_prefix("new-").or_else(|| id.strip_prefix("split-")) {
                        Some("claude") => Kind::Claude,
                        Some("codex") => Kind::Codex,
                        Some("agy") => Kind::Agy,
                        Some("opencode") => Kind::Opencode,
                        _ => Kind::Shell,
                    };
                    (crate::assets::logo(kind, 14.), right)
                }
                Target::Account(v, name) => {
                    let kind = if *v == nook::accounts::Vendor::Claude { Kind::Claude } else { Kind::Codex };
                    // The one in use here marked as in the account menu.
                    let on = self.selected_name(*v, &self.active_ws).as_deref() == Some(name.as_str());
                    (crate::assets::logo(kind, 14.), dim(if on { "✓".into() } else { String::new() }).into_any_element())
                }
                Target::Tab(id) => {
                    let t = self.tabs.iter().find(|t| t.id == *id);
                    let kind = t.and_then(|t| self.panes.get(&t.focus)).map_or(Kind::Shell, |p| p.face());
                    let ws = t.and_then(|t| self.spaces.iter().find(|s| s.id == t.ws)).map_or(String::new(), |s| s.name.clone());
                    (crate::assets::logo(kind, 14.), dim(ws).into_any_element())
                }
                Target::Ws(id) => {
                    let s = self.spaces.iter().find(|s| s.id == *id);
                    let icon = s.map_or_else(|| div().into_any_element(), |s| home::avatar(s, 16., 5., 10.).into_any_element());
                    (icon, dim(s.map_or(String::new(), |s| s.path.clone())).font_family("Cascadia Mono").max_w(relative(0.45)).into_any_element())
                }
            };
            list = list.child(
                div()
                    .id(("prow", i))
                    .flex_none()
                    .h(px(36.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .rounded(px(10.))
                    .text_color(hex(c().fg))
                    .when(i == sel, |d| d.bg(hex(c().surface_sel)))
                    .child(icon)
                    .child(label)
                    .child(right)
                    .on_mouse_move(cx.listener(move |ws, _: &MouseMoveEvent, _, cx| {
                        if let Some(p) = ws.palette.as_mut()
                            && p.sel != i
                            && p.capture.is_none()
                        {
                            p.sel = i;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| ws.palette_run(i, window, cx))),
            );
        }
        if shown == 0 {
            list = list.child(div().py(px(18.)).px(px(10.)).text_color(hex(c().muted)).flex().justify_center().child("없음"));
        }
        let foot_item = |k: &str, t: &str| div().flex().items_center().gap(px(6.)).child(kbd(k.into())).child(t.to_string());
        let max_h = (f32::from(window.viewport_size().height) - 120.).max(200.);
        let panel = div()
            .id("palette")
            .w(px(620.).min(window.viewport_size().width - px(32.)))
            .max_h(px(max_h))
            .flex()
            .flex_col()
            .rounded(px(16.))
            .bg(c().float())
            .shadow(overlays::raised())
            .overflow_hidden()
            .font_family(ui_font())
            .text_size(px(13.))
            .text_color(hex(c().fg))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .h(px(54.))
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .text_color(hex(c().muted))
                    .child("⌕")
                    .child(div().flex_1().min_w_0().text_size(px(16.)).text_color(hex(c().fg)).child(input))
                    .child(kbd("Esc".into())),
            )
            .child(div().flex().gap(px(6.)).px(px(16.)).pb(px(10.)).children(chips))
            .child(div().h(px(1.)).bg(hex(c().line)))
            .child(list)
            .child(
                div()
                    .h(px(38.))
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .bg(hex(c().surface_low))
                    .text_size(px(12.))
                    .text_color(hex(c().muted))
                    .child(foot_item("↑↓", "고르기"))
                    .child(foot_item("Enter", "실행"))
                    .child(foot_item("Tab", "단축키 바꾸기"))
                    .child(div().flex_1())
                    .child("> 를 앞에 쓰면 명령만"),
            );
        let back = div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .pt(px(76.))
            .bg(c().scrim())
            .occlude()
            .on_mouse_down(MouseButton::Left, cx.listener(|ws, _: &MouseDownEvent, window, cx| ws.close_palette(true, window, cx)))
            .child(panel);
        Some(deferred(back).with_priority(2).into_any_element())
    }

    /// (open, query, the rows' labels in order, the recording message). For smokes.
    pub fn palette_state(&self, cx: &App) -> (bool, String, Vec<String>, Option<String>) {
        let Some(p) = self.palette.as_ref() else { return (false, String::new(), Vec::new(), None) };
        let (rows, _, _) = self.palette_rows(cx);
        let msg = p.capture.as_ref().and_then(|c| c.msg.as_ref().map(|m| m.0.clone())).or_else(|| p.flash.as_ref().map(|f| f.1.clone()));
        (true, p.input.read(cx).text().to_string(), rows.iter().map(|r| r.label.clone()).collect(), msg)
    }

    /// Types `text` into the palette's box (smokes).
    pub fn palette_type(&mut self, text: &str, cx: &mut Context<Self>) {
        if let Some(p) = self.palette.as_mut() {
            p.sel = 0;
            p.capture = None;
            p.scroll.set_offset(point(px(0.), px(0.)));
            p.input.update(cx, |i, cx| i.set_text(text, cx));
        }
        cx.notify();
    }
}
