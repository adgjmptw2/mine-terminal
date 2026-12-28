//! The left side (mine's ui/sidebar.js): a narrow strip by default (workspace avatars with their dot, add, widen,
//! settings), or the wide sidebar (workspaces: the one in front as a card with its folder, branch and tabs, the others
//! as rows). Right click on a workspace: its menu. Ctrl+Shift+B switches.

use super::*;
use super::home::avatar;
use gpui::AnyElement;


/// A small square button with a glyph (the strip's and the footer's).
fn side_button(id: &'static str, glyph: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_none()
        .w(px(28.))
        .h(px(28.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(7.))
        // On glass the window's picture shows behind them: the brighter grey on a little of the panel colour, so a light
        // picture does not swallow them.
        .text_color(hex(if c().glass { c().fg2 } else { c().muted }))
        .when(c().glass, |d| d.bg(gpui::Hsla::from(gpui::rgb(c().panel)).opacity(0.5)))
        .hover(|s| s.bg(ink(0.08)).text_color(hex(c().fg)))
        .child(glyph)
}

impl Workspace {
    /// A workspace's dot: its strongest agent state, else a bell or unread output in one of its tabs.
    fn ws_badge(&self, id: &str) -> Option<u32> {
        let panes: Vec<PaneId> = self.tabs.iter().filter(|t| t.ws == id).flat_map(|t| t.root.pane_ids()).collect();
        if let Some(s) = self.shown_state(&panes) {
            match s.state {
                crate::agent_state::State::Finished => return Some(c().ok),
                crate::agent_state::State::Waiting | crate::agent_state::State::Running => return Some(c().accent),
                _ => {}
            }
        }
        let tabs = self.tabs.iter().filter(|t| t.ws == id);
        let (mut bell, mut unread) = (false, false);
        for t in tabs {
            bell |= t.bell;
            unread |= t.unread;
        }
        if bell { Some(c().warn) } else if unread { Some(c().fg2) } else { None }
    }

    /// The workspace's branch: from its focused panes first, then any pane; with none open, the last one reported.
    fn branch_of(&self, id: &str) -> Option<String> {
        let tabs: Vec<&Tab> = self.tabs.iter().filter(|t| t.ws == id).collect();
        let focused = tabs.iter().filter_map(|t| self.panes.get(&t.focus));
        let any = self.panes.values().filter(|p| tabs.iter().any(|t| t.id == p.tab));
        // The remembered one only when no pane of it is open (open panes say what is true now).
        if tabs.is_empty() { self.ws_branch.get(id).cloned() } else { focused.chain(any).find_map(|p| p.branch.clone()) }
    }

    pub(super) fn render_side(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if self.sidebar_wide { self.render_wide(window, cx) } else { self.render_rail(cx) }
    }

    fn render_rail(&mut self, cx: &mut Context<Self>) -> AnyElement {
        // Scrolls when the workspaces do not fit (16 in a short window); the buttons below stay.
        let mut list = div().id("rail-list").w_full().flex_shrink(1.).min_h_0().overflow_y_scroll().flex().flex_col().items_center().gap(px(6.)).py(px(2.));
        for s in &self.spaces {
            let on = s.id == self.active_ws;
            let (id, menu_id) = (s.id.clone(), s.id.clone());
            let badge = self.ws_badge(&s.id);
            list = list.child(
                div()
                    .id(SharedString::from(format!("rail-{}", s.id)))
                    .relative()
                    .flex_none()
                    .w_full()
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .group("rail-ws")
                    // The workspace in front: a short accent bar on the window's edge.
                    .when(on, |d| d.child(div().absolute().left_0().top(px(6.)).w(px(3.)).h(px(16.)).rounded_r(px(3.)).bg(hex(c().accent))))
                    .child(
                        div()
                            .relative()
                            .child(avatar(s, 26., 8., 12.).when(!on, |d| d.opacity(0.62)))
                            .children(badge.map(|c| div().absolute().top(px(-2.)).right(px(-2.)).w(px(8.)).h(px(8.)).rounded_full().bg(hex(c)).border_2().border_color(hex(crate::theme::c().bg)))),
                    )
                    .on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| ws.switch_ws(&id, window, cx)))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |ws, ev: &MouseDownEvent, _, cx| ws.ws_menu(&menu_id, ev.position, cx))),
            );
        }
        list = list.child(
            div()
                .id("rail-add")
                .tooltip(hint("작업 공간 추가"))
                .flex_none()
                .w(px(26.))
                .h(px(26.))
                .rounded(px(8.))
                .flex()
                .items_center()
                .justify_center()
                .text_color(hex(c().muted))
                .border_1()
                .border_color(hex(c().line))
                .hover(|s| s.bg(ink(0.08)).text_color(hex(c().fg)))
                .child("+")
                .on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.add_ws(window, cx))),
        );
        div()
            .flex_none()
            .w(px(40.))
            .h_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.))
            .pt(px(6.))
            .pb(px(8.))
            .font_family(ui_font())
            .text_size(px(13.))
            .child(list)
            .child(div().flex_1())
            .child(side_button("side-wide", "»").on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.toggle_sidebar(window, cx))))
            .child(side_button("side-settings", "⚙").font_family("Segoe UI Symbol").on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.run(Action::Settings, window, cx))))
            .into_any_element()
    }

    fn render_wide(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let mut list = div().id("side-list").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap(px(4.));
        for s in &self.spaces {
            let tabs: Vec<&Tab> = self.tabs.iter().filter(|t| t.ws == s.id).collect();
            let (id, menu_id) = (s.id.clone(), s.id.clone());
            if s.id != self.active_ws {
                let badge = self.ws_badge(&s.id);
                list = list.child(
                    div()
                        .id(SharedString::from(format!("side-ws-{}", s.id)))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(12.))
                        .min_w_0()
                        .hover(|d| d.bg(ink(0.04)))
                        .child(avatar(s, 22., 7., 12.))
                        .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().font_weight(FontWeight::MEDIUM).child(s.name.clone()))
                        .children(badge.map(|c| div().flex_none().w(px(8.)).h(px(8.)).rounded_full().bg(hex(c))))
                        .child(div().flex_none().text_size(px(12.)).text_color(hex(c().muted)).child(tabs.len().to_string()))
                        .on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| ws.switch_ws(&id, window, cx)))
                        .on_mouse_down(MouseButton::Right, cx.listener(move |ws, ev: &MouseDownEvent, _, cx| ws.ws_menu(&menu_id, ev.position, cx))),
                );
                continue;
            }
            let chip = |text: String, color: u32| {
                div()
                    .flex_shrink(1.)
                    .min_w_0()
                    .h(px(20.))
                    .px(px(8.))
                    .rounded_full()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .line_height(px(20.))
                    .text_size(px(12.))
                    .font_family("Cascadia Mono")
                    .text_color(hex(color))
                    .bg(hex(color).opacity(0.16))
                    .child(text)
            };
            // The list scrolls: its cards and rows keep their height (not squeezed to fit).
            let mut card = div()
                .id(SharedString::from(format!("side-card-{}", s.id)))
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(2.))
                .pt(px(8.))
                .px(px(6.))
                .pb(px(6.))
                .rounded(px(12.))
                .bg(c().glass(c().surface_card))
                .shadow(vec![BoxShadow { color: hex(c().line_card), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(1.), inset: true }])
                .on_mouse_down(MouseButton::Right, cx.listener(move |ws, ev: &MouseDownEvent, _, cx| ws.ws_menu(&menu_id, ev.position, cx)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .px(px(4.))
                        .min_w_0()
                        .child(avatar(s, 22., 7., 12.))
                        .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().font_weight(FontWeight::SEMIBOLD).child(s.name.clone()))
                        .child(div().flex_none().text_size(px(12.)).text_color(hex(c().muted)).child(format!("탭 {}", tabs.len()))),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(4.))
                        .pt(px(4.))
                        .pb(px(6.))
                        .pl(px(34.))
                        .pr(px(4.))
                        .min_w_0()
                        .child(chip(s.path.clone(), c().chip_folder))
                        .children(self.branch_of(&s.id).map(|b| chip(b, c().chip_branch))),
                );
            for t in &tabs {
                let tab_id = t.id;
                let on = self.active_tab().is_some_and(|a| a.id == t.id);
                let n = t.root.pane_ids().len();
                let shown = self.tab_shown(t);
                let agent_glyph = shown.as_ref().and_then(|s| glyph(s.state));
                let dot = if agent_glyph.is_some() { None } else if t.bell { Some(c().warn) } else if t.unread { Some(c().accent) } else { None };
                let state_color = |st: crate::agent_state::State| match st {
                    crate::agent_state::State::Waiting => c().accent,
                    crate::agent_state::State::Finished => c().ok,
                    _ => c().muted,
                };
                card = card.child(
                    div()
                        .id(("side-tab", t.id))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .h(px(30.))
                        .px(px(8.))
                        .rounded(px(9.))
                        .min_w_0()
                        .text_color(if on { hex(c().fg) } else { hex(c().fg2) })
                        .when(on, |d| d.bg(hex(c().surface_sel)))
                        .when(!on, |d| d.hover(|s| s.bg(ink(0.04))))
                        .child(div().flex_none().w(px(12.)).flex().justify_center().children(dot.map(|c| div().w(px(6.)).h(px(6.)).rounded_full().bg(hex(c)))).children(agent_glyph))
                        // A shell has its >_ (as in home), so every row's name starts in the same place.
                        .child(match self.panes.get(&t.focus).map_or(Kind::Shell, |p| p.face()) {
                            Kind::Shell => div().flex_none().w(px(14.)).text_size(px(11.)).text_color(hex(c().muted)).child(">_"),
                            k => div().flex_none().w(px(14.)).flex().justify_center().child(crate::assets::logo(k, 14.)),
                        })
                        .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(self.tab_title(t)))
                        .when_some(shown.filter(|s| !s.label.is_empty()), |d, s| d.child(div().flex_none().text_size(px(12.)).text_color(hex(state_color(s.state))).child(s.label)))
                        .when(n > 1 && self.tab_shown(t).is_none(), |d| d.child(div().flex_none().text_size(px(12.)).text_color(hex(c().muted)).child(format!("칸 {n}"))))
                        .on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| ws.activate_id(tab_id, window, cx))),
                );
            }
            let key = self.keymap.working("new-tab").into_iter().next();
            card = card.child(
                div()
                    .id("side-new-tab")
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(px(9.))
                    .text_color(hex(c().muted))
                    .hover(|s| s.bg(ink(0.04)))
                    .child(div().flex_none().w(px(12.)).flex().justify_center().child("+"))
                    .child(div().flex_1().child("새 탭"))
                    .children(key.map(|k| div().flex_none().text_size(px(11.)).font_family("Cascadia Mono").child(k)))
                    .on_click(cx.listener(|ws, _: &ClickEvent, window, cx| {
                        ws.new_tab(window, cx);
                    })),
            );
            list = list.child(card);
        }
        // 새 세션: the four agents (Shift: beside the focused pane).
        let mut launch = div().flex().flex_col().gap(px(2.));
        for (kind, label) in [(Kind::Claude, "Claude"), (Kind::Codex, "Codex"), (Kind::Agy, "agy"), (Kind::Opencode, "OpenCode")] {
            // The account a new tab here would use, when not the default one (mine's sidebar).
            let vendor = match kind {
                Kind::Claude => Some(nook::accounts::Vendor::Claude),
                Kind::Codex => Some(nook::accounts::Vendor::Codex),
                _ => None,
            };
            let acct = vendor.and_then(|v| self.selected_name(v, &self.active_ws)).filter(|n| n != "default");
            let tip: SharedString = format!("{label} 새 탭 (Shift: 오른쪽 분할)").into();
            launch = launch.child(
                div()
                    .id(SharedString::from(format!("side-launch-{kind:?}")))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(px(9.))
                    .text_color(hex(c().fg2))
                    .hover(|s| s.bg(ink(0.04)))
                    .child(crate::assets::logo(kind, 18.))
                    .child(div().flex_none().child(label))
                    .children(acct.map(|n| {
                        div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_size(px(12.)).text_color(hex(c().muted)).child(accounts::display_name(&n))
                    }))
                    .tooltip(move |_, cx| cx.new(|_| super::Hint(tip.clone())).into())
                    .on_click(cx.listener(move |ws, ev: &ClickEvent, window, cx| ws.launch(kind, ev.modifiers().shift, window, cx))),
            );
        }
        let new_head = div().pl(px(6.)).text_size(px(12.)).text_color(hex(c().muted)).child("새 세션");
        let head = div()
            .flex()
            .items_center()
            .justify_between()
            .pl(px(6.))
            .text_size(px(12.))
            .text_color(hex(c().muted))
            .child("작업 공간")
            .child(side_button("side-add", "+").tooltip(hint("작업 공간 추가")).on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.add_ws(window, cx))));
        let foot = div()
            .flex()
            .items_center()
            .child(side_button("side-narrow", "«").on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.toggle_sidebar(window, cx))))
            .child(div().flex_1())
            .child(side_button("side-settings", "⚙").font_family("Segoe UI Symbol").on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.run(Action::Settings, window, cx))));
        div()
            .flex_none()
            .w(px(268.))
            .ml(px(8.))
            .mb(px(8.))
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .rounded(px(16.))
            .bg(if c().glass { c().glass(c().panel) } else { hex(c().surface_low) })
            .shadow(vec![BoxShadow { color: ink(0.04), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(1.), inset: true }])
            .font_family(ui_font())
            .text_size(px(13.))
            .text_color(hex(c().fg))
            .child(new_head)
            .child(launch)
            .child(head)
            .child(list)
            .children(self.render_tracks(window, cx))
            .child(foot)
            .into_any_element()
    }
}
