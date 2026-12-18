//! The find bar at the top right of the pane it searches (mine's ui/overlays.js FindBar, Ctrl+Shift+F): it starts
//! with the selected text when that is one line; typing finds as you go, Enter / Shift+Enter go to the next /
//! previous match, `Aa` matches case, `.*` takes a regular expression ("식 오류" when it is not one), `i/N` or "없음";
//! Esc closes it and the keyboard goes back to the pane. The current match is the pane's selection (copy copies it).
//! The count follows new output (at most every 200 ms); the text and the two toggles are kept for the next time.

use std::time::Duration;

use super::*;
use crate::search::{self, Step};
use crate::text_input::{InputEvent, TextInput};
use gpui::{Anchor, AnyElement, App, anchored, deferred};

/// Output while the bar is open recounts this long after it (a flood recounts five times a second, not per chunk).
const RECOUNT_AFTER: Duration = Duration::from_millis(200);

pub(super) struct Find {
    pub pane: PaneId,
    pub input: Entity<TextInput>,
    case: bool,
    regex: bool,
    count: String,
    _sub: Subscription,
}

/// What the bar held when it closed (mine keeps it): the text and the toggles.
#[derive(Default)]
pub(super) struct Last {
    text: String,
    case: bool,
    regex: bool,
}

impl Workspace {
    /// Opens the find bar on pane `id` (or points it there) with the keyboard in it.
    pub fn open_find(&mut self, id: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.panes.get(&id) else { return };
        if self.active_tab().is_none_or(|t| t.id != p.tab) {
            return;
        }
        self.menu = None;
        let prefill = p.view.read(cx).selected_line();
        if self.find.as_ref().is_some_and(|f| f.pane != id) {
            self.forget_find(cx);
        }
        if let Some(f) = &self.find {
            // Open already (Ctrl+Shift+F again): a new one-line selection replaces the text.
            if let Some(text) = &prefill {
                f.input.update(cx, |i, cx| i.set_text(text, cx));
            }
        } else {
            let input = cx.new(|cx| TextInput::new("", "찾기", window, cx));
            let sub = cx.subscribe_in(&input, window, |ws, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::Changed => ws.find_step(Step::Stay, cx),
                InputEvent::Submit { shift } => ws.find_step(if *shift { Step::Prev } else { Step::Next }, cx),
                InputEvent::Cancel => ws.close_find(window, cx),
                InputEvent::Blur => {}
            });
            let last = &self.find_last;
            let (case, regex) = (last.case, last.regex);
            let text = prefill.clone().unwrap_or_else(|| last.text.clone());
            input.update(cx, |i, cx| i.set_text(&text, cx));
            self.find = Some(Find { pane: id, input, case, regex, count: String::new(), _sub: sub });
        }
        let Some(input) = self.find.as_ref().map(|f| f.input.clone()) else { return };
        input.update(cx, |i, cx| i.focus_all(window, cx));
        if !input.read(cx).text().is_empty() {
            self.find_step(Step::Stay, cx);
        }
        cx.notify();
    }

    /// Finds again: the text changed (`Stay`), or the next / previous match.
    fn find_step(&mut self, step: Step, cx: &mut Context<Self>) {
        let Some(f) = &mut self.find else { return };
        let Some(p) = self.panes.get(&f.pane) else { return };
        let q = f.input.read(cx).text().to_string();
        let regex = if q.is_empty() { None } else { search::build(&q, f.case, f.regex) };
        let Some(mut regex) = regex else {
            f.count = if q.is_empty() { String::new() } else { "식 오류".into() };
            p.engine.term.lock().unwrap().selection = None;
            p.view.update(cx, |v, cx| v.set_find(None, cx));
            return cx.notify();
        };
        f.count = {
            let mut term = p.engine.term.lock().unwrap();
            let current = search::current(&term);
            match search::step(&term, &mut regex, current, step) {
                Some(m) => {
                    search::select(&mut term, &m);
                    let all = search::all(&term, &mut regex, search::MAX_MATCHES);
                    search::count_text(&all, Some(&m))
                }
                None => {
                    term.selection = None;
                    "없음".into()
                }
            }
        };
        p.view.update(cx, |v, cx| v.set_find(Some(regex), cx));
        cx.notify();
    }

    /// New output in the pane being searched: the count again shortly (the selected match and the view stay).
    pub(super) fn recount_later(&mut self, cx: &mut Context<Self>) {
        if self.find_recount {
            return;
        }
        self.find_recount = true;
        cx.spawn(async move |ws: WeakEntity<Workspace>, cx: &mut AsyncApp| {
            cx.background_executor().timer(RECOUNT_AFTER).await;
            let _ = ws.update(cx, |ws, cx| {
                ws.find_recount = false;
                ws.recount(cx);
            });
        })
        .detach();
    }

    fn recount(&mut self, cx: &mut Context<Self>) {
        let Some(f) = &mut self.find else { return };
        let Some(p) = self.panes.get(&f.pane) else { return };
        let q = f.input.read(cx).text().to_string();
        let Some(mut regex) = (!q.is_empty()).then(|| search::build(&q, f.case, f.regex)).flatten() else { return };
        let term = p.engine.term.lock().unwrap();
        let all = search::all(&term, &mut regex, search::MAX_MATCHES);
        let count = if all.is_empty() { "없음".into() } else { search::count_text(&all, search::current_range(&term).as_ref()) };
        drop(term);
        if count != f.count {
            f.count = count;
            cx.notify();
        }
    }

    /// Closes the find bar; the keyboard goes back to its pane.
    pub fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.find.as_ref().map(|f| f.pane) else { return };
        self.forget_find(cx);
        self.focus_pane(id, window, cx);
    }

    /// Closes the find bar where it is (its pane is going, or out of sight): highlights and match selection go.
    pub(super) fn forget_find(&mut self, cx: &mut Context<Self>) {
        let Some(f) = self.find.take() else { return };
        self.find_last = Last { text: f.input.read(cx).text().to_string(), case: f.case, regex: f.regex };
        if let Some(p) = self.panes.get(&f.pane) {
            p.engine.term.lock().unwrap().selection = None;
            p.view.update(cx, |v, cx| v.set_find(None, cx));
        }
        cx.notify();
    }

    fn find_toggle(&mut self, regex: bool, cx: &mut Context<Self>) {
        if let Some(f) = &mut self.find {
            if regex {
                f.regex = !f.regex;
            } else {
                f.case = !f.case;
            }
            self.find_step(Step::Stay, cx);
        }
    }

    /// The find bar's pane, text and count, while it is open. For smokes.
    pub fn find_state(&self, cx: &App) -> Option<(PaneId, String, String)> {
        self.find.as_ref().map(|f| (f.pane, f.input.read(cx).text().to_string(), f.count.clone()))
    }

    pub fn find_input(&self) -> Option<Entity<TextInput>> {
        self.find.as_ref().map(|f| f.input.clone())
    }

    /// The bar at the top right of its pane's card, kept inside the window (a narrow pane does not clip it; mine's
    /// FindBar.open). Placed from the pane area drawn last. When the current match is on the top rows it would cover,
    /// the bar goes to the bottom right instead.
    pub(super) fn render_find(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let f = self.find.as_ref()?;
        let r = self.active_tab()?.root.rects(UNIT).into_iter().find(|(id, _)| *id == f.pane)?.1;
        let b = self.body.get()?;
        let (bx, by, bw, bh) = (b.origin.x, b.origin.y, b.size.width, b.size.height);
        // The card sits 4 px inside its share of the pane area.
        let at = point(bx + bw * (r.x + r.w) - px(4. + 8.), by + bh * r.y + px(4. + HEAD_H + 4.));
        // The match's row on screen (its line plus how far the view is scrolled back), against the rows the bar covers.
        let row = self.engine(f.pane).and_then(|e| {
            let term = e.term.lock().unwrap();
            let start = *search::current_range(&term)?.start();
            Some(start.line.0 + term.grid().display_offset() as i32)
        });
        let covered = ((px(4. + 34.) / self.m.line_h).ceil() as i32).max(1);
        let low = row.is_some_and(|r| (0..covered).contains(&r));
        let (at, corner) = if low { (point(at.x, by + bh * (r.y + r.h) - px(4. + 8.)), Anchor::BottomRight) } else { (at, Anchor::TopRight) };
        let focused = f.input.read(cx).focus_handle().is_focused(window);
        let button = |id: &'static str, glyph: &'static str, on: bool| {
            div()
                .id(id)
                .flex_none()
                .min_w(px(26.))
                .h(px(26.))
                .px(px(4.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(7.))
                .text_color(if on { hex(c().accent) } else { hex(c().fg2) })
                .when(on, |d| d.bg(hex(c().accent).opacity(0.22)))
                .when(!on, |d| d.hover(|s| s.bg(ink(0.08)).text_color(hex(c().fg))))
                .child(glyph)
        };
        let bar = div()
            .flex()
            .items_center()
            .gap(px(2.))
            .p(px(4.))
            .rounded(px(12.))
            .bg(c().float())
            .shadow(overlays::raised())
            .font_family(ui_font())
            .text_size(px(13.))
            // The terminal under it gets no clicks (nor its card, which would take the keyboard back).
            .occlude()
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .w(px(200.))
                    .h(px(26.))
                    .px(px(10.))
                    .rounded_full()
                    .border_1()
                    .border_color(if focused { hex(c().accent) } else { hex(c().border) })
                    .bg(hex(c().field))
                    .line_height(px(24.))
                    .text_color(hex(c().fg))
                    .child(f.input.clone()),
            )
            .child(div().flex_none().min_w(px(44.)).flex().justify_center().text_size(px(12.)).text_color(hex(c().muted)).child(f.count.clone()))
            .child(button("find-case", "Aa", f.case).tooltip(hint("대소문자 구분")).on_click(cx.listener(|ws, _: &ClickEvent, _, cx| ws.find_toggle(false, cx))))
            .child(button("find-regex", ".*", f.regex).tooltip(hint("정규식")).on_click(cx.listener(|ws, _: &ClickEvent, _, cx| ws.find_toggle(true, cx))))
            .child(button("find-prev", "↑", false).tooltip(hint("이전 (Shift+Enter)")).on_click(cx.listener(|ws, _: &ClickEvent, _, cx| ws.find_step(Step::Prev, cx))))
            .child(button("find-next", "↓", false).tooltip(hint("다음 (Enter)")).on_click(cx.listener(|ws, _: &ClickEvent, _, cx| ws.find_step(Step::Next, cx))))
            .child(button("find-close", "×", false).tooltip(hint("닫기 (Esc)")).on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.close_find(window, cx))));
        let placed = anchored().anchor(corner).position(at).snap_to_window_with_margin(px(4.)).child(bar);
        Some(deferred(placed).into_any_element())
    }
}
