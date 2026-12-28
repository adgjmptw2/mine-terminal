//! The title strip: 홈, the pill tabs, ▾ for the tabs out of sight, +, the drag area and the window buttons
//! (titlebar.rs picks how much each tab shows). A tab's title is renamed in place with a double-click (Enter or
//! leaving keeps it, an empty name goes back to the shell's title, Esc cancels) and tabs are reordered by dragging
//! one sideways, past 6 px so a click or double-click stays a click (mine's ui/panes.js renameTab, dragTab).

use super::*;
use crate::text_input::{InputEvent, TextInput};
use crate::titlebar::Measure;
use gpui::{TextRun, WindowControlArea, font};

/// mine's threshold: below it a press on a tab is a click.
const DRAG_START: f32 = 6.;
/// The width of a tab while its name is being edited (at least).
const RENAME_W: f32 = 200.;

pub(super) struct Rename {
    pub tab: u32,
    pub input: Entity<TextInput>,
    _sub: Subscription,
}

pub(super) struct TabDrag {
    pub tab: u32,
    x0: f32,
    moving: bool,
}

impl Workspace {
    /// Opens the name box on tab `tab_id`'s title, holding its name (or the title shown), all selected.
    pub fn start_rename(&mut self, tab_id: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.iter().find(|t| t.id == tab_id) else { return };
        if self.rename.as_ref().is_some_and(|r| r.tab == tab_id) {
            return;
        }
        let shown = self.tab_title(t);
        // Another tab's name box open: what was typed there is kept first.
        self.finish_rename(true, window, cx);
        self.menu = None;
        let input = cx.new(|cx| TextInput::new(&shown, "", window, cx));
        let sub = cx.subscribe_in(&input, window, |ws, input, ev: &InputEvent, window, cx| {
            // Only the box that is open now (a late blur from one already closed does nothing).
            if ws.rename.as_ref().is_none_or(|r| r.input != *input) {
                return;
            }
            match ev {
                InputEvent::Submit { .. } | InputEvent::Blur => ws.finish_rename(true, window, cx),
                InputEvent::Cancel => ws.finish_rename(false, window, cx),
                InputEvent::Changed => {}
            }
        });
        input.update(cx, |i, cx| i.focus_all(window, cx));
        self.rename = Some(Rename { tab: tab_id, input, _sub: sub });
        cx.notify();
    }

    fn finish_rename(&mut self, save: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = self.rename.take() else { return };
        if save {
            let name = r.input.read(cx).text().trim().to_string();
            if let Some(t) = self.tabs.iter_mut().find(|t| t.id == r.tab) {
                t.name = (!name.is_empty()).then_some(name);
            }
        }
        // The keyboard back to the terminal (unless a click already put it somewhere: the blur case).
        if r.input.read(cx).focus_handle().is_focused(window) || window.focused(cx).is_none() {
            self.focus_active(window, cx);
        }
        cx.notify();
    }

    /// A press on a tab: a double-click renames it; else it is shown, and a drag may start.
    fn tab_down(&mut self, tab_id: u32, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if ev.click_count >= 2 {
            self.tab_drag = None;
            return self.start_rename(tab_id, window, cx);
        }
        self.activate_id(tab_id, window, cx);
        self.tab_drag = Some(TabDrag { tab: tab_id, x0: f32::from(ev.position.x), moving: false });
    }

    pub(super) fn tab_drag_move(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        // The tabs in the strip now (the dragged one must still be one of them: not closed, not another workspace's).
        let here: Vec<u32> = self.ws_indices().iter().map(|&i| self.tabs[i].id).collect();
        let Some(d) = &mut self.tab_drag else { return };
        // The button came up where the window did not see it, or the tab closed meanwhile.
        if ev.pressed_button != Some(MouseButton::Left) || !here.contains(&d.tab) {
            return self.tab_drag_end(window, cx);
        }
        let x = f32::from(ev.position.x);
        if !d.moving && (x - d.x0).abs() < DRAG_START {
            return;
        }
        if !d.moving {
            d.moving = true;
            cx.notify();
        }
        let tab = d.tab;
        // Before the first tab in sight whose middle is right of the pointer; else after the last one in sight.
        let boxes = self.tab_boxes.borrow();
        let mut shown: Vec<(u32, Bounds<Pixels>)> =
            self.tabs.iter().filter(|t| t.id != tab).filter_map(|t| boxes.get(&t.id).map(|b| (t.id, *b))).collect();
        drop(boxes);
        shown.sort_by(|a, b| a.1.origin.x.partial_cmp(&b.1.origin.x).unwrap_or(std::cmp::Ordering::Equal));
        let Some(last) = shown.last().map(|s| s.0) else { return };
        let before = shown.iter().find(|(_, b)| x < f32::from(b.origin.x + b.size.width / 2.)).map(|s| s.0);
        let active_id = self.active_tab().map(|t| t.id);
        let from = self.tabs.iter().position(|t| t.id == tab).unwrap();
        let moved = self.tabs.remove(from);
        let at = match before {
            Some(b) => self.tabs.iter().position(|t| t.id == b).unwrap(),
            None => self.tabs.iter().position(|t| t.id == last).unwrap() + 1,
        };
        self.tabs.insert(at, moved);
        if at != from {
            self.active = active_id.and_then(|id| self.tab_index(id));
            cx.notify();
        }
    }

    pub(super) fn tab_drag_end(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab_drag.take().is_some_and(|d| d.moving) {
            self.refocus(window, cx);
            cx.notify();
        }
    }

    /// Where tab `tab_id` was drawn last (None: out of sight). For smokes.
    pub fn tab_box(&self, tab_id: u32) -> Option<Bounds<Pixels>> {
        self.tab_boxes.borrow().get(&tab_id).copied()
    }

    /// The name box while a tab is being renamed. For smokes.
    pub fn rename_input(&self) -> Option<Entity<TextInput>> {
        self.rename.as_ref().map(|r| r.input.clone())
    }

    /// Tab ids in strip order, and the title each shows. For smokes.
    pub fn tab_titles(&self) -> Vec<(u32, String)> {
        self.tabs.iter().map(|t| (t.id, self.tab_title(t))).collect()
    }

    pub(super) fn render_strip(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active = window.is_window_active();
        let ts = window.text_system().clone();
        let measure = |s: &str, bold: bool| -> f32 {
            let f = gpui::Font { weight: if bold { FontWeight::MEDIUM } else { FontWeight::NORMAL }, ..font(ui_font()) };
            let run = TextRun { len: s.len(), font: f, color: hex(c().fg), background_color: None, underline: None, strikethrough: None };
            f32::from(ts.shape_line(SharedString::from(s.to_string()), px(13.), &[run], None).width)
        };
        // The tabs of the workspace in front only: positions below are in that list, `idx` maps them to `self.tabs`.
        let idx = self.ws_indices();
        let titles: Vec<String> = idx.iter().map(|&i| self.tab_title(&self.tabs[i])).collect();
        let naturals: Vec<f32> = idx
            .iter()
            .zip(&titles)
            .map(|(&i, title)| {
                let t = &self.tabs[i];
                // The mark before the logo: an agent's state glyph, else the unread/bell dot.
                let mark = if self.tab_shown(t).is_some_and(|s| glyph(s.state).is_some()) {
                    10.
                } else if t.unread || t.bell {
                    6.
                } else {
                    0.
                };
                // A tab being renamed is planned with its box's room (stages, the strip's width).
                let natural = titlebar::natural_width(measure(title, Some(i) == self.active), mark);
                if self.rename.as_ref().is_some_and(|r| r.tab == t.id) { natural.max(RENAME_W) } else { natural }
            })
            .collect();
        let n = idx.len();
        let active_pos = self.active.and_then(|a| idx.iter().position(|&i| i == a));
        // What the tabs (and the ▾ button) share: the strip less 홈, its separator, +, the drag area and the buttons.
        // Children with a gap between each: 홈, the separator (with tabs), the tabs, +, the drag area, the chips and three
        // buttons (the ▾ button counts its own gap in `more_w`); the tracks, pipeline and chat buttons (the company build: chat).
        let round = if crate::COMPANY { 1. } else { 3. };
        let children = if n > 0 { 9. } else { 8. } + round;
        let fixed = 8. + 36. + if n > 0 { 9. } else { 0. } + 28. + titlebar::DRAG_MIN + 28. * round + 2. + 46. * 3. + titlebar::TAB_GAP * (children - 1.);
        let avail = f32::from(window.viewport_size().width) - fixed;
        let tabs_nat = naturals.iter().sum::<f32>() + titlebar::TAB_GAP * (n as f32 - 1.).max(0.);
        let small = |s: &str, size: f32| -> f32 {
            let run = TextRun { len: s.len(), font: font(ui_font()), color: hex(c().fg), background_color: None, underline: None, strikethrough: None };
            f32::from(ts.shape_line(SharedString::from(s.to_string()), px(size), &[run], None).width)
        };
        let (chips_full, chips_ring, chips_one) = self.chip_widths(&small);
        // The active tab keeps its ✕'s room even at its least (titlebar::arrange).
        let tabs_min = naturals.iter().map(|w| w.min(titlebar::MIN_TAB)).sum::<f32>()
            + titlebar::TAB_GAP * (n as f32 - 1.).max(0.)
            + active_pos.and_then(|a| naturals.get(a)).map_or(0., |&w| titlebar::active_extra(w));
        let m = Measure { avail, tabs_nat, tabs_min, chips_full, chips_ring, chips_one };
        let stage = titlebar::pick_stage(self.stage.get(), &m);
        self.stage.set(stage);
        // What the chips take in this stage is not the tabs'.
        let avail = avail - [chips_full, chips_ring][..].get(stage as usize).copied().unwrap_or(chips_one);
        // The ▾ button takes room from the tabs when it shows.
        let more_w = 44.;
        let (widths, first, shown) =
            titlebar::arrange(stage, &naturals, if stage >= 4 { avail - more_w } else { avail }, if self.reveal.get() { active_pos } else { None }, self.first_tab.get());
        self.first_tab.set(first);
        let hidden = n - shown;
        // Room the tabs in sight leave unused (a tab being renamed may take it for its box).
        let tabs_avail = if stage >= 4 { avail - more_w } else { avail };
        let used = widths.iter().skip(first).take(shown).sum::<f32>() + titlebar::TAB_GAP * (shown as f32 - 1.).max(0.);
        let rename_spare = self
            .rename
            .as_ref()
            .and_then(|r| idx.iter().position(|&i| self.tabs[i].id == r.tab))
            .and_then(|pos| widths.get(pos))
            .map_or(0., |w| (RENAME_W - w).clamp(0., (tabs_avail - used).max(0.)));
        let chips = self.render_chips(stage, cx);
        // Filled again as the tabs in sight are laid out.
        self.tab_boxes.borrow_mut().clear();
        let dragging = self.tab_drag.as_ref().filter(|d| d.moving).map(|d| d.tab);

        let fg = if active { hex(c().fg2) } else { hex(c().muted) };
        let home_on = self.active.is_none();
        let mut strip = div()
            .h(px(crate::chrome::TITLE_H))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(titlebar::TAB_GAP))
            .pl(px(8.))
            .text_size(px(13.))
            .font_family(ui_font())
            .text_color(fg)
            .child(
                div()
                    .id("home")
                    .flex_none()
                    .w(px(36.))
                    .h(px(titlebar::TAB_H))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .when(home_on, |d| d.bg(c().glass(c().panel)).text_color(hex(c().fg)))
                    .when(!home_on, |d| d.hover(|s| s.bg(ink(0.04))))
                    .child("홈")
                    .on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.activate(None, window, cx))),
            );
        if n > 0 {
            strip = strip.child(div().flex_none().w(px(1.)).h(px(16.)).mx(px(4.)).bg(hex(c().line)));
        }
        // The tabs give way (clipped at their end) rather than anything after them, when a tab being renamed is wider
        // than planned.
        let mut tabs = div().flex().flex_shrink(1.).min_w_0().items_center().gap(px(titlebar::TAB_GAP)).h_full().overflow_hidden();
        for (pos, &i) in idx.iter().enumerate().skip(first).take(shown) {
            let t = &self.tabs[i];
            let on = Some(i) == self.active;
            let ended = t.root.pane_ids().iter().any(|id| self.panes.get(id).is_some_and(|p| p.ended.is_some()));
            let dot = if t.bell { Some(c().warn) } else if t.unread { Some(c().accent) } else { None };
            // An agent's state in the tab wins over the unread dot (mine: the tab's glyph).
            let agent = self.tab_shown(t).and_then(|s| glyph(s.state));
            let dot = if agent.is_some() { None } else { dot };
            let group: SharedString = format!("tab{}", t.id).into();
            // Listeners name the tab, not its place: a tab may close or move between this frame and the click.
            let tab_id = t.id;
            let boxes = Rc::clone(&self.tab_boxes);
            let renaming = self.rename.as_ref().filter(|r| r.tab == tab_id).map(|r| r.input.clone());
            let renaming_this = renaming.is_some();
            // Its whole title under a resting pointer (a squeezed tab shows a few letters); a name typed for it with the
            // program's own after it (mine's tab title).
            let full = match &t.name {
                Some(n) => match self.panes.get(&t.focus).map(pane_title) {
                    Some(auto) if auto != *n => format!("{n} — {auto}"),
                    _ => n.clone(),
                },
                None => titles[pos].clone(),
            };
            let title = match renaming {
                Some(input) => div()
                    .flex_1()
                    .min_w_0()
                    // A press on its edge stays in the box (the tab under it would end the renaming).
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .h(px(22.))
                    .px(px(6.))
                    .rounded(px(7.))
                    .bg(hex(c().field))
                    .border_1()
                    .border_color(hex(c().accent))
                    .line_height(px(20.))
                    .text_color(hex(c().fg))
                    .child(input),
                None => div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .when(on, |d| d.font_weight(FontWeight::MEDIUM))
                    .when(ended, |d| d.italic().text_color(hex(c().muted)))
                    .child(titles[pos].clone()),
            };
            tabs = tabs.child(
                div()
                    .id(("tab", t.id))
                    .relative()
                    .group(group.clone())
                    .flex_none()
                    // A tab being renamed gets room for its box (a short or squeezed tab would leave none), as much as the
                    // strip has spare: it never pushes the tabs after it out of sight (the box scrolls its text).
                    .w(px(if self.rename.as_ref().is_some_and(|r| r.tab == tab_id) { widths[pos] + rename_spare } else { widths[pos] }))
                    .h(px(titlebar::TAB_H))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .pl(px(10.))
                    .pr(px(5.))
                    .rounded_full()
                    .when(!renaming_this, |d| d.tooltip(hint_text(full)))
                    .when(on, |d| d.bg(c().glass(c().panel)).text_color(if active { hex(c().fg) } else { hex(c().muted) }))
                    .when(!on, |d| d.hover(|s| s.bg(ink(0.04))))
                    .when(dragging == Some(tab_id), |d| d.bg(hex(c().high)).opacity(0.75))
                    .child(canvas(move |b, _, _| { boxes.borrow_mut().insert(tab_id, b); }, |_, _, _, _| {}).absolute().size_full())
                    .on_mouse_down(MouseButton::Left, cx.listener(move |ws, ev: &MouseDownEvent, window, cx| ws.tab_down(tab_id, ev, window, cx)))
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |ws, _: &MouseDownEvent, window, cx| ws.ask_close_tab(tab_id, window, cx)),
                    )
                    // While its name is edited the box has the tab to itself (a squeezed tab leaves it room to read).
                    .when(!renaming_this, |d| {
                        d.children(dot.map(|c| div().flex_none().w(px(6.)).h(px(6.)).rounded_full().bg(hex(c))))
                            .children(agent)
                            // The focused pane's picture: an agent's, or the terminal mark (mine's .tlogo).
                            .child(crate::assets::logo(self.panes.get(&t.focus).map_or(Kind::Shell, |p| p.face()), 14.))
                    })
                    .child(title)
                    .when(!renaming_this, |d| d.child(
                        div()
                            .id(("tab-x", t.id))
                            .flex_none()
                            .w(px(20.))
                            .h(px(20.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .text_size(px(11.))
                            .text_color(hex(c().muted))
                            // Another tab's ✕ shows on hover over the end of its name and takes no room: a squeezed tab
                            // keeps a few letters of its name rather than "…" beside an empty space.
                            .when(!on, |d| {
                                d.absolute()
                                    .right(px(5.))
                                    .top(px((titlebar::TAB_H - 20.) / 2.))
                                    .bg(hex(c().high))
                                    .opacity(0.)
                                    .group_hover(group.clone(), |s| s.opacity(1.))
                                    .hover(|s| s.bg(hex(c().highest)).text_color(hex(c().fg)))
                            })
                            .when(on, |d| d.hover(|s| s.bg(ink(0.12)).text_color(hex(c().fg))))
                            .child("✕")
                            .tooltip(hint("탭 닫기"))
                            // Not a press on the tab (that would show it and start a drag).
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                ws.ask_close_tab(tab_id, window, cx);
                            })),
                    )),
            );
        }
        strip = strip.child(tabs.on_scroll(cx.listener(Self::strip_wheel)));
        if stage >= 4 && hidden > 0 {
            let more = Rc::clone(&self.more_box);
            strip = strip.child(
                div()
                    .id("tabs-more")
                    .relative()
                    .flex_none()
                    .w(px(more_w - titlebar::TAB_GAP))
                    .h(px(titlebar::TAB_H))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .hover(|s| s.bg(ink(0.04)))
                    .child(canvas(move |b, _, _| more.set(Some(b)), |_, _, _, _| {}).absolute().size_full())
                    .child(format!("▾ {hidden}"))
                    .on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.tabs_menu(window, cx))),
            );
        }
        strip
            .child(
                div()
                    .id("new-tab")
                    .flex_none()
                    .w(px(28.))
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .text_size(px(16.))
                    .hover(|s| s.bg(ink(0.08)).text_color(hex(c().fg)))
                    .tooltip(hint_text(match self.keymap.working("new-tab").into_iter().next() {
                        Some(k) => format!("새 탭 ({k})"),
                        None => "새 탭".to_string(),
                    }))
                    .child("+")
                    .on_click(cx.listener(|ws, _: &ClickEvent, window, cx| {
                        ws.new_tab(window, cx);
                    })),
            )
            .child(div().flex_1().min_w(px(titlebar::DRAG_MIN)).h_full().window_control_area(WindowControlArea::Drag))
            .children((!crate::COMPANY).then(|| {
                let on = self.tracks_shown();
                div()
                    .id("tracks-btn")
                    .flex_none()
                    .w(px(28.))
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .when(on, |d| d.bg(ink(0.08)))
                    .hover(|s| s.bg(ink(0.08)))
                    .child(crate::assets::tracks_mark(15., if on { c().accent } else { c().fg2 }))
                    .tooltip(hint(self.tracks_hint()))
                    .on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.toggle_tracks(window, cx)))
            }))
            .children((!crate::COMPANY).then(|| {
                let on = self.pipe_open();
                div()
                    .id("pipe-btn")
                    .flex_none()
                    .w(px(28.))
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .when(on, |d| d.bg(ink(0.08)))
                    .hover(|s| s.bg(ink(0.08)))
                    .child(crate::assets::pipe_mark(15., if on { c().accent } else { c().fg2 }))
                    .tooltip(hint("파이프라인"))
                    .on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.toggle_pipeline(None, window, cx)))
            }))
            .child({
                let on = self.chat_open();
                div()
                    .id("chat-btn")
                    .flex_none()
                    .w(px(28.))
                    .h(px(28.))
                    .mr(px(2.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .when(on, |d| d.bg(ink(0.08)))
                    .hover(|s| s.bg(ink(0.08)))
                    .child(crate::assets::chat_mark(15., if on { c().accent } else { c().fg2 }))
                    .tooltip(hint("채팅"))
                    .on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.toggle_chat(None, window, cx)))
            })
            .child(chips)
            .child(crate::chrome::control("—", WindowControlArea::Min, false))
            .child(crate::chrome::control(if window.is_maximized() { "❐" } else { "□" }, WindowControlArea::Max, false))
            .child(crate::chrome::control("✕", WindowControlArea::Close, true))
    }
}
