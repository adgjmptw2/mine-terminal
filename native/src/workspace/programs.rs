//! The list a pane's CPU·memory chip opens: its programs with their memory, open ports and age, many of one name as one
//! row, any but the shell and the agent to be ended (asked first). And what a closed pane left running: a notice says
//! so once it is known, with a button to end it. Read when opened or asked for, never on a timer (nook::procs).

use std::collections::HashSet;
use std::time::{Duration, Instant};

use super::*;
use gpui::{AnyElement, Div, Stateful, anchored, deferred};
use nook::procmon::Job;
use nook::procs::{self, Ended, Held, Line, Look, Of, Pick, Proc};

/// A closed pane is looked at this long after: its programs had their moment to end (an agent's pane ends what is left
/// of its job after 3 s; pty).
const SETTLE: Duration = Duration::from_secs(4);
/// The notice stays longer than others: it asks something.
const ASK_FOR: Duration = Duration::from_secs(30);
const WIDTH: f32 = 410.;
const ROW_H: f32 = 30.;

pub(super) struct Programs {
    pane: PaneId,
    /// It opens under this: the chip, or the pane's head when the chip has no room there.
    at: Bounds<Pixels>,
    /// None: not read yet.
    procs: Option<Vec<Proc>>,
    /// The latest reading asked for (an older one that comes late is dropped).
    reading: u64,
    /// Piles showing each of theirs, by name in lower case.
    open: HashSet<String>,
}

/// What a closed pane left (or the window would), for the button that ends it.
#[derive(Default)]
pub(super) struct Left {
    panes: Vec<Of>,
    picked: Vec<Pick>,
}

/// A closed pane: its shell and agent are no longer anyone's to protect.
fn closed(job: Arc<Job>) -> Of {
    Of { job, root: 0, agent_pane: false, agent: None }
}

/// What still runs in closed panes without a window to be seen by.
fn still_there(look: &Look, panes: &[Of]) -> Vec<Proc> {
    panes.iter().flat_map(|of| procs::list(look, of)).filter(|p| p.held.is_none() && !p.windowed()).collect()
}

impl Programs {
    pub(super) fn pane(&self) -> PaneId {
        self.pane
    }
}

impl Workspace {
    fn programs_of(&self, id: PaneId) -> Option<Of> {
        let p = self.panes.get(&id)?;
        Some(Of { job: p.engine.job()?, root: p.engine.pid(), agent_pane: p.kind != Kind::Shell, agent: p.agent_pid.map(|a| a.0) })
    }

    /// The chip was clicked (or the palette's "이 칸의 프로그램 보기"): its pane's list, or closed when it is open.
    pub fn toggle_programs(&mut self, id: PaneId, cx: &mut Context<Self>) {
        cx.notify();
        if self.programs.take().is_some_and(|p| p.pane == id) {
            return;
        }
        let head = |b: Bounds<Pixels>| Bounds::new(b.origin, gpui::size(b.size.width, px(HEAD_H)));
        let chip = self.stat_boxes.borrow().get(&id).copied();
        let Some(at) = chip.or_else(|| self.card_box(id).map(head)) else { return };
        self.menu = None;
        self.chip_list = false;
        self.programs = Some(Programs { pane: id, at, procs: None, reading: 0, open: HashSet::new() });
        self.read_programs(cx);
    }

    pub(super) fn close_programs(&mut self, cx: &mut Context<Self>) {
        if self.programs.take().is_some() {
            cx.notify();
        }
    }

    /// Reads the open list (again), off the window's thread.
    fn read_programs(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.programs.as_ref().map(|p| p.pane) else { return };
        let Some(of) = self.programs_of(id) else { return self.close_programs(cx) };
        self.programs_read += 1;
        let reading = self.programs_read;
        if let Some(p) = self.programs.as_mut() {
            p.reading = reading;
        }
        cx.spawn(async move |ws: WeakEntity<Workspace>, cx: &mut AsyncApp| {
            let procs = cx.background_executor().spawn(async move { procs::list(&Look::now(), &of) }).await;
            let _ = ws.update(cx, |ws, cx| {
                if let Some(p) = ws.programs.as_mut().filter(|p| p.reading == reading) {
                    p.procs = Some(procs);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// 끝내기 on a row: asks first, saying what goes with it.
    fn ask_end(&mut self, pids: Vec<u32>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.programs.as_ref() else { return };
        let all = p.procs.as_deref().unwrap_or_default();
        let picked: Vec<&Proc> = all.iter().filter(|p| pids.contains(&p.pid) && p.held.is_none()).collect();
        let Some(first) = picked.first() else { return };
        let text = if picked.len() > 1 { format!("{} {}개를 모두 끝낼까요?", first.name, picked.len()) } else { format!("{} 프로그램을 끝낼까요?", first.name) };
        // Just these end: what they start while this is asked is not in the answer.
        let targets = procs::with_children(all, &pids);
        let with: Vec<&Proc> = targets.iter().copied().filter(|p| !pids.contains(&p.pid)).collect();
        let mut detail = String::from("저장하지 않은 내용은 사라져요");
        if !with.is_empty() {
            detail = format!("함께 끝나는 프로그램 {}개: {}\n{detail}", with.len(), procs::names(&with));
        }
        let then = overlays::Then::EndPrograms(p.pane, targets.iter().map(|p| Pick::from(*p)).collect());
        self.open_modal(overlays::Modal::Confirm { text, detail: Some(detail), ok: "끝내기", also: None, then }, window, cx);
    }

    /// Ends what was agreed to in pane `id`, then reads its list again.
    pub(super) fn end_programs(&mut self, id: PaneId, picked: Vec<Pick>, cx: &mut Context<Self>) {
        if let Some(of) = self.programs_of(id) {
            self.end_in(Arc::new(Left { panes: vec![of], picked }), cx);
        }
    }

    pub(super) fn end_in(&mut self, left: Arc<Left>, cx: &mut Context<Self>) {
        cx.spawn(async move |ws: WeakEntity<Workspace>, cx: &mut AsyncApp| {
            let ended = cx.background_executor().spawn(async move { procs::end_picked(&left.panes, &left.picked) }).await;
            let _ = ws.update(cx, |ws, cx| {
                ws.say_ended(ended, cx);
                ws.read_programs(cx);
            });
        })
        .detach();
    }

    /// Says which did not end; nothing when all did.
    fn say_ended(&mut self, ended: Ended, cx: &mut Context<Self>) {
        let Ended { kept, spared } = ended;
        if kept > 0 {
            self.notice(format!("프로그램 {kept}개는 끝내지 못했어요. 관리자 권한으로 켜진 것일 수 있어요."), cx);
        }
        if spared > 0 {
            self.notice(format!("프로그램 {spared}개는 끝내지 않았어요. 그 사이 창을 새로 열었거나 보호할 프로그램으로 바뀌었어요."), cx);
        }
    }

    /// 그대로 두기: nothing asks about those again.
    pub(super) fn let_be(&mut self, left: &Arc<Left>) {
        self.unanswered.retain(|l| !Arc::ptr_eq(l, left));
    }

    /// Before the shells of `ids` end: what they started outside their jobs is noted while its starter still tells (some
    /// milliseconds; a pane off screen may never have been looked at).
    pub(super) fn note_programs(&self, ids: &[PaneId]) {
        let table = nook::procmon::process_table();
        for job in ids.iter().filter_map(|id| self.panes.get(id)?.engine.job()) {
            job.members(Some(&table));
        }
    }

    /// Pane `p` is closed: looked at again in a moment, for what it leaves running.
    pub(super) fn left_behind(&mut self, p: &Pane, cx: &mut Context<Self>) {
        self.stat_boxes.borrow_mut().remove(&p.id);
        if self.programs.as_ref().is_some_and(|l| l.pane == p.id) {
            self.programs = None;
        }
        // A question about its programs has nothing left to ask (the pane's closing moves the keyboard on).
        if matches!(&self.modal, Some(overlays::Modal::Confirm { then: overlays::Then::EndPrograms(id, _), .. }) if *id == p.id) {
            self.modal = None;
        }
        let Some(job) = p.engine.job() else { return };
        self.closed_jobs.push((Instant::now(), job));
        if self.closed_jobs.len() > 1 {
            // The look on its way takes this one too, or waits for it.
            return;
        }
        cx.spawn(async move |ws: WeakEntity<Workspace>, cx: &mut AsyncApp| {
            let mut wait = SETTLE;
            loop {
                cx.background_executor().timer(wait).await;
                let Ok((panes, before)) = ws.update(cx, |ws, _| (ws.settled_panes(), ws.unanswered.clone())) else { return };
                let (left, procs, over) = cx
                    .background_executor()
                    .spawn(async move {
                        let look = Look::now();
                        let procs = still_there(&look, &panes);
                        // Those unanswered whose programs have all ended by now.
                        let over: Vec<Arc<Left>> = before.into_iter().filter(|l| l.panes.iter().all(|of| procs::all_gone(&look, of))).collect();
                        (Left { panes, picked: procs.iter().map(Pick::from).collect() }, procs, over)
                    })
                    .await;
                let next = ws.update(cx, |ws, cx| {
                    // Known now (until here the window's own question looks at them).
                    ws.closed_jobs.drain(..left.panes.len());
                    for l in &over {
                        ws.let_be(l);
                    }
                    if !procs.is_empty() {
                        let left = Arc::new(left);
                        ws.unanswered.push(Arc::clone(&left));
                        let title = format!("닫은 칸의 프로그램 {}개가 아직 켜져 있어요", procs.len());
                        let body = procs::names(&procs.iter().collect::<Vec<_>>());
                        ws.toast(overlays::Toast::left(title, body, left), ASK_FOR, cx);
                    }
                    ws.closed_jobs.first().map(|(at, _)| SETTLE.saturating_sub(at.elapsed()))
                });
                match next {
                    Ok(Some(more)) => wait = more,
                    _ => return,
                }
            }
        })
        .detach();
    }

    /// The panes closed long enough ago: the first ones of `closed_jobs`.
    fn settled_panes(&self) -> Vec<Of> {
        // The timer may come a little early.
        let old = |at: &Instant| at.elapsed() + Duration::from_millis(100) >= SETTLE;
        self.closed_jobs.iter().take_while(|(at, _)| old(at)).map(|(_, job)| closed(Arc::clone(job))).collect()
    }

    /// The window is asked to close: what would run on after it, as far as can be told while the panes live, with what
    /// panes closed before left there and nobody answered for yet.
    pub(super) fn would_stay(&self) -> (Vec<Proc>, Left) {
        let look = Look::now();
        let mut panes: Vec<Of> = self.panes.keys().filter_map(|id| self.programs_of(*id)).collect();
        let mut procs: Vec<Proc> = panes.iter().flat_map(|of| procs::stay(&procs::list(&look, of), of.agent_pane).into_iter().cloned().collect::<Vec<_>>()).collect();
        let asked = self.unanswered.iter().flat_map(|l| l.panes.iter().map(|of| Arc::clone(&of.job)));
        let gone: Vec<Of> = self.closed_jobs.iter().map(|(_, job)| Arc::clone(job)).chain(asked).map(closed).collect();
        procs.extend(still_there(&look, &gone));
        panes.extend(gone);
        let picked = procs.iter().map(Pick::from).collect();
        (procs, Left { panes, picked })
    }

    /// The window's question was answered with ending those too: they end first, then the window closes; if some still
    /// run, it says so and stays. A pane opened in that moment was not asked about: then it asks again.
    pub(super) fn end_and_close(&mut self, left: Left, window: &mut Window, cx: &mut Context<Self>) {
        self.closing_programs = true;
        let asked: HashSet<PaneId> = self.panes.keys().copied().collect();
        cx.spawn_in(window, async move |ws: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
            let ended = cx.background_executor().spawn(async move { procs::end_picked(&left.panes, &left.picked) }).await;
            let _ = cx.update(|window, app| {
                ws.update(app, |ws, cx| {
                    ws.closing_programs = false;
                    ws.say_ended(ended, cx);
                    if ended.all() && (ws.panes.keys().all(|id| asked.contains(id)) || ws.should_close(window, cx)) {
                        ws.close_window(window);
                    }
                })
            });
        })
        .detach();
    }

    pub(super) fn render_programs(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let l = self.programs.as_ref()?;
        let muted = || hex(c().muted);
        let view = window.viewport_size();
        let width = WIDTH.min(f32::from(view.width) - 16.);
        let count = l.procs.as_ref().map(Vec::len);
        let total: u64 = l.procs.iter().flatten().map(|p| p.mem).sum();
        let head = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(32.))
            .pl(px(10.))
            .pr(px(4.))
            .child(div().font_weight(FontWeight::SEMIBOLD).child("이 칸의 프로그램"))
            .children(count.map(|n| div().text_size(px(12.)).text_color(muted()).child(format!("{n}개 · {}", nook::procmon::fmt_mem(total)))))
            .child(div().flex_1())
            .child(small_button("programs-again", "새로고침").on_click(cx.listener(|ws, _: &ClickEvent, _, cx| ws.read_programs(cx))));
        let mut rows: Vec<AnyElement> = Vec::new();
        match &l.procs {
            None => rows.push(div().px(px(10.)).h(px(ROW_H)).flex().items_center().text_color(muted()).child("읽는 중…").into_any_element()),
            Some(all) if all.is_empty() => rows.push(div().px(px(10.)).h(px(ROW_H)).flex().items_center().text_color(muted()).child("켜진 프로그램이 없어요").into_any_element()),
            Some(all) => {
                for line in procs::lines(all.clone()) {
                    match line {
                        Line::One(p) => rows.push(self.program_row(&p, false, cx)),
                        Line::Pile(name, each) => {
                            let key = name.to_lowercase();
                            let open = l.open.contains(&key);
                            rows.push(self.pile_row(&name, &each, open, cx));
                            if open {
                                rows.extend(each.iter().map(|p| self.program_row(p, true, cx)));
                            }
                        }
                    }
                }
            }
        }
        let list = div()
            .id("programs")
            .occlude()
            .w(px(width))
            .max_h(px((f32::from(view.height) - 24.).clamp(80., 440.)))
            .flex()
            .flex_col()
            .p(px(6.))
            .rounded(px(12.))
            .bg(c().float())
            .shadow(overlays::raised())
            .font_family(ui_font())
            .text_size(px(13.))
            .text_color(hex(c().fg))
            .child(head)
            .child(div().id("programs-rows").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().children(rows))
            .on_mouse_down_out(cx.listener(|ws, ev: &MouseDownEvent, _, cx| {
                // Its question is over it; and the chip itself closes it (closing here would let that click open it again).
                let chip = ws.programs.as_ref().and_then(|l| ws.stat_boxes.borrow().get(&l.pane).copied());
                if ws.modal.is_none() && !chip.is_some_and(|b| b.contains(&ev.position)) {
                    ws.close_programs(cx);
                }
            }));
        Some(deferred(anchored().position(point(l.at.left(), l.at.bottom() + px(4.))).snap_to_window().child(list)).with_priority(1).into_any_element())
    }

    fn program_row(&self, p: &Proc, inside: bool, cx: &mut Context<Self>) -> AnyElement {
        let end = match p.held {
            None => {
                let pid = p.pid;
                small_button(("program-end", pid as usize), "끝내기").on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| ws.ask_end(vec![pid], window, cx))).into_any_element()
            }
            Some(held) => {
                let (word, why) = match held {
                    Held::Shell => ("셸", "이 칸의 셸이에요. 칸을 닫으면 끝나요"),
                    Held::Agent => ("AI", "이 칸에서 일하는 AI예요. 칸을 닫으면 끝나요"),
                    Held::Mine => ("mine", "이 칸에서 연 다른 mine 창이에요. 그 창에서 닫아 주세요"),
                };
                div().id(("program-held", p.pid as usize)).px(px(8.)).text_size(px(12.)).text_color(hex(c().muted)).tooltip(hint(why)).child(word).into_any_element()
            }
        };
        let mark = p.left_over().then(|| ("남음", "이 프로그램을 켠 쪽은 끝났는데 혼자 남아 있어요"));
        row(("program", p.pid as usize), p.name.clone(), &p.ports, mark, p.mem, p.age(), end).pl(px(if inside { 28. } else { 10. })).into_any_element()
    }

    fn pile_row(&self, name: &str, each: &[Proc], open: bool, cx: &mut Context<Self>) -> AnyElement {
        let pids: Vec<u32> = each.iter().map(|p| p.pid).collect();
        let key = name.to_lowercase();
        let end = small_button("pile-end", "모두 끝내기").on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| {
            cx.stop_propagation();
            ws.ask_end(pids.clone(), window, cx)
        }));
        let mut ports: Vec<u16> = each.iter().flat_map(|p| p.ports.iter().copied()).collect();
        ports.sort_unstable();
        let mem = each.iter().map(|p| p.mem).sum();
        let age = each.iter().map(Proc::age).max().unwrap_or_default();
        let title = format!("{} {name} {}개", if open { "▾" } else { "▸" }, each.len());
        row(SharedString::from(format!("pile-{key}")), title, &ports, Some(("쌓임", "같은 이름이 여러 개 켜져 있어요. 누르면 하나씩 보여요")), mem, age, end.into_any_element())
            .pl(px(10.))
            .on_click(cx.listener(move |ws, _: &ClickEvent, _, cx| {
                if let Some(l) = ws.programs.as_mut() {
                    if !l.open.remove(&key) {
                        l.open.insert(key.clone());
                    }
                    cx.notify();
                }
            }))
            .into_any_element()
    }

    /// For smokes: the open list's rows (name, how many, ports, held), None while it is closed or being read.
    pub fn programs_state(&self) -> Option<Vec<(String, usize, Vec<u16>, bool)>> {
        let all = self.programs.as_ref()?.procs.clone()?;
        Some(
            procs::lines(all)
                .into_iter()
                .map(|l| match l {
                    Line::One(p) => (p.name, 1, p.ports, p.held.is_some()),
                    Line::Pile(name, each) => (name, each.len(), Vec::new(), false),
                })
                .collect(),
        )
    }

    /// For smokes: where pane `id`'s CPU·memory chip was drawn.
    pub fn stat_box(&self, id: PaneId) -> Option<Bounds<Pixels>> {
        self.stat_boxes.borrow().get(&id).copied()
    }

    /// For smokes: 끝내기 on the row of `pid`.
    pub fn end_pid(&mut self, pid: u32, window: &mut Window, cx: &mut Context<Self>) {
        self.ask_end(vec![pid], window, cx);
    }

    /// For smokes: 끝내기 on the rows of `name`.
    pub fn end_named(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let pids = self.programs.iter().flat_map(|l| l.procs.iter().flatten()).filter(|p| p.name.eq_ignore_ascii_case(name)).map(|p| p.pid).collect();
        self.ask_end(pids, window, cx);
    }
}

fn small_button(id: impl Into<gpui::ElementId>, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .h(px(24.))
        .px(px(8.))
        .flex()
        .items_center()
        .rounded(px(7.))
        .text_size(px(12.))
        .text_color(hex(c().fg2))
        .hover(|s| s.bg(hex(c().accent).opacity(0.14)).text_color(hex(c().fg)))
        .child(label)
}

fn row(id: impl Into<gpui::ElementId>, name: String, ports: &[u16], mark: Option<(&'static str, &'static str)>, mem: u64, age: Duration, end: AnyElement) -> Stateful<Div> {
    let mut shown: Vec<String> = ports.iter().take(3).map(|p| format!(":{p}")).collect();
    if ports.len() > 3 {
        shown.push(format!("+{}", ports.len() - 3));
    }
    let number = |w: f32, t: String| div().flex_none().w(px(w)).flex().justify_end().text_size(px(12.)).text_color(hex(c().fg2)).child(t);
    div()
        .id(id)
        .flex_none()
        .h(px(ROW_H))
        .pr(px(4.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(px(7.))
        .hover(|s| s.bg(ink(0.05)))
        .child(div().flex_shrink(1.).min_w(px(40.)).overflow_hidden().whitespace_nowrap().text_ellipsis().child(name))
        .when(!shown.is_empty(), |d| {
            let all = ports.iter().map(|p| format!(":{p}")).collect::<Vec<_>>().join(" ");
            d.child(div().id("ports").flex_none().text_size(px(12.)).text_color(hex(c().accent)).tooltip(hint_text(format!("열린 포트 {all}"))).child(shown.join(" ")))
        })
        .children(mark.map(|(word, why)| {
            div()
                .id("mark")
                .flex_none()
                .h(px(18.))
                .px(px(6.))
                .flex()
                .items_center()
                .rounded_full()
                .text_size(px(11.))
                .text_color(hex(c().warn))
                .bg(hex(c().warn).opacity(0.14))
                .tooltip(hint(why))
                .child(word)
        }))
        .child(div().flex_1())
        .child(number(56., nook::procmon::fmt_mem(mem)))
        .child(number(48., age_text(age)))
        .child(div().flex_none().w(px(82.)).flex().justify_end().child(end))
}

/// How long it runs: "방금", "12분", "3시간", "2일".
fn age_text(age: Duration) -> String {
    match age.as_secs() / 60 {
        0 => "방금".into(),
        m @ 1..=59 => format!("{m}분"),
        m if m < 24 * 60 => format!("{}시간", m / 60),
        m => format!("{}일", m / (24 * 60)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ages() {
        let t = |m: u64| age_text(Duration::from_secs(m * 60 + 59));
        assert_eq!([t(0), t(1), t(59), t(60), t(1439), t(1440), t(4000)], ["방금", "1분", "59분", "1시간", "23시간", "1일", "2일"]);
    }
}
