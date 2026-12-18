//! Usage at a glance (mine's ui/statusbar.js usage half): the chips at the right of the title strip — every Claude
//! and Codex account (numbered when a tool has more than one, the picked one lit), then agy and OpenCode — each a
//! ring filled to its fuller window with the 5-hour % and the weekly % beside it; a card with every window on hover.
//! Pressing a chip opens a tab of that tool with that chip's account (this tab only: the workspace's pick stays),
//! Shift beside the focused pane; right-click is the account menu. Short of room the strip drops the text (stage 1),
//! then draws one chip (stage 2) whose list holds them all. The status bar's bars come from the same readings.
//!
//! The readings (`self.usage`, mine's S.usage) come from usage.rs; a chip without any shows "–".

use super::*;
use gpui::{Anchor, AnyElement, AnyView, App, Div, PathBuilder, Stateful, anchored, deferred};
use nook::accounts::Vendor;
use crate::resets_model::{self, parse_time};
use serde_json::Value;

const CHIP_H: f32 = 26.;
const RING: f32 = 20.;
/// Gap between chips (mine's #strip-usage gap) and the strip's right margin after them.
pub(super) const CHIP_GAP: f32 = 2.;

/// One chip: a tool and (Claude, Codex) one of its accounts.
#[derive(Clone)]
pub(super) struct Entry {
    pub kind: Kind,
    pub label: &'static str,
    /// The account (Claude, Codex) or the tool's own name (agy, opencode: one login per machine); None without any.
    pub name: Option<String>,
    pub num: usize,
    pub picked: bool,
}

impl Entry {
    fn vendor(&self) -> Option<Vendor> {
        match self.kind {
            Kind::Claude => Some(Vendor::Claude),
            Kind::Codex => Some(Vendor::Codex),
            _ => None,
        }
    }
}

/// A usage window: % used, when it resets (Unix seconds), and whether the number is old.
#[derive(Clone, Copy)]
pub(super) struct Win {
    pub pct: f64,
    pub resets_at: Option<i64>,
    pub stale: bool,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Use {
    pub five: Option<Win>,
    pub week: Option<Win>,
    pub month: Option<Win>,
}

/// "hot" at 85 %, "warm" at 60 % (mine's level): the colour of a number or ring.
pub(super) fn level_color(pct: i64) -> u32 {
    if pct >= 85 {
        c().err
    } else if pct >= 60 {
        c().warn
    } else {
        c().accent
    }
}

fn text_color_for(pct: i64) -> u32 {
    if pct >= 60 { level_color(pct) } else { c().fg2 }
}

/// "2시간 10분" / "4일 6시간" / "35분" until `at`, or "" (mine's timeLeft).
fn time_left(at: Option<i64>) -> String {
    resets_model::time_left(at, resets_model::now_s())
}

/// One account's part of the status bar: its main text and reset time, the weekly % and its reset time, and the
/// GPT resets held (count, card text).
struct StatusItem {
    kind: Kind,
    pct: i64,
    text: String,
    hint: String,
    week: Option<(i64, String)>,
    credit: Option<(i64, String)>,
}

/// The hover card: lines of text in a small card (passive: it never takes the mouse).
struct Tip(String);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let mut lines = self.0.lines();
        let head = lines.next().unwrap_or("").to_string();
        div()
            .max_w(px(248.))
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(3.))
            .rounded(px(10.))
            .bg(c().float())
            .shadow(overlays::raised())
            .font_family(ui_font())
            .text_size(px(12.))
            .text_color(hex(c().fg2))
            .child(div().text_color(hex(c().fg)).font_weight(FontWeight::MEDIUM).child(head))
            .children(lines.map(|l| {
                let color = if l.starts_with('⚠') { c().warn } else if l.starts_with("누르면") { c().muted } else { c().fg2 };
                div().text_color(hex(color)).child(l.to_string())
            }))
    }
}

fn tip(text: &str, cx: &mut App) -> AnyView {
    let text = text.to_string();
    cx.new(|_| Tip(text)).into()
}

/// A ring of `RING` px: the track, and the arc from the top clockwise to `fill` (0..=1) in `color`.
fn ring(fill: Option<f32>, color: u32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let c = b.center();
            let r = 8.;
            let at = |a: f32| point(c.x + px(r * a.cos()), c.y + px(r * a.sin()));
            let arc = |to: f32| {
                let start = -std::f32::consts::FRAC_PI_2;
                let steps = ((to * 48.).ceil() as usize).max(1);
                let mut p = PathBuilder::stroke(px(2.));
                p.move_to(at(start));
                for i in 1..=steps {
                    p.line_to(at(start + std::f32::consts::TAU * to * i as f32 / steps as f32));
                }
                p.build().ok()
            };
            if let Some(track) = arc(1.) {
                window.paint_path(track, ink(0.14));
            }
            if let Some(f) = fill.filter(|f| *f > 0.)
                && let Some(path) = arc(f.min(1.))
            {
                window.paint_path(path, rgb(color));
            }
        },
    )
    .absolute()
    .size_full()
}

impl Workspace {
    /// The chips (mine's stripEntries).
    pub(super) fn strip_entries(&self) -> Vec<Entry> {
        let mut out = Vec::new();
        for (kind, vendor, label) in [(Kind::Claude, Vendor::Claude, "Claude"), (Kind::Codex, Vendor::Codex, "Codex")] {
            let names: Vec<String> = self.accounts.iter().filter(|a| a.vendor == vendor).map(|a| a.name.clone()).collect();
            let picked = self.selected_name(vendor, &self.active_ws);
            if names.is_empty() {
                out.push(Entry { kind, label, name: None, num: 0, picked: false });
            }
            let many = names.len() > 1;
            for (i, name) in names.iter().enumerate() {
                out.push(Entry { kind, label, name: Some(name.clone()), num: if many { i + 1 } else { 0 }, picked: many && picked.as_deref() == Some(name.as_str()) });
            }
        }
        out.push(Entry { kind: Kind::Agy, label: "agy", name: Some("agy".into()), num: 0, picked: false });
        out.push(Entry { kind: Kind::Opencode, label: "OpenCode", name: Some("opencode".into()), num: 0, picked: false });
        out
    }

    /// An account's windows, or None without numbers.
    pub(super) fn usage_of(&self, kind: Kind, name: Option<&str>) -> Option<Use> {
        let key = match kind {
            Kind::Claude => "claude",
            Kind::Codex => "codex",
            Kind::Agy => "agy",
            Kind::Opencode => "opencode",
            Kind::Shell => return None,
        };
        let name = name?;
        let u = self.usage.iter().find(|x| x.get("vendor").and_then(Value::as_str) == Some(key) && x.get("name").and_then(Value::as_str) == Some(name))?;
        let w = u.get("windows")?;
        let win = |k: &str| {
            let x = w.get(k)?;
            Some(Win { pct: x.get("pct")?.as_f64()?, resets_at: x.get("resets_at").and_then(parse_time), stale: x.get("stale").and_then(Value::as_bool).unwrap_or(false) })
        };
        Some(Use { five: win("five_hour"), week: win("weekly"), month: win("monthly") })
    }

    /// (the main %, the weekly % when both show, the ring's %): mine's chip numbers.
    fn chip_numbers(&self, e: &Entry) -> (Option<(i64, bool)>, Option<i64>, Option<i64>) {
        let u = self.usage_of(e.kind, e.name.as_deref());
        let main = u.and_then(|u| u.five.map(|w| (w, true)).or(u.week.map(|w| (w, false))));
        let pct = main.map(|(w, five)| (w.pct.round() as i64, five));
        let wk = u.and_then(|u| if u.five.is_some() { u.week } else { None }).map(|w| w.pct.round() as i64);
        let ring = pct.map(|(p, _)| p.max(wk.unwrap_or(0)));
        (pct, wk, ring)
    }

    /// API-key variables that make `kind` ignore its folder login (shown on its chip while the status bar is hidden).
    fn keys_for(&self, kind: Kind) -> Vec<String> {
        let vars: &[&str] = match kind {
            Kind::Claude => &["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "CLAUDE_CODE_OAUTH_TOKEN"],
            Kind::Codex => &["OPENAI_API_KEY"],
            _ => &[],
        };
        self.overriding.iter().filter(|k| vars.iter().any(|v| k.eq_ignore_ascii_case(v))).cloned().collect()
    }

    /// The chip's texts: "64%" (or "주 64%", "–") and "주 40%".
    fn chip_texts(&self, e: &Entry) -> (String, Option<String>) {
        let (pct, wk, _) = self.chip_numbers(e);
        let first = match pct {
            None => "–".to_string(),
            Some((p, true)) => format!("{p}%"),
            Some((p, false)) => format!("주 {p}%"),
        };
        (first, wk.map(|w| format!("주 {w}%")))
    }

    /// Widths for the strip's stages (titlebar::Measure): every chip in full, rings only, one chip.
    pub(super) fn chip_widths(&self, measure: &dyn Fn(&str, f32) -> f32) -> (f32, f32, f32) {
        let entries = self.strip_entries();
        let n = entries.len() as f32;
        let gaps = CHIP_GAP * (n - 1.).max(0.) + 4.;
        let warn = |e: &Entry| if !self.status_bar_shown() && !self.keys_for(e.kind).is_empty() { 14. } else { 0. };
        let full: f32 = entries
            .iter()
            .map(|e| {
                let (first, week) = self.chip_texts(e);
                let text = measure(&first, 11.5).max(week.map_or(0., |w| measure(&w, 10.)));
                4. + RING + 5. + text + 8. + warn(e)
            })
            .sum::<f32>()
            + gaps;
        let rings: f32 = entries.iter().map(|e| 3. + RING + 3. + warn(e)).sum::<f32>() + gaps;
        let merged_warn = if !self.status_bar_shown() && entries.iter().any(|e| !self.keys_for(e.kind).is_empty()) { 14. } else { 0. };
        let one = if entries.len() > 1 { 3. + RING + 5. + measure(&entries.len().to_string(), 11.) + 6. + 4. + merged_warn } else { rings };
        (full, rings, one)
    }

    /// The ring with the tool's logo and its number.
    fn ring_of(&self, e: &Entry, ring_pct: Option<i64>) -> AnyElement {
        div()
            .relative()
            .flex_none()
            .size(px(RING))
            .child(ring(ring_pct.map(|p| p as f32 / 100.), level_color(ring_pct.unwrap_or(0))))
            .child(div().absolute().inset_0().flex().items_center().justify_center().child(crate::assets::logo_round(e.kind, 12., 0.5)))
            .when(e.num > 0, |d| {
                d.child(
                    div()
                        .absolute()
                        .right(px(-4.))
                        .bottom(px(-3.))
                        .min_w(px(11.))
                        .h(px(11.))
                        .px(px(2.))
                        .rounded(px(6.))
                        .bg(hex(c().accent))
                        .text_color(hex(c().on_accent))
                        .text_size(px(8.5))
                        .font_weight(FontWeight::BOLD)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(e.num.to_string()),
                )
            })
            .into_any_element()
    }

    /// One chip; `full` with its text (stage 0 and the merged chip's list).
    fn chip(&self, e: &Entry, full: bool, in_list: bool, cx: &mut Context<Self>) -> AnyElement {
        let (pct, wk, ring_pct) = self.chip_numbers(e);
        let (first, week) = self.chip_texts(e);
        let warn = !self.status_bar_shown() && !self.keys_for(e.kind).is_empty();
        let id: SharedString = format!("uchip-{}-{}-{}", if in_list { "l" } else { "s" }, e.label, e.num).into();
        let card = self.card_text(e);
        // A fresh count when a Codex card is looked at (the thread reads at most once a minute).
        let wake = if e.kind == Kind::Codex { self.resets_waker() } else { None };
        let (kind, name, vendor) = (e.kind, e.name.clone(), e.vendor());
        let chip = name.clone();
        div()
            .id(id)
            .flex_none()
            .h(px(CHIP_H))
            .flex()
            .items_center()
            .gap(px(5.))
            .pl(px(if full { 4. } else { 3. }))
            .pr(px(if full { if in_list { 10. } else { 8. } } else { 3. }))
            .rounded_full()
            .text_color(hex(c().fg2))
            .text_size(px(11.5))
            .when(e.picked, |d| d.bg(ink(0.05)).text_color(hex(c().fg)))
            .hover(|s| s.bg(ink(0.08)).text_color(hex(c().fg)))
            .when(warn, |d| d.child(div().text_color(hex(c().warn)).text_size(px(12.)).child("⚠")))
            .child(self.ring_of(e, ring_pct))
            .when(full, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .line_height(px(12.))
                        .child(div().text_color(hex(match pct {
                            None => c().muted,
                            Some((p, _)) => text_color_for(p),
                        })).child(first))
                        .when_some(week.zip(wk), |d, (w, p)| d.child(div().text_size(px(10.)).text_color(hex(if p >= 60 { level_color(p) } else { c().muted })).child(w))),
                )
            })
            .when(!in_list, |d| {
                d.tooltip(move |_, cx| {
                    if let Some(w) = &wake {
                        let _ = w.send(false);
                    }
                    tip(&card, cx)
                })
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |ws, ev: &ClickEvent, window, cx| {
                cx.stop_propagation();
                ws.chip_list = false;
                let account = vendor.zip(name.clone());
                ws.launch_as(kind, ev.modifiers().shift, account, window, cx);
            }))
            .when_some(vendor, |d, v| {
                d.on_mouse_down(MouseButton::Right, cx.listener(move |ws, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    ws.chip_list = false;
                    ws.account_menu_for(Some(v), chip.clone(), ev.position, cx);
                }))
            })
            .into_any_element()
    }

    /// The hover card's text (mine's showCard, as lines).
    fn card_text(&self, e: &Entry) -> String {
        let mut lines = Vec::new();
        let acct = e.vendor().map(|_| e.name.as_deref().filter(|n| *n != "default").unwrap_or("기본").to_string());
        lines.push(match acct {
            Some(a) => format!("{} · {a}", e.label),
            None => e.label.to_string(),
        });
        let u = self.usage_of(e.kind, e.name.as_deref());
        let mut any = false;
        for (label, w) in [("5시간", u.and_then(|u| u.five)), ("주간", u.and_then(|u| u.week)), ("월간", u.and_then(|u| u.month))] {
            if let Some(w) = w {
                any = true;
                let left = time_left(w.resets_at);
                let old = if w.stale { " (예전 값)" } else { "" };
                lines.push(format!("{label} {}%{}{old}", w.pct.round() as i64, if left.is_empty() { String::new() } else { format!(" · {left}") }));
            }
        }
        // The company build reads no OpenCode usage (that takes its key from OpenCode's login file): no note why.
        let note = if e.kind == Kind::Opencode && !crate::COMPANY { self.opencode_note() } else { String::new() };
        if !any {
            lines.push(if note.is_empty() { "사용량 없음".into() } else { note });
        } else if !note.is_empty() {
            lines.push(note);
        }
        if e.kind == Kind::Codex && !crate::COMPANY {
            let credit = resets_model::credit_text(e.name.as_deref().and_then(|n| self.reset_of(n)), resets_model::local_offset());
            if !credit.is_empty() {
                lines.push(credit);
            }
        }
        let keys = self.keys_for(e.kind);
        if !keys.is_empty() {
            lines.push(format!("⚠ {}가 있어 계정 폴더 로그인 대신 그 키가 쓰입니다", keys.join(", ")));
        }
        lines.push(format!("누르면 새 탭 · Shift 분할{}", if e.vendor().is_some() { " · 우클릭 계정" } else { "" }));
        lines.join("\n")
    }

    /// Why OpenCode shows no numbers, or "" (mine's opencodeNote).
    fn opencode_note(&self) -> String {
        if !self.readers.opencode_key {
            return "사용량은 OPENCODE_API_KEY가 있을 때 보입니다".into();
        }
        let u = self.usage.iter().find(|x| x.get("vendor").and_then(Value::as_str) == Some("opencode"));
        match u.and_then(|u| u.get("error")).and_then(Value::as_str) {
            Some(e) => format!("사용량을 못 읽음: {e}"),
            None => String::new(),
        }
    }

    /// All the chips as one: the fullest one's ring and logo, and how many there are; pressing it lists them.
    fn merged_chip(&self, entries: &[Entry], cx: &mut Context<Self>) -> AnyElement {
        let top = entries.iter().max_by_key(|e| self.chip_numbers(e).2.unwrap_or(-1)).cloned().unwrap_or_else(|| entries[0].clone());
        let ring_pct = self.chip_numbers(&top).2;
        let warn = !self.status_bar_shown() && entries.iter().any(|e| !self.keys_for(e.kind).is_empty());
        let title = format!(
            "사용량 {}개{}",
            entries.len(),
            ring_pct.map_or(String::new(), |p| format!(" · 가장 찬 것 {}{} {p}%", top.label, if top.num > 0 { format!(" {}", top.num) } else { String::new() }))
        );
        let bounds = Rc::clone(&self.chip_list_at);
        div()
            .id("uchip-merged")
            .relative()
            .flex_none()
            .h(px(CHIP_H))
            .flex()
            .items_center()
            .gap(px(5.))
            .pl(px(3.))
            .pr(px(6.))
            .rounded_full()
            .text_color(hex(c().fg2))
            .text_size(px(11.))
            .when(self.chip_list, |d| d.bg(ink(0.08)))
            .hover(|s| s.bg(ink(0.08)).text_color(hex(c().fg)))
            .child(canvas(move |b, _, _| bounds.set(Some(b)), |_, _, _, _| {}).absolute().size_full())
            .when(warn, |d| d.child(div().text_color(hex(c().warn)).text_size(px(12.)).child("⚠")))
            .child(self.ring_of(&top, ring_pct))
            .child(entries.len().to_string())
            .tooltip(move |_, cx| tip(&title, cx))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|ws, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                ws.chip_list = !ws.chip_list;
                cx.notify();
            }))
            .into_any_element()
    }

    /// The chips for `stage` (titlebar.rs): in full, rings only, or one.
    pub(super) fn render_chips(&mut self, stage: u8, cx: &mut Context<Self>) -> AnyElement {
        let entries = self.strip_entries();
        if stage < 2 || entries.len() < 2 {
            self.chip_list = false;
        }
        let row = div().id("strip-usage").flex_none().flex().items_center().gap(px(CHIP_GAP)).mr(px(4.));
        if stage >= 2 && entries.len() > 1 {
            return row.child(self.merged_chip(&entries, cx)).into_any_element();
        }
        let chips: Vec<AnyElement> = entries.iter().map(|e| self.chip(e, stage == 0, false, cx)).collect();
        row.children(chips).into_any_element()
    }

    /// The merged chip's list: every chip in full under it (a window-level overlay); away or Escape closes it.
    pub(super) fn render_chip_list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.chip_list {
            return None;
        }
        let at = self.chip_list_at.get()?;
        let entries = self.strip_entries();
        let rows: Vec<AnyElement> = entries.iter().map(|e| self.chip(e, true, true, cx)).collect();
        let max_h = (f32::from(window.viewport_size().height) - f32::from(at.bottom()) - 14.).max(80.);
        Some(
            deferred(
                anchored().position(point(at.right(), at.bottom() + px(6.))).anchor(Anchor::TopRight).snap_to_window().child(
                    div()
                        .id("uchip-list")
                        .occlude()
                        .min_w(px(150.))
                        .max_h(px(max_h))
                        .overflow_y_scroll()
                        .p(px(6.))
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .rounded(px(12.))
                        .bg(c().float())
                        .shadow(overlays::raised())
                        .font_family(ui_font())
                        .children(rows)
                        .on_mouse_down_out(cx.listener(|ws, ev: &MouseDownEvent, _, cx| {
                            // The merged chip itself toggles it (closing here would let its click open it again).
                            if ws.chip_list_at.get().is_some_and(|b| b.contains(&ev.position)) {
                                return;
                            }
                            ws.chip_list = false;
                            cx.notify();
                        })),
                ),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    /// The status bar's usage items: per account the focused pane started with (and agy, OpenCode), the 5-hour
    /// window (else the weekly one), then the weekly %, and a Codex account's GPT resets (mine's usageItem).
    fn status_items(&self) -> Vec<StatusItem> {
        let pane = self.focused().and_then(|id| self.panes.get(&id));
        let (now, offset) = (resets_model::now_s(), resets_model::local_offset());
        let mut out = Vec::new();
        for (kind, vendor) in [(Kind::Claude, Some(Vendor::Claude)), (Kind::Codex, Some(Vendor::Codex)), (Kind::Agy, None), (Kind::Opencode, None)] {
            let name = match (kind, vendor) {
                (Kind::Agy, _) => Some("agy".to_string()),
                (Kind::Opencode, _) => Some("opencode".to_string()),
                (_, Some(v)) => pane.and_then(|p| p.accounts.get(v).map(str::to_string)).or_else(|| self.selected_name(v, &self.active_ws)),
                _ => None,
            };
            let Some(u) = self.usage_of(kind, name.as_deref()) else { continue };
            let Some((main, five)) = u.five.map(|w| (w, true)).or(u.week.map(|w| (w, false))) else { continue };
            let pct = main.pct.round() as i64;
            let left = time_left(main.resets_at);
            let text = format!("{}{pct}%{}", if five { "" } else { "주간 " }, if left.is_empty() { String::new() } else { format!(" · {left}") });
            let week = if five { u.week.map(|w| (w.pct.round() as i64, resets_model::reset_hint(w.resets_at, now, offset))) } else { None };
            let r = if kind == Kind::Codex && !crate::COMPANY { name.as_deref().and_then(|n| self.reset_of(n)) } else { None };
            let credit = r.and_then(|r| r.get("count")).and_then(Value::as_f64).filter(|c| *c > 0.).map(|c| (c as i64, resets_model::credit_text(r, offset)));
            out.push(StatusItem { kind, pct, text, hint: resets_model::reset_hint(main.resets_at, now, offset), week, credit });
        }
        out
    }

    /// The status bar's usage: a bar and "64% · 2시간 10분" (its reset time on hover), "주간 40%", "초기화권 2".
    pub(super) fn status_usage(&self) -> Vec<AnyElement> {
        let hover = |d: Stateful<Div>, text: String| if text.is_empty() { d } else { d.tooltip(move |_, cx| tip(&text, cx)) };
        self.status_items()
            .into_iter()
            .enumerate()
            .map(|(i, it)| {
                let pct = it.pct;
                // Each tool's usage stays on one line at its width (the account text gives way first).
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(crate::assets::logo(it.kind, 13.))
                    .child(div().flex_none().w(px(46.)).h(px(4.)).rounded_full().bg(ink(0.12)).child(div().h_full().rounded_full().w(px(46. * (pct.clamp(0, 100) as f32) / 100.)).bg(hex(level_color(pct)))))
                    .child(hover(div().id(("usage-main", i)).text_color(hex(text_color_for(pct))).child(it.text), it.hint))
                    .when_some(it.week, |d, (wp, hint)| d.child(hover(div().id(("usage-week", i)).text_color(hex(if wp >= 60 { level_color(wp) } else { c().muted })).child(format!("주간 {wp}%")), hint)))
                    .when_some(it.credit, |d, (n, text)| d.child(hover(div().id(("usage-credit", i)).text_color(hex(c().muted)).child(format!("초기화권 {n}")), text)))
                    .into_any_element()
            })
            .collect()
    }

    /// The status bar's usage as text, item by item. For smokes.
    pub fn status_texts(&self) -> Vec<String> {
        self.status_items()
            .into_iter()
            .map(|it| {
                let mut t = it.text;
                if let Some((wp, _)) = it.week {
                    t.push_str(&format!(" 주간 {wp}%"));
                }
                if let Some((n, _)) = it.credit {
                    t.push_str(&format!(" 초기화권 {n}"));
                }
                t
            })
            .collect()
    }

    /// A chip's two texts and its card, by "Codex:default" (chips_state's names). For smokes.
    pub fn chip_detail(&self, key: &str) -> Option<(String, Option<String>, String)> {
        let e = self.strip_entries().into_iter().find(|e| format!("{}:{}", e.label, e.name.clone().unwrap_or_default()) == key)?;
        let (first, week) = self.chip_texts(&e);
        Some((first, week, self.card_text(&e)))
    }

    /// A new tab (Shift: beside the focused pane) of `kind`; `account` is used for it alone (a usage chip).
    pub fn launch_as(&mut self, kind: Kind, split: bool, account: Option<(Vendor, String)>, window: &mut Window, cx: &mut Context<Self>) {
        // A chip of an account taken off the list since: nothing starts (not under another account); the chips redraw.
        if let Some((v, n)) = &account {
            self.reload_accounts(cx);
            if !self.accounts.iter().any(|a| a.vendor == *v && &a.name == n) {
                self.notice(format!("{} 계정이 목록에 없어요", accounts::display_name(n)), cx);
                cx.notify();
                return;
            }
        }
        self.launch_account = account;
        self.launch(kind, split, window, cx);
        self.launch_account = None;
    }

    /// The strip's stage (titlebar.rs) and where the merged chip was drawn. For smokes.
    pub fn strip_stage(&self) -> (u8, Option<Bounds<Pixels>>) {
        (self.stage.get(), self.chip_list_at.get())
    }

    /// The chips' (vendor:name, main text) in strip order, the stage-2 list open. For smokes.
    pub fn chips_state(&self) -> (Vec<(String, String)>, bool) {
        (self.strip_entries().iter().map(|e| (format!("{}:{}", e.label, e.name.clone().unwrap_or_default()), self.chip_texts(e).0)).collect(), self.chip_list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels() {
        assert_eq!(level_color(59), c().accent);
        assert_eq!(level_color(60), c().warn);
        assert_eq!(level_color(85), c().err);
    }
}
