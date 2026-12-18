//! The home screen (the pinned 홈 tab; mine's ui/home.js): the time, one line on the sessions, then three cards —
//! the open sessions in every workspace, a new session in this one, and the workspaces. Shown at start, after a
//! workspace's last tab closes, and from 홈. Its clock has one timer, to the next minute, only while home shows and the
//! window is in front.

use std::time::Duration;

use super::*;
use crate::workspace_model::{color_of, Space};

const DAYS: [&str; 7] = ["일", "월", "화", "수", "목", "금", "토"];

/// (year, month, day, hour, minute, second) now, local time.
fn now() -> (i32, u32, u32, u32, u32, u32) {
    let s = nook::pipeline::local_now();
    let n = |a: usize, b: usize| s.get(a..b).and_then(|x| x.parse::<u32>().ok()).unwrap_or(0);
    (n(0, 4) as i32, n(5, 7), n(8, 10), n(11, 13), n(14, 16), n(17, 19))
}

/// 0 = Sunday (Sakamoto's method).
fn weekday(y: i32, m: u32, d: u32) -> usize {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if m < 3 { y - 1 } else { y };
    ((y + y / 4 - y / 100 + y / 400 + T[(m as usize).clamp(1, 12) - 1] + d as i32).rem_euclid(7)) as usize
}

fn clock_text(h: u32, m: u32) -> String {
    format!("{h:02}:{m:02}")
}

fn date_text(y: i32, m: u32, d: u32) -> String {
    format!("{m}월 {d}일 {}요일", DAYS[weekday(y, m, d)])
}

impl Workspace {
    /// The clock or date; over a picture with a soft copy under it (mine's .hhero text-shadow: dark, or light on a
    /// light theme; gpui draws no text shadow).
    fn hero_text(&self, text: String, size: f32, weight: FontWeight, color: u32) -> gpui::Div {
        let line = |t: String, col: Hsla| div().text_size(px(size)).font_weight(weight).when(size > 20., |d| d.line_height(relative(1.04))).text_color(col).whitespace_nowrap().child(t);
        if !self.has_picture() {
            return div().child(line(text, hex(color)));
        }
        let shade = if c().dark { gpui::black().opacity(0.45) } else { gpui::white().opacity(0.65) };
        div().relative().child(div().absolute().top(px(2.)).left_0().child(line(text.clone(), shade))).child(line(text, hex(color)))
    }
}

/// A workspace's letter on its colour (mine's avatar), `size` px square.
pub(super) fn avatar(s: &Space, size: f32, radius: f32, text: f32) -> gpui::Div {
    let (bg, fg) = color_of(&s.color, !c().dark);
    let letter: String = s.name.trim().chars().next().map_or("?".into(), |c| c.to_string());
    div()
        .flex_none()
        .w(px(size))
        .h(px(size))
        .rounded(px(radius))
        .flex()
        .items_center()
        .justify_center()
        .bg(hex(bg))
        .text_color(hex(fg))
        .text_size(px(text))
        .font_weight(FontWeight::BOLD)
        .child(letter)
}

impl Workspace {
    /// Starts the clock if home shows with the window in front. One timer at most: a wait already set (home left and
    /// shown again within the minute) is used again; it ends by itself at the minute when home is not showing.
    pub(super) fn start_clock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active.is_some() || !self.front {
            return;
        }
        self.clock_running = true;
        if self.clock_waiting {
            return;
        }
        self.clock_waiting = true;
        cx.spawn_in(window, async move |ws: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
            loop {
                let (.., sec) = now();
                cx.background_executor().timer(Duration::from_millis((60 - sec.min(59)) as u64 * 1000 + 50)).await;
                let keep = cx.update(|_, app| {
                    ws.update(app, |ws, cx| {
                        let keep = ws.active.is_none() && ws.front;
                        (ws.clock_running, ws.clock_waiting) = (keep, keep);
                        if keep {
                            cx.notify();
                        }
                        keep
                    })
                });
                if !matches!(keep, Ok(Ok(true))) {
                    break;
                }
            }
        })
        .detach();
    }

    /// A tab came to the front or the window went behind: the clock is off at once (a timer still waiting wakes once
    /// at the minute and ends without drawing).
    pub(super) fn stop_clock(&mut self) {
        self.clock_running = false;
    }

    /// The clock's timer is set (tests: none while a tab is in front).
    pub fn clock_pending(&self) -> bool {
        self.clock_running
    }

    /// "열린 세션 3개 · 확인 대기 1 · 작업 중 1 · 끝남 1" (mine's summary): the counts by each tab's strongest state.
    fn summary(&self) -> Vec<(String, Option<u32>)> {
        use crate::agent_state::State;
        if self.tabs.is_empty() {
            return vec![("열린 세션 없음".into(), None)];
        }
        let (mut waiting, mut running, mut finished) = (0, 0, 0);
        for t in &self.tabs {
            match self.shown_state(&t.root.pane_ids()).map(|s| s.state) {
                Some(State::Waiting) => waiting += 1,
                Some(State::Running) => running += 1,
                Some(State::Finished) => finished += 1,
                _ => {}
            }
        }
        let mut parts = vec![(format!("열린 세션 {}개", self.tabs.len()), None)];
        if waiting > 0 {
            parts.push((format!("확인 대기 {waiting}"), Some(c().accent)));
        }
        if running > 0 {
            parts.push((format!("작업 중 {running}"), None));
        }
        if finished > 0 {
            parts.push((format!("끝남 {finished}"), Some(c().ok)));
        }
        parts
    }

    pub(super) fn render_home(&mut self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (y, mo, d, h, mi, _) = now();
        let vw = f32::from(window.viewport_size().width);
        let right = self.right_width(vw);
        let width = vw - if self.sidebar_wide { 276. } else { 40. } - if right > 0. { right + 8. } else { 0. };
        let card = |label: &'static str| {
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .min_w_0()
                .pt(px(6.))
                .px(px(8.))
                .pb(px(10.))
                .rounded(px(16.))
                .bg(c().glass(c().surface_card))
                .shadow(vec![c().rim().unwrap_or(BoxShadow { color: hex(c().line_card), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(1.), inset: true })])
                .child(div().h(px(32.)).flex().items_center().gap(px(8.)).px(px(8.)).text_size(px(12.)).text_color(hex(c().muted)).child(label))
        };
        let row = |id: SharedString| {
            div().id(id).flex_none().flex().items_center().gap(px(9.)).h(px(36.)).px(px(8.)).rounded(px(9.)).min_w_0().text_color(hex(c().fg)).hover(|s| s.bg(ink(0.04)))
        };
        // At least a short name's room: a long title beside it is cut first (it used to take the whole row).
        let dim = |t: String| div().flex_1().min_w(px(40.)).overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.)).text_color(hex(c().muted)).child(t);
        let title = |t: String| div().flex_shrink(1.).min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(t);

        // Open sessions, every workspace.
        let mut sessions = card("열린 세션");
        if self.tabs.is_empty() {
            sessions = sessions.child(div().pt(px(6.)).px(px(8.)).pb(px(10.)).text_size(px(12.)).text_color(hex(c().muted)).child("없음"));
        }
        let state_cell = |s: Option<agents::Shown>, fallback: String| {
            use crate::agent_state::State;
            let (text, color, bold) = match &s {
                Some(s) => (s.label.clone(), if s.state == State::Waiting { c().accent } else if s.state == State::Finished { c().ok } else { c().muted }, s.state == State::Waiting),
                None => (fallback, c().muted, false),
            };
            div().flex_none().text_size(px(12.)).text_color(hex(color)).when(bold, |d| d.font_weight(FontWeight::SEMIBOLD)).child(text)
        };
        for t in &self.tabs {
            let tab_id = t.id;
            let ws_name = self.space(&t.ws).map(|s| s.name.clone()).unwrap_or_default();
            let shown = self.tab_shown(t);
            let g = shown.as_ref().and_then(|s| glyph(s.state));
            let dot = if g.is_some() { None } else if t.bell { Some(c().warn) } else if t.unread { Some(c().accent) } else { None };
            let kind = self.panes.get(&t.focus).map_or(Kind::Shell, |p| p.face());
            sessions = sessions.child(
                row(format!("home-tab-{tab_id}").into())
                    .child(div().flex_none().w(px(12.)).flex().children(dot.map(|c| div().w(px(6.)).h(px(6.)).rounded_full().bg(hex(c)))).children(g))
                    .child(match kind {
                        // A shell shows the same mark as its row in 새 세션 (not a blank).
                        Kind::Shell => div().flex_none().w(px(16.)).text_color(hex(c().muted)).text_size(px(12.)).child(">_"),
                        _ => div().flex_none().w(px(16.)).flex().justify_center().child(crate::assets::logo(kind, 14.)),
                    })
                    .child(title(self.tab_title(t)))
                    .child(dim(ws_name))
                    .child(state_cell(shown, String::new()))
                    .on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| ws.activate_id(tab_id, window, cx))),
            );
        }
        // A new session in this workspace.
        let here = self.active_space().cloned();
        let mut start = card("새 세션");
        if let Some(s) = &here {
            start = start.child(
                div()
                    .absolute()
                    .top(px(6.))
                    .right(px(16.))
                    // Right of the card's title, whatever the card's width.
                    .left(px(80.))
                    .h(px(32.))
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .text_color(hex(c().fg2))
                    .child(avatar(s, 16., 5., 10.))
                    // A long name ends in … (it must not run over the card's title).
                    .child(div().min_w_0().max_w(px(160.)).overflow_hidden().whitespace_nowrap().text_ellipsis().child(s.name.clone())),
            );
        }
        start = start.relative();
        for (kind, label, action) in [
            (Kind::Shell, "PowerShell", "new-tab"),
            (Kind::Claude, "Claude", "new-claude"),
            (Kind::Codex, "Codex", "new-codex"),
            (Kind::Agy, "agy", "new-agy"),
            (Kind::Opencode, "OpenCode", "new-opencode"),
        ] {
            let key = self.keymap.working(action).into_iter().next();
            let vendor = match kind {
                Kind::Claude => Some(nook::accounts::Vendor::Claude),
                Kind::Codex => Some(nook::accounts::Vendor::Codex),
                _ => None,
            };
            let acct = vendor.map(|v| self.selected_name(v, &self.active_ws).filter(|n| n != "default").unwrap_or_else(|| "기본".into()));
            let icon = if kind == Kind::Shell {
                div().flex_none().w(px(16.)).text_color(hex(c().muted)).text_size(px(12.)).child(">_")
            } else {
                div().flex_none().w(px(16.)).flex().justify_center().child(crate::assets::logo(kind, 14.))
            };
            start = start.child(
                row(SharedString::from(format!("home-new-{action}")))
                    .child(icon)
                    .child(title(label.into()))
                    .child(dim(acct.unwrap_or_default()))
                    .children(key.map(|k| div().flex_none().text_size(px(11.)).text_color(hex(c().muted)).font_family("Cascadia Mono").child(k)))
                    .on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| {
                        ws.new_tab_kind(kind, window, cx);
                    }))
                    .when_some(vendor, |d, v| d.on_mouse_down(MouseButton::Right, cx.listener(move |ws, ev: &MouseDownEvent, _, cx| ws.account_menu(Some(v), ev.position, cx)))),
            );
        }
        // The workspaces.
        let mut spaces = card("작업 공간");
        for s in &self.spaces {
            let id = s.id.clone();
            let menu_id = s.id.clone();
            let n = self.tabs.iter().filter(|t| t.ws == s.id).count();
            let panes: Vec<PaneId> = self.tabs.iter().filter(|t| t.ws == s.id).flat_map(|t| t.root.pane_ids()).collect();
            let shown = self.shown_state(&panes);
            spaces = spaces.child(
                row(format!("home-ws-{id}").into())
                    .when(s.id == self.active_ws, |d| d.bg(hex(c().surface_sel)))
                    .child(avatar(s, 22., 7., 12.))
                    .child(title(s.name.clone()))
                    .child(dim(s.path.clone()).font_family("Cascadia Mono"))
                    .child(state_cell(shown, format!("탭 {n}")))
                    .on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| ws.switch_ws(&id, window, cx)))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |ws, ev: &MouseDownEvent, _, cx| ws.ws_menu(&menu_id, ev.position, cx))),
            );
        }
        spaces = spaces.child(
            row("home-add-ws".into())
                .text_color(hex(c().muted))
                .child(div().flex_none().w(px(16.)).flex().justify_center().child("+"))
                .child(title("작업 공간 추가".into()))
                .on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.add_ws(window, cx))),
        );
        // Two columns when there is room (mine: under 760 px, one).
        let grid = if width >= 760. {
            div()
                .flex()
                .items_start()
                .gap(px(14.))
                .child(div().flex_1().min_w_0().child(sessions))
                .child(div().w(relative(0.43)).flex_none().flex().flex_col().gap(px(14.)).child(start).child(spaces))
                .into_any_element()
        } else {
            div().flex().flex_col().gap(px(14.)).child(sessions).child(start).child(spaces).into_any_element()
        };
        div()
            .id("home")
            .track_focus(&self.home_focus)
            .size_full()
            .overflow_y_scroll()
            .pt(px(24.))
            .px(px(24.))
            .pb(px(32.))
            .flex()
            .flex_col()
            .font_family(ui_font())
            .text_size(px(13.))
            .child(
                div()
                    .w_full()
                    .max_w(px(860.))
                    .mx_auto()
                    .my_auto()
                    .flex()
                    .flex_col()
                    .gap(px(24.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .px(px(4.))
                            .child(self.hero_text(clock_text(h, mi), 56., FontWeight::LIGHT, c().fg))
                            .child(div().mt(px(4.)).child(self.hero_text(date_text(y, mo, d), 13., FontWeight::NORMAL, c().fg2)))
                            .child(div().mt(px(10.)).flex().gap(px(4.)).text_color(hex(c().fg2))
                                // Over a picture the summary sits on a frosted pill (mine's has-wallpaper .hline).
                                .when(self.has_picture(), |d| {
                                    d.self_start().px(px(12.)).py(px(4.)).rounded_full().bg(hex(c().panel).opacity(0.62)).shadow(vec![c().rim().unwrap_or(BoxShadow { color: hex(c().line), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(1.), inset: true })])
                                })
                                .children(self.summary().into_iter().enumerate().map(|(i, (t, c))| {
                                let text = if i == 0 { t } else { format!("· {t}") };
                                div().when_some(c, |d, c| d.text_color(hex(c)).font_weight(FontWeight::SEMIBOLD)).child(text)
                            }))),
                    )
                    .child(grid),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_read_like_mine() {
        assert_eq!(date_text(2026, 12, 14), "12월 14일 월요일");
        assert_eq!(date_text(2024, 2, 29), "2월 29일 목요일");
        assert_eq!(date_text(2000, 1, 1), "1월 1일 토요일");
        assert_eq!(clock_text(9, 5), "09:05");
    }
}
