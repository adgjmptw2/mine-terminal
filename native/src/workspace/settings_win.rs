//! The settings window (Ctrl+, and the gear; mine's ui/settings.js): 일반, 모양, 터미널, 단축키, 계정, 작업 공간,
//! 오케스트레이션. Each change is written to settings.toml at once (nook::config::patch_section keeps the file's
//! comments and checks the value) and read back; text fields save on Enter or when they lose the keyboard, Esc in a
//! field puts its value back, Esc outside closes the window.

use super::*;
use crate::keymap;
use crate::text_input::{InputEvent, TextInput};
use gpui::{AnyElement, App, ScrollHandle, deferred};
use nook::accounts::Vendor;
use serde_json::Value;

const SECTIONS: [(&str, &str); 7] =
    [("general", "일반"), ("look", "모양"), ("terminal", "터미널"), ("keys", "단축키"), ("accounts", "계정"), ("workspaces", "작업 공간"), ("orchestration", "오케스트레이션")];

/// The pages this build has (the company build has no 오케스트레이션: the dev pipeline is not in it).
fn sections() -> impl Iterator<Item = &'static (&'static str, &'static str)> {
    SECTIONS.iter().filter(|s| !(crate::COMPANY && s.0 == "orchestration"))
}

/// The text fields: font, start folder (terminal), Astra's model (orchestration).
#[derive(Clone, Copy, PartialEq)]
enum Field {
    Font,
    Start,
    Astra,
    /// The model that writes the group chat (orchestration).
    Chat,
}

pub(super) struct SettingsWin {
    section: &'static str,
    /// A shortcut being recorded for action `id`, and what the last press came to (text, refused).
    capture: Option<(&'static str, Option<(String, bool)>)>,
    font: Entity<TextInput>,
    start: Entity<TextInput>,
    astra: Entity<TextInput>,
    chat: Entity<TextInput>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// Fields typed in since they last showed what settings say: only these are saved (an untouched field never
    /// writes over an edit of the file).
    dirty: Vec<Field>,
    _subs: Vec<Subscription>,
}

/// A page's id as the settings window knows it (a test run's NOOK_SMOKE_SECTION), or None for an unknown name.
pub fn settings_section_id(name: &str) -> Option<&'static str> {
    sections().map(|s| s.0).find(|id| *id == name)
}

impl Workspace {
    /// Opens the window (at `section`, else the last one shown), or moves it there when open.
    pub fn open_settings(&mut self, section: Option<&'static str>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(s) = self.settings_win.as_mut() {
            if let Some(sec) = section {
                s.section = sec;
                s.capture = None;
            }
            cx.notify();
            return;
        }
        self.menu = None;
        self.programs = None;
        self.close_palette(false, window, cx);
        self.theme_panel_close(false, window, cx);
        let t = self.config.terminal.clone();
        let font = cx.new(|cx| TextInput::new(&t.font_family, "", window, cx));
        let start = cx.new(|cx| TextInput::new(&t.start_dir, "사용자 폴더", window, cx));
        let astra = cx.new(|cx| TextInput::new(&self.config.orchestration.astra_model, "", window, cx));
        let chat = cx.new(|cx| TextInput::new(&self.config.orchestration.chat_model, "알아서 고름", window, cx));
        let mut subs = Vec::new();
        for (input, field) in [(&font, Field::Font), (&start, Field::Start), (&astra, Field::Astra), (&chat, Field::Chat)] {
            subs.push(cx.subscribe_in(input, window, move |ws, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::Submit { .. } => {
                    ws.commit_field(field, window, cx);
                    ws.settings_focus_self(window, cx);
                }
                // The typing undone, the keyboard back on the window (the next Esc closes it).
                InputEvent::Cancel => {
                    ws.revert_field(field, cx);
                    ws.settings_focus_self(window, cx);
                }
                InputEvent::Blur => ws.commit_field(field, window, cx),
                // Typed in only while its text differs from the value it last showed (a cut of nothing, or typing
                // undone, leaves it clean: a reload may still bring the file's value in).
                InputEvent::Changed => {
                    let differs = ws.field_input(field).is_some_and(|i| i.read(cx).text() != ws.field_saved(field));
                    if let Some(s) = ws.settings_win.as_mut() {
                        s.dirty.retain(|f| *f != field);
                        if differs {
                            s.dirty.push(field);
                        }
                    }
                }
            }));
        }
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let section = section.unwrap_or(self.settings_last);
        self.settings_win = Some(SettingsWin { section, capture: None, font, start, astra, chat, focus, scroll: ScrollHandle::new(), dirty: Vec::new(), _subs: subs });
        cx.notify();
    }

    pub fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // What was typed and not yet saved (closing with the button, a click outside) is saved first.
        self.commit_fields(window, cx);
        self.sliders.drag = None;
        if let Some(s) = self.settings_win.take() {
            self.settings_last = s.section;
            self.flush_theme(window, cx);
            cx.notify();
            self.focus_active(window, cx);
        }
    }

    /// The window's own focus (the keyboard stays in it while it is open).
    pub fn settings_focus(&self, _cx: &App) -> Option<FocusHandle> {
        self.settings_win.as_ref().map(|s| s.focus.clone())
    }

    fn settings_focus_self(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(s) = self.settings_win.as_ref() {
            window.focus(&s.focus, cx);
        }
    }

    fn field_input(&self, f: Field) -> Option<Entity<TextInput>> {
        let s = self.settings_win.as_ref()?;
        Some(match f {
            Field::Font => s.font.clone(),
            Field::Start => s.start.clone(),
            Field::Astra => s.astra.clone(),
            Field::Chat => s.chat.clone(),
        })
    }

    fn field_saved(&self, f: Field) -> String {
        match f {
            Field::Font => self.config.terminal.font_family.clone(),
            Field::Start => self.config.terminal.start_dir.clone(),
            Field::Astra => self.config.orchestration.astra_model.clone(),
            Field::Chat => self.config.orchestration.chat_model.clone(),
        }
    }

    /// Every field typed in, saved (closing, another control pressed).
    fn commit_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for f in [Field::Font, Field::Start, Field::Astra, Field::Chat] {
            self.commit_field(f, window, cx);
        }
    }

    /// A field's text saved if it was typed in and differs from settings (Enter, or the keyboard left it); a value the
    /// file refuses goes back to the one in force.
    fn commit_field(&mut self, f: Field, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.field_input(f) else { return };
        let dirty = self.settings_win.as_mut().is_some_and(|s| {
            let was = s.dirty.contains(&f);
            s.dirty.retain(|x| *x != f);
            was
        });
        let text = input.read(cx).text().trim().to_string();
        if !dirty || text == self.field_saved(f) {
            return;
        }
        let saved = match f {
            Field::Font => self.save_settings_values("terminal", &[("font_family", Value::from(text))], window, cx),
            Field::Start => self.save_settings_values("terminal", &[("start_dir", Value::from(text))], window, cx),
            Field::Astra => self.save_settings_values("orchestration", &[("astra_model", Value::from(text))], window, cx),
            Field::Chat => self.save_settings_values("orchestration", &[("chat_model", Value::from(text))], window, cx),
        };
        if !saved {
            self.revert_field(f, cx);
        }
    }

    fn revert_field(&mut self, f: Field, cx: &mut Context<Self>) {
        let saved = self.field_saved(f);
        if let Some(s) = self.settings_win.as_mut() {
            s.dirty.retain(|x| *x != f);
        }
        if let Some(input) = self.field_input(f) {
            input.update(cx, |i, cx| i.set_text(&saved, cx));
        }
    }

    /// The settings field the keyboard is in, if any (a shell ending behind the window must not take it away).
    pub(super) fn settings_field_focus(&self, window: &Window, cx: &App) -> Option<FocusHandle> {
        [Field::Font, Field::Start, Field::Astra, Field::Chat].iter().filter_map(|f| self.field_input(*f)).map(|i| i.read(cx).focus_handle().clone()).find(|h| h.is_focused(window))
    }

    /// Fields not typed in show what settings say (after a save here, or an edit of the file).
    pub(super) fn settings_fields_refresh(&mut self, _window: &Window, cx: &mut Context<Self>) {
        for f in [Field::Font, Field::Start, Field::Astra, Field::Chat] {
            let Some(input) = self.field_input(f) else { return };
            if !self.settings_win.as_ref().is_some_and(|s| s.dirty.contains(&f)) {
                let saved = self.field_saved(f);
                if input.read(cx).text() != saved {
                    input.update(cx, |i, cx| i.set_text(&saved, cx));
                }
            }
        }
    }

    /// Writes `values` into [`section`] of settings.toml and reads the file back (the window shows what is in force);
    /// false when the file refused it.
    pub(super) fn save_settings_values(&mut self, section: &str, values: &[(&str, Value)], window: &mut Window, cx: &mut Context<Self>) -> bool {
        let map: serde_json::Map<String, Value> = values.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
        cx.notify();
        match nook::config::patch_section(&nook::config::path(), section, &map) {
            Ok(()) => {
                self.reload(window, cx);
                true
            }
            Err(e) => {
                self.notice(e, cx);
                false
            }
        }
    }

    /// A control (not a field) pressed: what was typed is saved and the keyboard comes back to the window.
    fn settings_control(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_fields(window, cx);
        self.settings_focus_self(window, cx);
    }

    /// Keys while the window is open (before a field sees them); true when taken.
    pub(super) fn settings_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(s) = self.settings_win.as_ref() else { return false };
        let k = &ev.keystroke;
        if let Some((id, _)) = s.capture {
            if k.key == "escape" {
                if let Some(s) = self.settings_win.as_mut() {
                    s.capture = None;
                }
            } else if let Some(r) = self.record_shortcut(id, k, window, cx)
                && let Some(s) = self.settings_win.as_mut()
            {
                s.capture = match r {
                    Err(msg) => Some((id, Some((msg, true)))),
                    Ok(_) => None,
                };
            }
            cx.notify();
            return true;
        }
        // A text field has the keys (its Esc puts the value back; Enter saves).
        let in_field = [Field::Font, Field::Start, Field::Astra, Field::Chat].iter().any(|f| self.field_input(*f).is_some_and(|i| i.read(cx).focus_handle().is_focused(window)));
        if in_field {
            return false;
        }
        if k.key == "escape" {
            self.close_settings(window, cx);
            return true;
        }
        // No shortcut reaches the terminal behind the window.
        true
    }

    pub(super) fn render_settings(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let s = self.settings_win.as_ref()?;
        let (section, scroll, focus) = (s.section, s.scroll.clone(), s.focus.clone());
        let vw = f32::from(window.viewport_size().width);
        let vh = f32::from(window.viewport_size().height);
        // A narrow window gives the page more of the width: a narrower list of pages (its longest name still on one
        // line) and less margin.
        let panel_w = 880f32.min(vw - 32.);
        let nav_w = (panel_w * 0.25).clamp(160., 210.);
        let body_pad = if panel_w < 640. { 16. } else { 24. };
        // A short window scrolls the list of pages (its last ones and settings.toml stay reachable).
        let nav = div()
            .id("settings-nav")
            .overflow_y_scroll()
            .flex_none()
            .w(px(nav_w))
            .h_full()
            .flex()
            .flex_col()
            .gap(px(2.))
            .px(px(10.))
            .py(px(16.))
            .bg(hex(c().surface_low))
            .child(div().px(px(12.)).pb(px(12.)).text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child("설정"))
            .children(sections().map(|&(id, label)| {
                let on = id == section;
                div()
                    .id(SharedString::from(format!("snav-{id}")))
                    .h(px(34.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .rounded(px(10.))
                    .text_color(hex(if on { c().fg } else { c().fg2 }))
                    .when(on, |d| d.bg(hex(c().surface_sel)).font_weight(FontWeight::SEMIBOLD))
                    .when(!on, |d| d.hover(|s| s.bg(ink(0.04)).text_color(hex(c().fg))))
                    .child(label)
                    .on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| {
                        if let Some(s) = ws.settings_win.as_mut() {
                            s.section = id;
                            s.capture = None;
                        }
                        ws.settings_focus_self(window, cx);
                        cx.notify();
                    }))
            }))
            .child(div().flex_1())
            .child(
                div()
                    .id("snav-file")
                    .h(px(30.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .rounded(px(10.))
                    .text_size(px(12.))
                    .text_color(hex(c().accent))
                    .hover(|s| s.bg(ink(0.04)))
                    .child("settings.toml 열기")
                    .on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.run_command("settings-file", window, cx))),
            );
        let title = sections().find(|s| s.0 == section).map_or("", |s| s.1);
        let body = match section {
            "look" => vec![self.settings_card(None, vec![self.theme_controls(cx)])],
            "terminal" => self.section_terminal(cx),
            "keys" => self.section_keys(cx),
            "accounts" => self.section_accounts(cx),
            "workspaces" => self.section_workspaces(cx),
            "orchestration" if !crate::COMPANY => self.section_orchestration(cx),
            _ => self.section_general(cx),
        };
        let panel = div()
            .id("settings")
            .track_focus(&focus)
            .w(px(panel_w))
            .h(px(720.).min(px(vh - 64.)))
            .flex()
            .overflow_hidden()
            .rounded(px(16.))
            .bg(c().float())
            .shadow(overlays::raised())
            .font_family(ui_font())
            .text_size(px(13.))
            .text_color(hex(c().fg))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(nav)
            .child(
                div()
                    .id(SharedString::from(format!("sbody-{section}")))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .px(px(body_pad))
                    .py(px(20.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .child(div().flex_1().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).child(title))
                            .child(icon_button("settings-close", "✕").text_color(hex(c().muted)).on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.close_settings(window, cx)))),
                    )
                    .children(body),
            );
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
            .on_mouse_down(MouseButton::Left, cx.listener(|ws, _: &MouseDownEvent, window, cx| ws.close_settings(window, cx)))
            .child(panel);
        Some(deferred(back).with_priority(2).into_any_element())
    }

    fn settings_card(&self, title: Option<&str>, rows: Vec<AnyElement>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .px(px(14.))
            .py(px(8.))
            .rounded(px(14.))
            .bg(hex(c().surface_card))
            .shadow(vec![BoxShadow { color: hex(c().line_card), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(1.), inset: true }])
            .children(title.map(|t| div().h(px(28.)).flex().items_center().text_size(px(12.)).text_color(hex(c().muted)).child(t.to_string())))
            .children(rows)
            .into_any_element()
    }
}

/// A row: its label (and a muted note), then what it holds. In a narrow window what it holds goes on to the next line
/// before the label is squeezed below a few syllables (a long label still wraps between its words).
fn srow(label: impl Into<SharedString>, note: Option<String>, right: Vec<AnyElement>) -> AnyElement {
    let label: SharedString = label.into();
    let min = if label.is_empty() { 0. } else { 84. };
    div()
        .min_h(px(40.))
        .py(px(4.))
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(10.))
        .min_w_0()
        .child(div().flex_1().min_w(px(min)).child(label))
        .children(note.map(|n| div().max_w(relative(0.45)).text_size(px(12.)).text_color(hex(c().muted)).overflow_hidden().whitespace_nowrap().text_ellipsis().child(n)))
        .children(right)
        .into_any_element()
}

fn switch(id: impl Into<SharedString>, on: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(gpui::ElementId::Name(id.into()))
        .flex_none()
        .relative()
        .w(px(40.))
        .h(px(22.))
        .rounded_full()
        .bg(hex(if on { c().accent } else { c().highest }))
        .when(!on, |d| d.shadow(vec![BoxShadow { color: hex(c().muted), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(1.), inset: true }]))
        .child(
            div()
                .absolute()
                .top(px(if on { 4. } else { 5. }))
                .left(px(if on { 22. } else { 5. }))
                .w(px(if on { 14. } else { 12. }))
                .h(px(if on { 14. } else { 12. }))
                .rounded_full()
                .bg(hex(if on { c().on_accent } else { c().muted })),
        )
}

fn button(id: impl Into<SharedString>, label: impl Into<SharedString>, enabled: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(gpui::ElementId::Name(id.into()))
        .flex_none()
        .h(px(30.))
        .px(px(12.))
        .flex()
        .items_center()
        .rounded_full()
        .bg(hex(c().high))
        .text_size(px(12.))
        .text_color(hex(c().fg))
        .whitespace_nowrap()
        .when(enabled, |d| d.hover(|s| s.bg(hex(c().highest))))
        .when(!enabled, |d| d.opacity(0.5))
        .child(label.into())
}

fn field(input: Entity<TextInput>) -> AnyElement {
    div().flex_shrink(1.).min_w(px(80.)).w(px(220.)).h(px(30.)).px(px(10.)).flex().items_center().rounded(px(8.)).bg(hex(c().high)).text_size(px(12.)).font_family("Cascadia Mono").child(input).into_any_element()
}

impl Workspace {
    /// A segmented choice whose click writes `values(v)` into [`section`].
    fn sseg(&self, id: &'static str, section: &'static str, key: &'static str, cur: String, options: &[(&'static str, &'static str)], cx: &mut Context<Self>) -> AnyElement {
        // In a narrow window its options go on to a second line rather than past the edge.
        div()
            .flex_none()
            .max_w_full()
            .flex()
            .flex_wrap()
            .p(px(2.))
            .rounded(px(15.))
            .bg(hex(c().high))
            .children(options.iter().map(|&(v, label)| {
                let on = cur == v;
                div()
                    .id(SharedString::from(format!("{id}-{v}")))
                    .h(px(26.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .rounded_full()
                    .text_size(px(12.))
                    .text_color(hex(if on { c().fg } else { c().fg2 }))
                    .when(on, |d| d.bg(hex(c().surface_sel)).font_weight(FontWeight::SEMIBOLD).shadow(vec![BoxShadow { color: hex(c().border), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(1.), inset: true }]))
                    .when(!on, |d| d.hover(|s| s.text_color(hex(c().fg))))
                    .child(label)
                    .on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| {
                        ws.settings_control(window, cx);
                        let value = if key == "line_height" { Value::from(v.parse::<f64>().unwrap_or(1.2)) } else { Value::from(v) };
                        ws.save_settings_values(section, &[(key, value)], window, cx);
                    }))
            }))
            .into_any_element()
    }

    /// A switch writing the opposite of `on` into [`section`].`key`.
    fn sswitch(&self, section: &'static str, key: &'static str, on: bool, cx: &mut Context<Self>) -> AnyElement {
        switch(format!("sw-{key}"), on)
            .on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| {
                ws.settings_control(window, cx);
                ws.save_settings_values(section, &[(key, Value::from(!on))], window, cx);
            }))
            .into_any_element()
    }

    fn stepper(&self, id: &'static str, value: String, minus: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static, plus: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static, cx: &mut Context<Self>) -> AnyElement {
        let b = |id: String, glyph: &'static str| div().id(SharedString::from(id)).w(px(26.)).h(px(26.)).flex().items_center().justify_center().rounded_full().hover(|s| s.bg(ink(0.08))).child(glyph);
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(2.))
            .p(px(2.))
            .rounded_full()
            .bg(hex(c().high))
            .child(b(format!("{id}-minus"), "−").on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| {
                ws.settings_control(window, cx);
                minus(ws, window, cx)
            })))
            .child(div().w(px(34.)).flex().justify_center().text_size(px(12.)).child(value))
            .child(b(format!("{id}-plus"), "+").on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| {
                ws.settings_control(window, cx);
                plus(ws, window, cx)
            })))
            .into_any_element()
    }

    fn section_general(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let wide = self.sidebar_wide;
        let conpty = nook::pty::conpty::version().unwrap_or_else(|| "Windows 내장".into());
        vec![
            self.settings_card(
                Some("화면"),
                vec![
                    srow("사이드바 펼치기", None, vec![switch("sw-sidebar", wide).on_click(cx.listener(|ws, _: &ClickEvent, window, cx| {
                        ws.toggle_sidebar(window, cx);
                        ws.settings_focus_self(window, cx);
                    })).into_any_element()]),
                    srow("아래 상태줄", None, vec![self.sseg("seg-status", "terminal", "status_bar", self.config.terminal.status_bar.clone(), &[("expanded", "펼칠 때만"), ("always", "항상"), ("never", "숨김")], cx)]),
                ],
            ),
            self.settings_card(
                Some("정보"),
                vec![
                    srow("ConPTY", Some(conpty), vec![]),
                    srow("설정 파일", None, vec![button("s-file", "settings.toml 열기", true).on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.run_command("settings-file", window, cx))).into_any_element()]),
                ],
            ),
        ]
    }

    fn section_terminal(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = self.config.terminal.clone();
        let Some(s) = self.settings_win.as_ref() else { return vec![] };
        let (font, start) = (s.font.clone(), s.start.clone());
        let size = |d: f32| move |ws: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>| {
            ws.commit_fields(window, cx);
            let v = (ws.config.terminal.font_size + d).clamp(6., 48.);
            let value = if v.fract() == 0. { Value::from(v as i64) } else { Value::from(v as f64) };
            ws.save_settings_values("terminal", &[("font_size", value)], window, cx);
        };
        let num = |v: f32| if v.fract() == 0. { format!("{}", v as i64) } else { format!("{v}") };
        let lh = [("1", 1.0f32), ("1.2", 1.2), ("1.4", 1.4)].into_iter().find(|(_, x)| t.line_height == *x).map_or(String::new(), |(s, _)| s.to_string());
        vec![
            self.settings_card(
                Some("모양"),
                vec![
                    srow("글꼴", None, vec![field(font)]),
                    srow("글자 크기", None, vec![self.stepper("s-size", num(t.font_size), size(-1.), size(1.), cx)]),
                    srow("줄 간격", None, vec![self.sseg("seg-lh", "terminal", "line_height", lh, &[("1", "1.0"), ("1.2", "1.2"), ("1.4", "1.4")], cx)]),
                    srow("커서 깜빡임", Some("뒤에 있을 때는 멈춤".into()), vec![self.sswitch("terminal", "cursor_blink", t.cursor_blink, cx)]),
                ],
            ),
            self.settings_card(
                Some("복사·붙여넣기"),
                vec![
                    srow("우클릭", None, vec![self.sseg("seg-rc", "terminal", "right_click", t.right_click.clone(), &[("copy-paste", "복사·붙여넣기"), ("menu", "메뉴")], cx)]),
                    srow("Ctrl+C로 선택 복사", None, vec![self.sswitch("terminal", "ctrl_c_copies", t.ctrl_c_copies, cx)]),
                    srow("선택하면 바로 복사", None, vec![self.sswitch("terminal", "copy_on_select", t.copy_on_select, cx)]),
                    srow("여러 줄 붙여넣기 전에 묻기", None, vec![self.sswitch("terminal", "confirm_multiline_paste", t.confirm_multiline_paste, cx)]),
                    srow("프로그램의 클립보드 쓰기 허용", None, vec![self.sswitch("terminal", "osc52", t.osc52, cx)]),
                ],
            ),
            self.settings_card(
                Some("탭"),
                vec![
                    srow("새 탭 시작 폴더", None, vec![field(start), button("s-browse", "찾아보기", true).on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.browse_start_dir(window, cx))).into_any_element()]),
                    srow("셸이 끝나면 칸 닫기", None, vec![self.sseg("seg-close", "terminal", "close_on_exit", t.close_on_exit.clone(), &[("always", "항상"), ("success", "정상 종료만"), ("never", "안 닫음")], cx)]),
                    srow("뒤에 있을 때 벨이 울리면 작업표시줄 깜빡임", None, vec![self.sswitch("terminal", "bell_flash", t.bell_flash, cx)]),
                ],
            ),
        ]
    }

    /// 찾아보기: the folder picker on its own thread (a test run: NOOK_SMOKE_PICK), then saved as start_dir.
    fn browse_start_dir(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if crate::smoke::name().is_some() {
            if let Some(p) = nook::paths::env("NOOK_SMOKE_PICK") {
                self.pick_start_dir(p.to_string_lossy().into_owned(), window, cx);
            }
            return;
        }
        let Some(owner) = crate::hwnd_of(window).map(|h| h as isize) else { return };
        // One Windows dialog at a time (a double click would open two over the window).
        if std::mem::replace(&mut self.picking, true) {
            return;
        }
        let initial = Some(PathBuf::from(&self.config.terminal.start_dir)).filter(|p| !p.as_os_str().is_empty());
        let (tx, rx) = futures::channel::oneshot::channel();
        std::thread::spawn(move || {
            let _ = tx.send(nook::dialog::pick_folder_on_own_thread(owner, initial.as_deref(), "새 탭 시작 폴더"));
        });
        cx.spawn_in(window, async move |ws: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
            let r = rx.await;
            let _ = cx.update(|window, app| {
                ws.update(app, |ws, cx| {
                    ws.picking = false;
                    if let Ok(Some(p)) = r {
                        ws.pick_start_dir(p.to_string_lossy().into_owned(), window, cx);
                    }
                })
            });
        })
        .detach();
    }

    /// A folder chosen for new tabs: saved, and the field shows it (typing in it before is dropped).
    fn pick_start_dir(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(s) = self.settings_win.as_mut() {
            s.dirty.retain(|f| *f != Field::Start);
        }
        self.save_settings_values("terminal", &[("start_dir", Value::from(path))], window, cx);
        self.revert_field(Field::Start, cx);
    }

    fn section_keys(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let capture = self.settings_win.as_ref().and_then(|s| s.capture.clone());
        let rows: Vec<AnyElement> = keymap::actions()
            .map(|&(id, label)| {
                // The keys that run it (one taken by another action first is not shown here; the notice says so).
                let shown = self.keymap.working(id);
                let right: AnyElement = match &capture {
                    Some((cid, msg)) if *cid == id => {
                        let (text, bad) = msg.clone().unwrap_or(("새 키를 누르세요 · Esc 취소".into(), false));
                        div().min_w_0().text_size(px(12.)).text_color(hex(if bad { c().err } else { c().muted })).child(text).into_any_element()
                    }
                    _ => div()
                        .id(SharedString::from(format!("kchip-{id}")))
                        .tooltip(hint("눌러서 바꾸기"))
                        .min_w_0()
                        .min_h(px(26.))
                        .px(px(10.))
                        .py(px(3.))
                        .flex()
                        .items_center()
                        .rounded(px(7.))
                        .bg(hex(c().high))
                        .text_color(hex(c().fg2))
                        .text_size(px(12.))
                        .font_family("Cascadia Mono")
                        .hover(|s| s.bg(hex(c().highest)).text_color(hex(c().fg)))
                        .child(if shown.is_empty() { "키 없음".to_string() } else { shown.join("  ") })
                        .on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| {
                            if let Some(s) = ws.settings_win.as_mut() {
                                s.capture = Some((id, None));
                            }
                            ws.settings_focus_self(window, cx);
                            cx.notify();
                        }))
                        .into_any_element(),
                };
                let off = (!shown.is_empty()).then(|| {
                    icon_button(SharedString::from(format!("koff-{id}")), "✕")
                        .tooltip(hint("끄기"))
                        .text_color(hex(c().muted))
                        .on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| {
                            if let Some(s) = ws.settings_win.as_mut() {
                                s.capture = None;
                            }
                            ws.save_settings_values("keys", &[(id, Value::from(""))], window, cx);
                        }))
                        .into_any_element()
                });
                // As srow: in a narrow window the keys go on to the next line (two keys on two lines if need be) rather
                // than squeezing the name.
                let keys = div().flex_none().max_w_full().flex().items_center().gap(px(10.)).child(right).children(off);
                div().min_h(px(34.)).py(px(4.)).flex().flex_wrap().items_center().gap(px(10.)).child(div().flex_1().min_w(px(84.)).child(label)).child(keys).into_any_element()
            })
            .collect();
        let menu = self.config.terminal.right_click == "menu";
        let mouse: Vec<AnyElement> = [
            ("Ctrl+C", "선택 복사 / 중단"),
            ("우클릭", if menu { "메뉴" } else { "복사 또는 붙여넣기" }),
            ("Shift+우클릭", if menu { "복사 또는 붙여넣기" } else { "메뉴" }),
            ("Ctrl+클릭", "링크 열기"),
            ("탭 가운데 클릭", "탭 닫기"),
            ("파일 끌어 놓기", "경로 붙여넣기"),
        ]
        .into_iter()
        .map(|(k, label)| {
            div()
                .min_h(px(34.))
                .flex()
                .items_center()
                .gap(px(10.))
                .child(div().flex_1().child(label))
                .child(div().h(px(20.)).px(px(6.)).flex().items_center().rounded(px(5.)).bg(hex(c().high)).text_color(hex(c().fg2)).text_size(px(11.)).font_family("Cascadia Mono").child(k))
                .into_any_element()
        })
        .collect();
        vec![self.settings_card(None, rows), self.settings_card(Some("마우스·고정"), mouse)]
    }

    fn section_accounts(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let ws_label = match self.active_space() {
            Some(s) if self.spaces.len() > 1 => format!("{} ", s.name),
            _ => String::new(),
        };
        [(Vendor::Claude, "Claude"), (Vendor::Codex, "Codex")]
            .into_iter()
            .map(|(v, label)| {
                let sel = self.selected_name(v, &self.active_ws);
                let mut rows: Vec<AnyElement> = self
                    .accounts
                    .iter()
                    .filter(|a| a.vendor == v)
                    .map(|a| {
                        let on = sel.as_deref() == Some(a.name.as_str());
                        let name = a.name.clone();
                        let radio = div()
                            .id(SharedString::from(format!("radio-{}-{}", v.key(), a.name)))
                            .flex_none()
                            .w(px(18.))
                            .h(px(18.))
                            .rounded_full()
                            .border(px(if on { 5. } else { 2. }))
                            .border_color(hex(if on { c().accent } else { c().muted }))
                            .on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| ws.select_account(v, &name, window, cx)));
                        srow(accounts::display_name(&a.name), Some(a.dir.to_string_lossy().into_owned()), vec![radio.into_any_element()])
                    })
                    .collect();
                rows.push(srow("", None, vec![button(format!("s-add-{}", v.key()), format!("+ {label} 계정 추가"), true).on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| {
                    ws.close_settings(window, cx);
                    ws.ask_add_account(v, window, cx);
                })).into_any_element()]));
                self.settings_card(Some(&format!("{label} · {ws_label}쓸 계정")), rows)
            })
            .collect()
    }

    fn section_workspaces(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let one = self.spaces.len() <= 1;
        let mut rows: Vec<AnyElement> = self
            .spaces
            .iter()
            .map(|s| {
                let (id1, id2) = (s.id.clone(), s.id.clone());
                div()
                    .min_h(px(40.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(home::avatar(s, 22., 7., 12.))
                    .child(div().flex_1().min_w(px(48.)).overflow_hidden().whitespace_nowrap().text_ellipsis().child(s.name.clone()))
                    .child(div().max_w(relative(0.45)).text_size(px(12.)).text_color(hex(c().muted)).font_family("Cascadia Mono").overflow_hidden().whitespace_nowrap().text_ellipsis().child(s.path.clone()))
                    .child(button(format!("s-rename-{}", s.id), "이름", true).on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| {
                        ws.close_settings(window, cx);
                        ws.ask_rename_ws(&id1, window, cx);
                    })))
                    .child(button(format!("s-remove-{}", s.id), "빼기", !one).when(!one, |d| {
                        d.on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| {
                            ws.close_settings(window, cx);
                            ws.ask_close_ws(&id2, window, cx);
                        }))
                    }))
                    .into_any_element()
            })
            .collect();
        rows.push(srow("", None, vec![button("s-add-ws", "+ 작업 공간 추가", true).on_click(cx.listener(|ws, _: &ClickEvent, window, cx| {
            ws.close_settings(window, cx);
            ws.add_ws(window, cx);
        })).into_any_element()]));
        vec![self.settings_card(None, rows)]
    }

    fn section_orchestration(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let o = self.config.orchestration.clone();
        let Some((astra, chat)) = self.settings_win.as_ref().map(|s| (s.astra.clone(), s.chat.clone())) else { return vec![] };
        let depth: &[(&str, &str)] = &[("auto", "자동"), ("high", "high"), ("xhigh", "xhigh")];
        let rounds = |d: i64| move |ws: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>| {
            let v = (ws.config.orchestration.max_fix_rounds as i64 + d).clamp(1, 3);
            ws.save_settings_values("orchestration", &[("max_fix_rounds", Value::from(v))], window, cx);
        };
        vec![
            self.settings_card(
                Some("기획"),
                vec![
                    srow("실행", None, vec![self.sseg("o-plan", "orchestration", "plan_mode", o.plan_mode.clone(), &[("auto", "자동"), ("always", "항상"), ("never", "안 함")], cx)]),
                    srow("모델", Some("Neon".into()), vec![]),
                    srow("깊이", None, vec![self.sseg("o-pdepth", "orchestration", "plan_depth", o.plan_depth.clone(), depth, cx)]),
                ],
            ),
            self.settings_card(
                Some("코딩"),
                vec![
                    srow("모델", None, vec![self.sseg("o-coder", "orchestration", "coder", o.coder.clone(), &[("auto", "자동"), ("opus", "Opus 고정")], cx)]),
                    srow("깊이", None, vec![self.sseg("o-cdepth", "orchestration", "code_effort", o.code_effort.clone(), depth, cx)]),
                ],
            ),
            self.settings_card(
                Some("검수"),
                vec![
                    srow("엔진", None, vec![self.sseg("o-review", "orchestration", "review", o.review.clone(), &[("auto", "자동"), ("astra", "Astra"), ("astra+neon", "Astra+Neon"), ("neon", "Neon")], cx)]),
                    srow("Carbon 허용", None, vec![self.sswitch("orchestration", "allow_carbon", o.allow_carbon, cx)]),
                    srow("Astra 모델", None, vec![field(astra)]),
                    srow("Astra 깊이", None, vec![self.sseg("o-aeffort", "orchestration", "astra_effort", o.astra_effort.clone(), &[("high", "high"), ("xhigh", "xhigh")], cx)]),
                ],
            ),
            self.settings_card(
                Some("반복"),
                vec![srow("고치기 최대 횟수", None, vec![self.stepper("o-rounds", o.max_fix_rounds.to_string(), rounds(-1), rounds(1), cx)])],
            ),
            self.settings_card(
                Some("단톡방"),
                vec![
                    srow("AI들의 대화", Some("OpenCode가 연결됐을 때만".into()), vec![self.sswitch("orchestration", "progress_chat", o.progress_chat, cx)]),
                    srow("대사 모델", None, vec![field(chat)]),
                ],
            ),
            self.settings_card(
                Some("오케스트레이션 표시"),
                vec![
                    srow("어떤 AI가 언제 일했는지 보이기", Some("펼친 사이드바 아래쪽".into()), vec![self.sswitch("orchestration", "show_tracks", o.show_tracks, cx)]),
                    srow("모양", None, vec![self.sseg("o-tracks", "orchestration", "tracks_style", o.tracks_style.clone(), &[("today", "오늘 + 최근 15분"), ("one", "한 줄로 모으기")], cx)]),
                ],
            ),
        ]
    }

    /// (open, section, the shortcut-recording message). For smokes.
    pub fn settings_state(&self) -> (bool, String, Option<String>) {
        match self.settings_win.as_ref() {
            Some(s) => (true, s.section.to_string(), s.capture.as_ref().and_then(|c| c.1.as_ref().map(|m| m.0.clone()))),
            None => (false, String::new(), None),
        }
    }

    /// Moves to a section, starts recording a key, or types into a field. For smokes.
    pub fn settings_test(&mut self, section: Option<&'static str>, record: Option<&'static str>, cx: &mut Context<Self>) {
        if let Some(s) = self.settings_win.as_mut() {
            if let Some(sec) = section {
                s.section = sec;
            }
            if let Some(id) = record {
                s.capture = Some((id, None));
            }
        }
        cx.notify();
    }

    /// The Astra model field (smokes type into it).
    pub fn settings_astra_field(&self) -> Option<Entity<TextInput>> {
        self.field_input(Field::Astra)
    }
}
