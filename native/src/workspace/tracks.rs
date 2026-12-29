//! The orchestration tracks at the foot of the wide sidebar (crate::tracks reads them), off until chosen (settings'
//! [orchestration] show_tracks, or the button in the title strip). Two looks (tracks_style): "today", a row for each
//! who works or has a part by the settings as in a music editor, the last 15 minutes wider than the day before them;
//! "one", all of them in one
//! lane, Claude at its floor and whom it asked above it, a click between the last 90 minutes and today. Jev's marks are
//! the decisions on who does what how deep; a bar is as high as the effort asked for. They are the focused pane's
//! Claude Code session's; where there is none (홈, a shell, another agent) every session's together. Nothing moves by
//! itself: drawn again when something happens, and once a minute.

use super::*;
use crate::tracks::{Bar, CUT, Effort, LEVELS, Part, Parts, Span, Tracks, View, Who, now_utc, view};
use gpui::{AnyElement, fill, size};

/// A row's height, and in a low window; in one lower still the workspaces need the room.
const ROW: f32 = 50.;
const ROW_LOW: f32 = 41.;
const LOW: f32 = 820.;
const TOO_LOW: f32 = 640.;
const LANE: f32 = 14.;
/// The one lane's: Claude's band at its floor, a level above it, the decisions at its top; a name's row under it.
const BAND: f32 = 9.;
const LEVEL: f32 = 18.;
const LEVEL_LOW: f32 = 15.;
const NAME: f32 = 25.;
const NAME_LOW: f32 = 22.;

pub struct Panel {
    /// The window is high enough for them.
    room: bool,
    /// The reading thread, and what takes its news in (dropped together: nothing old comes after).
    run: Option<(Tracks, gpui::Task<()>)>,
    /// The Claude config folders it reads.
    dirs: Vec<std::path::PathBuf>,
    parts: Parts,
    /// Whose tracks are drawn: the focused pane, and its session (None: every one).
    pane: Option<PaneId>,
    session: Option<String>,
    view: Option<View>,
    /// The one lane stands for today, not for the last 90 minutes (a click on it).
    day: bool,
    /// They were on at the last look at the settings.
    was_on: bool,
    /// Claude Code is not handed the settings.
    apart: bool,
    /// The session shown works by settings from before the last change.
    behind: bool,
}

impl Panel {
    pub fn new(was_on: bool) -> Panel {
        Panel { was_on, apart: false, behind: false, day: false, room: true, run: None, dirs: Vec::new(), parts: Parts::new(), pane: None, session: None, view: None }
    }
}

fn color(who: Who) -> Hsla {
    let dark = c().dark;
    hex(match who {
        Who::Gemini => if dark { 0x79a6f6 } else { 0x3f74d1 },
        Who::Claude => 0xd97757,
        Who::Gpt => c().fg,
        Who::Open => if dark { 0xcdaa66 } else { 0x99752c },
    })
}

fn height(e: Effort) -> f32 {
    match e {
        Effort::Low => 4.,
        Effort::None | Effort::Medium => 6.,
        Effort::High => 9.,
        Effort::Xhigh | Effort::Max => 13.,
    }
}

impl Workspace {
    /// The tracks are on screen.
    pub fn tracks_shown(&self) -> bool {
        self.config.orchestration.show_tracks && self.sidebar_wide && !crate::COMPANY
    }

    /// The button and the palette: off when they are seen, else on, with the sidebar they stand in.
    pub fn toggle_tracks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if crate::COMPANY {
            return;
        }
        let show = !self.tracks_shown();
        // (On, in the narrow sidebar: it only has to be widened.)
        if show != self.config.orchestration.show_tracks && !self.save_settings_values("orchestration", &[("show_tracks", serde_json::Value::from(show))], window, cx) {
            return;
        }
        if show && !self.sidebar_wide {
            self.toggle_sidebar(window, cx);
        }
        self.tracks_sync(cx);
        cx.notify();
    }

    /// The settings were read again: on or off, or another look. Just turned on, they come with the sidebar they
    /// stand in.
    pub(super) fn tracks_settings(&mut self, cx: &mut Context<Self>) {
        let on = self.config.orchestration.show_tracks && !crate::COMPANY;
        if on && !std::mem::replace(&mut self.tracks.was_on, on) && !self.sidebar_wide {
            // (The keyboard stays where it is: the settings window, most likely.)
            self.sidebar_wide = true;
            self.close_programs(cx);
            self.save_soon(cx);
        }
        self.orch_noted();
        self.tracks_sync(cx);
        if on {
            self.orch_look(cx);
        }
        // Worked out anew when drawn.
        self.tracks.view = None;
    }

    /// Which tools there are, or how Claude Code gets the rules, was looked up again.
    pub(super) fn tracks_anew(&mut self) {
        self.tracks.view = None;
    }

    /// A click on the one lane: today, or the last 90 minutes.
    pub fn tracks_day(&mut self, cx: &mut Context<Self>) {
        self.tracks.day = !self.tracks.day;
        self.tracks_refresh();
        cx.notify();
    }

    fn tracks_span(&self) -> Span {
        match (self.config.orchestration.tracks_style.as_str(), self.tracks.day) {
            ("one", false) => Span::Recent,
            ("one", true) => Span::Day,
            _ => Span::Split,
        }
    }

    /// The logs are read only while the tracks are on screen and the window is in front.
    pub(super) fn tracks_sync(&mut self, cx: &mut Context<Self>) {
        // A test run reads only the home made for it (regress.ps1), never the user's own logs.
        let may = crate::smoke::name().is_none_or(|n| matches!(n, "tracks" | "look-tracks" | "look-tracks-one"));
        let want = self.tracks_shown() && self.tracks.room && self.front && may;
        let mut dirs = vec![nook::accounts::Vendor::Claude.default_dir()];
        dirs.extend(self.accounts.iter().filter(|a| a.vendor == nook::accounts::Vendor::Claude).map(|a| a.dir.clone()));
        // An account was added or taken away: read anew.
        if want && (self.tracks.run.is_none() || self.tracks.dirs != dirs) {
            let (tx, mut rx) = futures::channel::mpsc::unbounded::<Parts>();
            self.tracks.dirs = dirs.clone();
            let run = Tracks::start(dirs, move |p| tx.unbounded_send(p).is_ok());
            let news = cx.spawn(async move |ws: WeakEntity<Workspace>, cx: &mut AsyncApp| {
                while let Some(p) = rx.next().await {
                    let r = ws.update(cx, |ws, cx| {
                        ws.tracks.parts = p;
                        if ws.tracks_refresh() {
                            cx.notify();
                        }
                    });
                    if r.is_err() {
                        break;
                    }
                }
            });
            self.tracks.run = Some((run, news));
            self.orch_look(cx);
        }
        if !self.config.orchestration.show_tracks {
            // Off: nothing of it is left, the reading thread neither.
            self.tracks = Panel::new(false);
        } else if let Some((t, _)) = &self.tracks.run {
            t.set_active(want);
        }
    }

    /// The session of the focused pane: "" for a Claude Code whose session is not known yet, None where there is none.
    fn tracks_session(&self) -> Option<String> {
        let p = self.panes.get(&self.focused()?).filter(|p| p.face() == Kind::Claude && p.ended.is_none())?;
        Some(p.session.clone().unwrap_or_default())
    }

    /// Pane `id`'s note was read (agents.rs): a Claude Code just started is known a moment later than it is drawn, and
    /// one may go over to another session (/clear, /resume).
    pub(super) fn tracks_known(&mut self, id: PaneId, cx: &mut Context<Self>) {
        let mine = self.tracks_shown() && self.tracks.pane == Some(id);
        if mine && self.tracks_session() != self.tracks.session && self.tracks_refresh() {
            cx.notify();
        }
    }

    /// Works out what is drawn; whether it is something else than before.
    fn tracks_refresh(&mut self) -> bool {
        let (session, span) = (self.tracks_session(), self.tracks_span());
        self.tracks.pane = self.focused();
        let parts: Vec<&Part> = match &session {
            Some(id) => self.tracks.parts.get(id).into_iter().collect(),
            None => self.tracks.parts.values().collect(),
        };
        let crew = self.orch_crew();
        let behind = session.as_ref().and_then(|id| self.tracks.parts.get(id)).is_some_and(|p| self.orch_behind(p));
        let v = Some(view(parts.into_iter(), now_utc(), crate::resets_model::local_offset(), span, &crew));
        self.tracks.apart = crew.apart;
        let new = v != self.tracks.view || session != self.tracks.session || behind != self.tracks.behind;
        self.tracks.behind = behind;
        (self.tracks.view, self.tracks.session) = (v, session);
        new
    }

    /// What the button says.
    pub(super) fn tracks_hint(&self) -> &'static str {
        match (self.tracks_shown(), self.tracks.room) {
            (true, true) => "오케스트레이션 표시 끄기",
            (true, false) => "오케스트레이션 표시 끄기 (창이 낮아 지금은 안 보여요)",
            _ => "오케스트레이션 표시 켜기",
        }
    }

    /// (whose: a session's id or None for all, what is drawn), for a smoke.
    pub fn tracks_behind(&self) -> bool {
        self.tracks.behind
    }

    pub fn tracks_state(&self) -> (Option<String>, Option<View>) {
        (self.tracks.session.clone(), self.tracks.view.clone())
    }

    pub(super) fn render_tracks(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tall = f32::from(window.viewport_size().height);
        if self.tracks.room != (tall >= TOO_LOW) {
            self.tracks.room = tall >= TOO_LOW;
            self.tracks_sync(cx);
        }
        if !self.tracks_shown() || !self.tracks.room {
            return None;
        }
        // Another pane has the keyboard now (Alt+arrows, a click, another tab): its session's.
        if self.tracks.view.is_none() || self.tracks.pane != self.focused() {
            self.tracks_refresh();
        }
        let v = self.tracks.view.clone()?;
        let one = v.span != Span::Split;
        let low = tall < LOW;
        let muted = hex(c().muted);
        let line = |kind: Kind, name: String, say: String, on: bool, used: bool| {
            div()
                .flex()
                .items_center()
                .h(px(19.))
                .gap(px(9.))
                .child(div().flex_none().w(px(15.)).when(!used, |d| d.opacity(0.5)).child(crate::assets::logo(kind, 15.)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_color(if on { hex(c().fg) } else if used { hex(c().fg2) } else { muted })
                        .when(on, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .child(name),
                )
                .child(div().flex_none().text_size(px(12.)).text_color(if on { hex(c().fg) } else { muted }).child(say))
        };
        let (decided, say) = match &v.decided {
            Some((true, s)) => (true, s.clone()),
            // Said plainly: it was not Jev.
            Some((false, s)) => (false, format!("규칙 · {s}")),
            None => (false, String::new()),
        };
        // Each of the five: its line, and its marks or bars.
        let sand = color(Who::Open);
        let ticks = v.marks.iter().map(|m| if m.1 { Mark::up(m.0, 11., sand) } else { Mark::up(m.0, 6., sand.opacity(0.6)) }).collect();
        let mut rows: Vec<(_, Vec<Mark>)> = Vec::new();
        if v.jev {
            rows.push((line(Kind::Opencode, "Jev".into(), say, false, decided), ticks));
        }
        for r in &v.rows {
            let kind = match r.who {
                Who::Gemini => Kind::Agy,
                Who::Claude => Kind::Claude,
                Who::Gpt => Kind::Codex,
                Who::Open => Kind::Opencode,
            };
            let paint = color(r.who);
            let bars = r.bars.iter().map(|b| Mark { from: b.from, to: b.to, up: 0., h: height(b.effort), color: paint }).collect();
            rows.push((line(kind, r.name.clone(), r.say.clone(), r.on, !r.bars.is_empty()), bars));
        }
        let whose = if self.tracks.session.is_some() { "이 칸" } else { "모든 세션" };
        let head = div().flex().justify_between().pb(px(9.)).text_size(px(12.)).text_color(muted).child("오케스트레이션").child(whose);
        let axis = div().relative().flex().justify_between().text_size(px(11.)).text_color(muted).child(v.start.clone()).child("지금");
        // The settings are not Claude Code's yet: said here, where they would be seen at work.
        let apart = if self.tracks.apart {
            Some((c().accent, "설정이 Claude에 연결되지 않음"))
        } else {
            self.tracks.behind.then_some((c().muted, "이 Claude는 바뀌기 전 설정 그대로"))
        };
        let apart = apart.map(|(color, text)| {
            div()
                .id("tracks-apart")
                .pb(px(9.))
                .text_size(px(12.))
                .text_color(hex(color))
                .cursor_pointer()
                .hover(|s| s.text_color(hex(c().fg)))
                .child(text)
                .on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.open_settings(Some("orchestration"), window, cx)))
        });
        let out = div().id("tracks").flex_none().flex().flex_col().px(px(6.)).child(head).children(apart);
        if !one {
            let row_h = if low { ROW_LOW } else { ROW };
            let rows = rows.into_iter().map(|(head, marks)| div().flex_none().h(px(row_h)).flex().flex_col().gap(px(3.)).child(head).child(lane(marks, LANE, true)));
            let near = div().absolute().left(relative(CUT)).ml(px(-24.)).w(px(48.)).flex().justify_center().child("15분 전");
            return Some(out.children(rows).child(axis.child(near).mt(px(41. - row_h))).into_any_element());
        }
        let level = if low { LEVEL_LOW } else { LEVEL };
        // Claude's band is its floor; whom it asked, on their levels above it; the decisions along the top.
        let mut marks = Vec::new();
        for r in &v.rows {
            let paint = color(r.who);
            marks.extend(r.bars.iter().map(|b: &Bar| match r.who {
                Who::Claude => Mark { from: b.from, to: b.to, up: 0., h: BAND, color: paint },
                // A level is as high as the highest effort and a pixel between them.
                _ => Mark { from: b.from, to: b.to, up: BAND + 2. + b.level as f32 * level, h: (height(b.effort) * (level - 1.) / 13.).round(), color: paint },
            }));
        }
        let high = BAND + 2. + LEVELS as f32 * level + 11.;
        marks.extend(v.marks.iter().map(|m| Mark { from: m.0, to: m.0, up: high - 5., h: 5., color: if m.1 { hex(c().fg) } else { muted.opacity(0.7) } }));
        let score = div()
            .id("tracks-score")
            .cursor_pointer()
            .child(lane(marks, high, false))
            .child(axis.pt(px(4.)).pb(px(8.)))
            .tooltip(hint(if v.span == Span::Day { "누르면 최근 90분" } else { "누르면 오늘 하루" }))
            .on_click(cx.listener(|ws, _: &ClickEvent, _, cx| ws.tracks_day(cx)));
        let names = rows.into_iter().map(|(head, _)| div().flex_none().h(px(if low { NAME_LOW } else { NAME })).child(head));
        Some(out.child(score).children(names).into_any_element())
    }
}

/// A bar on a lane: from, to (parts of its width), how far above the floor, how high.
struct Mark {
    from: f32,
    to: f32,
    up: f32,
    h: f32,
    color: Hsla,
}

impl Mark {
    fn up(at: f32, h: f32, color: Hsla) -> Mark {
        Mark { from: at, to: at, up: 0., h, color }
    }
}

/// A lane `high` px high: its floor, `marks` on it, and (`cut`) the line where its last 15 minutes begin.
fn lane(marks: Vec<Mark>, high: f32, cut: bool) -> gpui::Canvas<()> {
    let (floor, line) = (ink(0.14), ink(0.32));
    canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let (w, bottom) = (f32::from(b.size.width), b.bottom());
            for m in &marks {
                // Whole pixels, two at the least, and none past the edge.
                let wide = (m.to * w - m.from * w).round().max(2.);
                let x = (m.from * w).round().min(w - wide).max(0.);
                window.paint_quad(fill(Bounds::new(point(b.left() + px(x), bottom - px(m.up + m.h)), size(px(wide), px(m.h))), m.color));
            }
            window.paint_quad(fill(Bounds::new(point(b.left(), bottom - px(1.)), size(b.size.width, px(1.))), floor));
            if cut {
                window.paint_quad(fill(Bounds::new(point(b.left() + px((CUT * w).round()), b.top()), size(px(1.), b.size.height)), line));
            }
        },
    )
    .w_full()
    .h(px(high))
}
