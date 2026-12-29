//! The pipeline panel (mine's ui/pipeline.js; right side, where the side chat goes, one of them at a time): the user's
//! dev pipeline as group chats, one room per task (or per Claude Code session: `talk` makes those by itself), drawn like DMs in mine's colours — the agents' bubbles on the left
//! in runs (name over the first, picture by the last), Jev's decisions as centred notes, time lines between, who is
//! typing; the user's own messages on the right. Read from the pipeline's own log (`nook::pipeline` reads
//! events.jsonl while this is open; nothing runs while it is closed). A room started from a mine tab (jev.py start
//! records the pane) has a message box: what is sent is typed into that tab's Claude Code as if typed there, pictures
//! (Ctrl+V, the button, or dropped) by their path.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use gpui::{
    AnyElement, AsyncWindowContext, ClickEvent, Context, Entity, FontWeight, ImageSource, MouseButton, RenderImage, ScrollHandle, SharedString,
    Subscription, Task, WeakEntity, Window, div, img, prelude::*, px, rgb,
};
use nook::agents::Kind;
use nook::pipeline::{PipeOut, Pipeline};
use serde_json::{Value, json};

use super::Workspace;
use crate::layout::PaneId;
use crate::markdown::{Doc, OnLink};
use crate::pipeline_model as pm;
use crate::talk::{self, Live, Talk};
use crate::text_area::{AreaEvent, TextArea};
use crate::theme::c;

const MAX_IMAGES: usize = 6;
const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;
/// How often the "입력 중 · N분" minutes move while someone types.
const TICK: Duration = Duration::from_secs(30);
/// How often the panes' Claude sessions are handed to the talk (one small note read for each).
const FEED: Duration = Duration::from_secs(2);
/// Rooms remembered as read (the newest).
const SEEN_KEEP: usize = 200;
/// A brief longer than this many blocks is drawn a screenful at a time.
const LONG_DOC: usize = 40;

/// What "read" means for a room: its last time and how many lines (two lines in the same second still count). An
/// older store kept the time alone.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Seen {
    At(String),
    Mark(String, u64),
}

impl Seen {
    fn time(&self) -> &str {
        match self {
            Seen::At(t) | Seen::Mark(t, _) => t,
        }
    }
}

fn mark(t: &pm::Task) -> Seen {
    Seen::Mark(t.last.clone(), t.events.iter().filter(|e| e.get("kind").and_then(Value::as_str) != Some("gist")).count() as u64)
}

fn seen_path() -> PathBuf {
    nook::paths::data_dir().join("pipeline-seen.json")
}

/// A room's begun steps and its last thing said (who, line).
type RowParts = (Vec<pm::Typing>, (&'static str, String));

fn load_seen() -> Option<HashMap<String, Seen>> {
    let text = std::fs::read_to_string(seen_path()).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    Some(
        v.as_object()?
            .iter()
            .filter_map(|(k, v)| {
                let s = match v {
                    Value::String(t) => Seen::At(t.clone()),
                    Value::Object(o) => Seen::Mark(o.get("t")?.as_str()?.to_string(), o.get("n").and_then(Value::as_u64).unwrap_or(0)),
                    _ => return None,
                };
                Some((k.clone(), s))
            })
            .collect(),
    )
}

/// Only the newest rooms are kept; written whole to a new file first (a crash leaves the old one).
fn save_seen(seen: &HashMap<String, Seen>) {
    let mut keep: Vec<(&String, &Seen)> = seen.iter().collect();
    keep.sort_by(|a, b| b.1.time().cmp(a.1.time()));
    let mut out = serde_json::Map::new();
    for (k, s) in keep.into_iter().take(SEEN_KEEP) {
        out.insert(
            k.clone(),
            match s {
                Seen::At(t) => json!(t),
                Seen::Mark(t, n) => json!({ "t": t, "n": n }),
            },
        );
    }
    let path = seen_path();
    let tmp = path.with_extension("json.tmp");
    let r = std::fs::write(&tmp, Value::Object(out).to_string()).and_then(|_| std::fs::rename(&tmp, &path));
    if let Err(e) = r {
        crate::log(&format!("pipeline seen: {e}"));
    }
}

enum FileState {
    Loading,
    Ready { doc: Rc<Doc>, truncated: bool, list: Option<gpui::ListState> },
    Failed(String),
}

#[derive(Clone)]
struct Slot {
    req: u32,
    /// The kept picture's file name (None while it is being saved).
    name: Option<String>,
}

#[derive(Default, Clone)]
struct Draft {
    text: String,
    images: Vec<Slot>,
    note: String,
}

struct Sending {
    task: String,
    text: String,
    names: Vec<String>,
}

enum Thumb {
    Loading,
    Ready(Arc<RenderImage>),
    Failed,
}

/// A list row, worked out when the log changes (not every frame).
struct Row {
    who: &'static str,
    last: String,
    unread: bool,
}

pub(super) struct Pipe {
    pub open: bool,
    reader: Pipeline,
    tx: Option<futures::channel::mpsc::UnboundedSender<PipeOut>>,
    reading: Option<Task<()>>,
    events: Vec<pm::Event>,
    tasks: Vec<pm::Task>,
    rows: Vec<Row>,
    /// The room shown, or None for the list.
    pub view: Option<String>,
    /// The room's messages laid out (its task id and how many lines they came from).
    room: Option<(String, usize, Rc<Vec<pm::Msg>>)>,
    /// Who types in the room shown (worked out with the room, and on the ticker when it changes).
    room_typing: Vec<pm::Typing>,
    /// The day the room's times were written against (past midnight, yesterday's lines get their date).
    room_day: (i64, i64, i64),
    /// Per room, what changes only with its lines: its begun steps and its last thing said (keyed by its line count;
    /// one new line costs that room only, not every room's messages again).
    row_cache: HashMap<String, (usize, Rc<RowParts>)>,
    /// The box held text when last drawn (the send button shows by it).
    has_text: bool,
    missing: bool,
    loaded: bool,
    files: HashMap<String, FileState>,
    /// Files shown open (kept across redraws; one brief can go to two agents).
    open_files: HashSet<String>,
    req: u32,
    pending: HashMap<u32, String>,
    seen: Option<HashMap<String, Seen>>,
    drafts: HashMap<String, Draft>,
    /// Picture request -> the room it was added in.
    img_req: HashMap<u32, String>,
    sending: Option<Sending>,
    pub(super) input: Entity<TextArea>,
    /// The panel itself (the room list: no box drawn there) has the keyboard: Esc closes it, shortcuts work.
    focus: gpui::FocusHandle,
    /// Whose draft the box holds.
    input_task: Option<String>,
    ticker: Option<Task<()>>,
    typing_key: String,
    scroll: ScrollHandle,
    thumbs: HashMap<String, Thumb>,
    zoom: Option<(String, Option<Arc<RenderImage>>)>,
    /// Panes a message was just typed into: their Enter is on its way.
    enter_pending: HashSet<PaneId>,
    /// What makes the rooms talk while the panel is open (`talk`), what it last said of itself, and its two tasks:
    /// hearing from it, and telling it which sessions run.
    talk: Option<Talk>,
    talk_state: talk::State,
    talk_tasks: Vec<Task<()>>,
    /// The session whose lines OpenCode is writing now.
    asking: Option<String>,
    /// The Claude Code sessions in the panes now, looked at while the panel is open; and the names their users gave them
    /// (kept when one ends).
    live: HashMap<String, PaneId>,
    names: HashMap<String, String>,
    feed: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

/// What the smokes read.
pub struct PipeState {
    pub open: bool,
    pub reading: bool,
    pub view: Option<String>,
    /// (id, title, repo, state, last line, unread), in list order.
    pub rows: Vec<(String, String, String, &'static str, String, bool)>,
    pub typing_timer: bool,
    pub sending: bool,
    pub can_send: bool,
    pub note: String,
    pub draft_images: Vec<Option<String>>,
    /// The talk runs, and what it last said of itself.
    pub talking: bool,
    pub talk: talk::State,
    /// Someone's lines are being written.
    pub asking: Option<String>,
    /// Per row: where its pane is, and whether that pane has the keyboard (None: its session runs in none).
    pub places: Vec<Option<(String, bool)>>,
}

/// An actor's picture kind.
fn kind_of(logo: &str) -> Option<Kind> {
    Some(match logo {
        "claude" => Kind::Claude,
        "codex" => Kind::Codex,
        "agy" => Kind::Agy,
        "opencode" => Kind::Opencode,
        _ => return None,
    })
}

/// On the room of the pane that has the keyboard.
fn here_mark() -> gpui::Div {
    div().flex_none().px(px(6.)).rounded_full().text_size(px(10.5)).line_height(px(16.)).text_color(rgb(c().fg)).bg(rgb(c().accent_soft)).child("지금 칸")
}

fn avatar(who: &str, size: f32) -> AnyElement {
    match kind_of(pm::logo_of(who)) {
        Some(k) => crate::assets::logo_round(k, size, 0.5),
        None => div().size(px(size)).into_any_element(),
    }
}

/// A picture made small enough to show (`max` px on its long side), on a worker thread.
fn decode_thumb(path: PathBuf, max: u32) -> Option<Arc<RenderImage>> {
    let bytes = std::fs::read(path).ok()?;
    let img = image::load_from_memory(&bytes).ok()?;
    let img = if img.width() > max || img.height() > max { img.thumbnail(max, max) } else { img };
    let mut rgba = img.to_rgba8();
    for p in rgba.pixels_mut() {
        p.0.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(rgba)])))
}

impl Pipe {
    /// A room is shown, and its newest line (or nearly).
    fn at_end(&self) -> bool {
        let (o, m) = (self.scroll.offset().y, self.scroll.max_offset().y);
        self.view.is_some() && (m + o).abs() < px(40.)
    }

    /// The room's name: the one the user gave its session, else the log's. May be "".
    fn title(&self, t: &pm::Task) -> String {
        t.id.strip_prefix("session:").and_then(|s| self.names.get(s)).unwrap_or(&t.title).clone()
    }

    /// OpenCode is writing the room's lines (no one else is shown typing there).
    fn asked(&self, t: &pm::Task) -> bool {
        self.asking.is_some() && t.id.strip_prefix("session:") == self.asking.as_deref()
    }
}

impl Workspace {
    /// The pane a room's Claude Code runs in, if it still does.
    fn pipe_pane(&self, t: &pm::Task) -> Option<PaneId> {
        let live = &self.pipe.as_ref()?.live;
        let id = match t.id.strip_prefix("session:") {
            Some(s) => live.get(s).copied(),
            // A room of older scripts names its pane only; not when another session is known to be there.
            None => t.pane.as_deref().filter(|_| self.pipe_can_send(t)).and_then(|p| p.parse().ok()).filter(|id| !live.values().any(|x| x == id)),
        }?;
        self.panes.get(&id).is_some_and(|p| p.ended.is_none()).then_some(id)
    }

    /// Where pane `id` is, for someone looking at the window: its workspace and tab as far as there are others, and its
    /// place among the tab's panes. May be "".
    fn pane_place(&self, id: PaneId) -> String {
        let Some(tab) = self.panes.get(&id).and_then(|p| self.tabs.iter().find(|t| t.id == p.tab)) else { return String::new() };
        let beside: Vec<u32> = self.tabs.iter().filter(|t| t.ws == tab.ws).map(|t| t.id).collect();
        let space = (tab.ws != self.active_ws).then(|| self.space(&tab.ws).map(|s| s.name.clone())).flatten();
        let name = tab.name.clone().or_else(|| (beside.len() > 1).then(|| format!("{}번째 탭", beside.iter().position(|t| *t == tab.id).unwrap_or(0) + 1)));
        [space, name, Some(tab.root.place(id))].into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
    }

    fn pipe_new(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Pipe {
        let input = cx.new(|cx| {
            let mut a = TextArea::new("메시지 보내기…", 140., window, cx);
            a.take_images();
            a
        });
        let sub = cx.subscribe_in(&input, window, |ws, _, ev: &AreaEvent, window, cx| match ev {
            AreaEvent::Submit => ws.pipe_send(window, cx),
            AreaEvent::Cancel => ws.pipe_escape(window, cx),
            AreaEvent::Changed => ws.pipe_draft_changed(cx),
            AreaEvent::PasteImage(image) => ws.pipe_paste_image(image.clone(), cx),
            AreaEvent::Blur => {}
        });
        Pipe {
            focus: cx.focus_handle(),
            open: false,
            reader: Pipeline::new(),
            tx: None,
            reading: None,
            events: Vec::new(),
            tasks: Vec::new(),
            rows: Vec::new(),
            view: None,
            room: None,
            room_typing: Vec::new(),
            room_day: (0, 0, 0),
            row_cache: HashMap::new(),
            has_text: false,
            missing: false,
            loaded: false,
            files: HashMap::new(),
            open_files: HashSet::new(),
            req: 0,
            pending: HashMap::new(),
            seen: None,
            drafts: HashMap::new(),
            img_req: HashMap::new(),
            sending: None,
            input,
            input_task: None,
            ticker: None,
            typing_key: String::new(),
            scroll: ScrollHandle::new(),
            thumbs: HashMap::new(),
            zoom: None,
            enter_pending: HashSet::new(),
            talk: None,
            talk_state: talk::State::Off,
            talk_tasks: Vec::new(),
            asking: None,
            live: HashMap::new(),
            names: HashMap::new(),
            feed: None,
            _subs: vec![sub],
        }
    }

    pub fn pipe_open(&self) -> bool {
        !crate::COMPANY && self.pipe.as_ref().is_some_and(|p| p.open)
    }

    /// Opens or closes the panel (`show`: None toggles). Closed, nothing reads the log and no timer runs.
    pub fn toggle_pipeline(&mut self, show: Option<bool>, window: &mut Window, cx: &mut Context<Self>) {
        // The company build has no panel (keys and the palette do not offer it either).
        if crate::COMPANY {
            return;
        }
        let show = show.unwrap_or(!self.pipe_open());
        if show == self.pipe_open() {
            return;
        }
        // A test run reads (and writes) only a copy next to its own folder, never the pipeline's own log.
        if show && crate::smoke::name().is_some() && !test_events_ok() {
            crate::log("pipeline: a test run's NOOK_PIPELINE_EVENTS is not a copy of its own");
            return;
        }
        if show {
            // One panel on the right at a time.
            if self.chat_open() {
                self.toggle_chat(Some(false), window, cx);
            }
            if self.pipe.is_none() {
                let p = self.pipe_new(window, cx);
                self.pipe = Some(p);
            }
            let p = self.pipe.as_mut().unwrap();
            p.open = true;
            if p.seen.is_none() {
                p.seen = load_seen();
            }
            p.loaded = false;
            // Files are read again (they may have changed); a reply asked for before closing is not waited for.
            p.files.clear();
            p.pending.clear();
            let (tx, mut rx) = futures::channel::mpsc::unbounded::<PipeOut>();
            let reader_tx = tx.clone();
            p.reader.open_typed(move |o| reader_tx.unbounded_send(o).is_ok());
            p.tx = Some(tx);
            p.reading = Some(cx.spawn_in(window, async move |ws: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
                while let Some(o) = rx.next().await {
                    let mut batch = vec![o];
                    while let Ok(o) = rx.try_recv() {
                        batch.push(o);
                    }
                    let r = cx.update(|window, app| ws.update(app, |ws, cx| ws.pipe_out(batch, window, cx)));
                    if !matches!(r, Ok(Ok(()))) {
                        break;
                    }
                }
            }));
            self.pipe_focus(window, cx);
            self.pipe_talk_sync(window, cx);
            let feed = cx.spawn_in(window, async move |ws: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
                while let Ok(true) = ws.update(cx, |ws, cx| ws.pipe_feed(cx)) {
                    cx.background_executor().timer(FEED).await;
                }
            });
            if let Some(p) = self.pipe.as_mut() {
                p.feed = Some(feed);
            }
        } else if let Some(p) = self.pipe.as_mut() {
            p.open = false;
            p.talk = None;
            p.talk_tasks.clear();
            p.asking = None;
            p.feed = None;
            p.reader.close();
            p.tx = None;
            p.reading = None;
            p.ticker = None;
            p.zoom = None;
            // The pictures drawn go from the GPU's memory too.
            for (_, t) in p.thumbs.drain() {
                if let Thumb::Ready(i) = t {
                    let _ = window.drop_image(i);
                }
            }
            self.focus_active(window, cx);
        }
        cx.notify();
    }

    fn pipe_out(&mut self, batch: Vec<PipeOut>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.pipe.as_mut().filter(|p| p.open) else { return };
        let mut lines_came = false;
        for o in batch {
            match o {
                PipeOut::Lines { reset, lines, missing } => {
                    if reset {
                        // A reply to a request made before the reset (refused: what it was checked against was empty)
                        // is dropped; open files are asked for again below.
                        p.events.clear();
                        p.row_cache.clear();
                        p.files.clear();
                        p.pending.clear();
                        // A rewritten log: the room is laid out again even with as many lines.
                        p.room = None;
                    }
                    p.events.extend(pm::parse_lines(&lines).into_iter().map(Rc::new));
                    p.missing = missing;
                    p.loaded = true;
                    lines_came = true;
                }
                PipeOut::File { req, text, truncated, error } => {
                    let Some(path) = p.pending.remove(&req) else { continue };
                    let state = if error.is_empty() {
                        let doc = Rc::new(Doc::new(if text.is_empty() { "(비어 있음)" } else { &text }));
                        let list = (doc.blocks.len() > LONG_DOC).then(|| gpui::ListState::new(doc.blocks.len(), gpui::ListAlignment::Top, px(600.)));
                        FileState::Ready { doc, truncated, list }
                    } else {
                        FileState::Failed(error)
                    };
                    p.files.insert(path, state);
                }
            }
        }
        if lines_came {
            // At the bottom of a room (or near it), new messages are followed.
            let follow = p.at_end();
            p.tasks = pm::group(&p.events);
            self.pipe_refresh(window, cx);
            // Still in that room (not sent back to the list by a rewritten log).
            if follow && let Some(p) = self.pipe.as_ref().filter(|p| p.view.is_some()) {
                p.scroll.scroll_to_bottom();
            }
        }
        cx.notify();
    }

    /// After the log or the clock moved: the rows, the room on screen, read marks, open files, the minutes ticker.
    fn pipe_refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input_had_keys = self.pipe.as_ref().is_some_and(|p| p.input.read(cx).focus_handle().is_focused(window));
        let Some(p) = self.pipe.as_mut() else { return };
        let now = pm::now_ms();
        if p.view.as_ref().is_some_and(|v| !p.tasks.iter().any(|t| &t.id == v)) {
            // Its room is gone (the log was rewritten): back to the list, its pictures with it, and the keyboard
            // from its box (not drawn any more) to the list, at its top.
            p.view = None;
            p.scroll.set_offset(gpui::point(px(0.), px(0.)));
            if input_had_keys {
                let h = p.focus.clone();
                window.focus(&h, cx);
            }
            p.zoom = None;
            for (_, t) in p.thumbs.drain() {
                if let Thumb::Ready(i) = t {
                    let _ = window.drop_image(i);
                }
            }
        }
        // The room's messages again only when its lines changed (or the day did: its times say which day then).
        let today = pm::today();
        let same_day = p.room_day == today;
        p.room = p.view.as_ref().and_then(|v| {
            let t = p.tasks.iter().find(|t| &t.id == v)?;
            match p.room.take() {
                Some(r) if r.0 == *v && r.1 == t.events.len() && same_day => Some(r),
                _ => {
                    let mut msgs = pm::messages(t);
                    pm::annotate(&mut msgs, today);
                    Some((v.clone(), t.events.len(), Rc::new(msgs)))
                }
            }
        });
        p.room_day = today;
        Self::pipe_rows_cached(p);
        p.room_typing = p
            .view
            .as_ref()
            .and_then(|v| p.row_cache.get(v))
            .map(|c| c.1.0.iter().filter(|t| pm::fresh(t, now)).cloned().collect())
            .unwrap_or_default();
        if p.loaded {
            Self::pipe_mark_seen(p);
        }
        let rows = p.tasks.iter().map(|t| {
            let c = &p.row_cache[&t.id].1;
            let busy: Vec<pm::Typing> = c.0.iter().filter(|b| pm::fresh(b, now)).cloned().collect();
            let (who, last) = pm::typing_line(&busy).unwrap_or_else(|| c.1.clone());
            Row { who, last, unread: Self::pipe_unread(p, t) }
        }).collect();
        p.rows = rows;
        // Open files are asked for (after a reset, again).
        let open: Vec<String> = p.open_files.iter().filter(|f| !p.files.contains_key(*f)).cloned().collect();
        for path in open {
            Self::pipe_ask_file(p, path);
        }
        p.typing_key = Self::pipe_typing_key(p, now);
        let typing = p.typing_key.bytes().any(|b| (b'1'..=b'9').contains(&b));
        if typing && p.ticker.is_none() {
            p.ticker = Some(cx.spawn_in(window, async move |ws: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
                loop {
                    cx.background_executor().timer(TICK).await;
                    let r = cx.update(|window, app| ws.update(app, |ws, cx| ws.pipe_tick(window, cx)));
                    if !matches!(r, Ok(Ok(true))) {
                        break;
                    }
                }
            }));
        } else if !typing {
            p.ticker = None;
        }
        self.pipe_sync_box(cx);
    }

    /// The minutes move; a step that went stale meanwhile changes who types. False: no one types, the ticker ends.
    fn pipe_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(p) = self.pipe.as_mut().filter(|p| p.open) else { return false };
        let now = pm::now_ms();
        let key = Self::pipe_typing_key(p, now);
        if key != p.typing_key {
            p.ticker = None;
            self.pipe_refresh(window, cx);
            cx.notify();
            return self.pipe.as_ref().is_some_and(|p| p.ticker.is_some());
        }
        cx.notify();
        true
    }

    /// Each room's begun steps and last line, worked out again only for rooms whose lines changed; rooms gone are
    /// forgotten.
    fn pipe_rows_cached(p: &mut Pipe) {
        let mut cache = std::mem::take(&mut p.row_cache);
        for t in &p.tasks {
            if cache.get(&t.id).is_none_or(|c| c.0 != t.events.len()) {
                cache.insert(t.id.clone(), (t.events.len(), Rc::new((pm::begun(t), pm::last_said(t)))));
            }
        }
        let ids: HashSet<&str> = p.tasks.iter().map(|t| t.id.as_str()).collect();
        cache.retain(|id, _| ids.contains(id.as_str()));
        p.row_cache = cache;
    }

    /// How many are typing in each room now (a change redraws the list).
    fn pipe_typing_key(p: &Pipe, now: i64) -> String {
        p.tasks
            .iter()
            .map(|t| p.row_cache.get(&t.id).map_or(0, |c| c.1.0.iter().filter(|b| pm::fresh(b, now)).count()).to_string())
            .collect::<Vec<_>>()
            .join(",")
    }

    /// First time ever: everything already there counts as read. The room on screen is read.
    fn pipe_mark_seen(p: &mut Pipe) {
        let mut changed = false;
        if p.seen.is_none() {
            p.seen = Some(p.tasks.iter().map(|t| (t.id.clone(), mark(t))).collect());
            changed = true;
        }
        if let Some(t) = p.view.as_ref().and_then(|v| p.tasks.iter().find(|t| &t.id == v)) {
            let m = mark(t);
            let seen = p.seen.as_mut().unwrap();
            if seen.get(&t.id) != Some(&m) {
                seen.insert(t.id.clone(), m);
                changed = true;
            }
        }
        if changed {
            save_seen(p.seen.as_ref().unwrap());
        }
    }

    fn pipe_unread(p: &Pipe, t: &pm::Task) -> bool {
        let Some(seen) = p.seen.as_ref() else { return false };
        if p.view.as_deref() == Some(t.id.as_str()) {
            return false;
        }
        // A session's room read before rooms went by session: its tasks' own marks (by time: the room has more lines).
        if !seen.contains_key(&t.id) && t.id.starts_with("session:") {
            // Each task's own: unread if one was never read or has a line after its mark (a room of a session with no
            // task yet: never read).
            return t.tasks.is_empty() || t.tasks.iter().any(|(k, last)| seen.get(k).is_none_or(|m| last.as_str() > m.time()));
        }
        match (seen.get(&t.id), mark(t)) {
            (None, _) => true,
            (Some(Seen::At(s)), _) => t.last.as_str() > s.as_str(),
            (Some(Seen::Mark(st, sn)), Seen::Mark(mt, mn)) => mt > *st || (mt == *st && mn > *sn),
            _ => false,
        }
    }

    fn pipe_ask_file(p: &mut Pipe, path: String) {
        if p.files.contains_key(&path) || p.pending.values().any(|x| *x == path) {
            return;
        }
        let Some(tx) = p.tx.clone() else { return };
        p.req += 1;
        p.pending.insert(p.req, path.clone());
        p.files.insert(path.clone(), FileState::Loading);
        p.reader.read_typed(p.req, path, move |o| {
            let _ = tx.unbounded_send(o);
        });
    }

    /// A file's ▸ pressed: shown (read the first time) or hidden.
    pub fn pipe_toggle_file(&mut self, path: &str, cx: &mut Context<Self>) {
        let Some(p) = self.pipe.as_mut() else { return };
        if !p.open_files.remove(path) {
            p.open_files.insert(path.to_string());
            if matches!(p.files.get(path), None | Some(FileState::Failed(_))) {
                p.files.remove(path);
                Self::pipe_ask_file(p, path.to_string());
            }
        }
        cx.notify();
    }

    /// A room from the list (None: back to the list).
    pub fn pipe_view(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.pipe.as_mut() else { return };
        // A room opens at its newest line; the list (newest first) at its top.
        if id.is_some() {
            p.scroll.scroll_to_bottom();
        } else {
            p.scroll.set_offset(gpui::point(px(0.), px(0.)));
        }
        p.view = id;
        p.room = None;
        p.zoom = None;
        // The pictures of the room left go (made again when shown): at most one room's at a time.
        for (_, t) in p.thumbs.drain() {
            if let Thumb::Ready(i) = t {
                let _ = window.drop_image(i);
            }
        }
        self.pipe_refresh(window, cx);
        self.pipe_focus(window, cx);
        cx.notify();
    }

    /// The keyboard to the room's box when a room is shown, else to the panel (the list has no box).
    fn pipe_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.pipe.as_ref() else { return };
        let h = if p.view.is_some() { p.input.read(cx).focus_handle().clone() } else { p.focus.clone() };
        window.focus(&h, cx);
    }

    /// Esc: the picture shown big closes, else back to the list, else the panel closes.
    fn pipe_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.pipe.as_mut() else { return };
        if p.zoom.take().is_some() {
            return cx.notify();
        }
        if p.view.is_some() {
            return self.pipe_view(None, window, cx);
        }
        self.toggle_pipeline(Some(false), window, cx);
    }

    fn pipe_current(&self) -> Option<&pm::Task> {
        let p = self.pipe.as_ref()?;
        let v = p.view.as_ref()?;
        p.tasks.iter().find(|t| &t.id == v)
    }

    /// The room can type into its task's Claude Code: started from a tab of this run (the rest is checked on send).
    fn pipe_can_send(&self, t: &pm::Task) -> bool {
        t.pane.as_deref().is_some_and(|x| !x.is_empty()) && t.mine_run.as_deref().is_some_and(|r| !r.is_empty() && r == self.run_id)
    }

    /// The box shows the room's draft, locked when it cannot send or its message is on its way.
    fn pipe_sync_box(&mut self, cx: &mut Context<Self>) {
        let task = self.pipe_current().map(|t| (t.id.clone(), self.pipe_can_send(t)));
        let Some(p) = self.pipe.as_mut() else { return };
        let Some((id, ok)) = task else { return };
        if p.input_task.as_deref() != Some(id.as_str()) {
            if let Some(old) = p.input_task.take() {
                let text = p.input.read(cx).text().to_string();
                p.drafts.entry(old).or_default().text = text;
            }
            let text = p.drafts.get(&id).map(|d| d.text.clone()).unwrap_or_default();
            p.input.update(cx, |a, cx| a.set_text(&text, cx));
            p.input_task = Some(id.clone());
        }
        let busy = p.sending.as_ref().is_some_and(|s| s.task == id);
        p.input.update(cx, |a, cx| {
            a.set_locked(!ok || busy, cx);
            a.set_placeholder(if ok { "메시지 보내기…" } else { "보낼 수 없는 방이에요" }, cx);
        });
        // The box's text was set without a change event (a room switch, a send): the send button follows it.
        p.has_text = !p.input.read(cx).text().trim().is_empty();
    }

    fn pipe_draft_changed(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.pipe.as_mut() else { return };
        if let Some(id) = p.input_task.clone() {
            let text = p.input.read(cx).text().to_string();
            p.drafts.entry(id).or_default().text = text;
        }
        // The panel draws again only when the send button comes or goes (not every keystroke).
        let has = !p.input.read(cx).text().trim().is_empty();
        if has != p.has_text {
            p.has_text = has;
            cx.notify();
        }
    }

    /// A picture for the room on screen: kept in data\pipeline-images (on a worker thread), its place in the draft
    /// held from now (pictures go in the order added, whichever is saved first).
    fn pipe_add_image(&mut self, work: impl FnOnce() -> Result<String, String> + Send + 'static, cx: &mut Context<Self>) {
        let Some(t) = self.pipe_current() else { return };
        if !self.pipe_can_send(t) {
            return;
        }
        let id = t.id.clone();
        let Some(p) = self.pipe.as_mut() else { return };
        if p.sending.as_ref().is_some_and(|s| s.task == id) {
            return;
        }
        let d = p.drafts.entry(id.clone()).or_default();
        if d.images.len() >= MAX_IMAGES {
            d.note = format!("사진은 한 번에 {MAX_IMAGES}장까지예요");
            return cx.notify();
        }
        p.req += 1;
        let req = p.req;
        d.images.push(Slot { req, name: None });
        p.img_req.insert(req, id);
        cx.spawn(async move |ws: WeakEntity<Workspace>, cx: &mut gpui::AsyncApp| {
            let r = cx.background_executor().spawn(async move { work() }).await;
            let _ = ws.update(cx, |ws, cx| ws.pipe_image_done(req, r, cx));
        })
        .detach();
        cx.notify();
    }

    fn pipe_paste_image(&mut self, image: gpui::Image, cx: &mut Context<Self>) {
        if image.bytes.len() > MAX_IMAGE_BYTES {
            return self.pipe_note("사진은 10MB까지예요", cx);
        }
        self.pipe_add_image(
            move || {
                // A screenshot on the clipboard comes as a bitmap: kept as PNG.
                let bytes = if nook::pipeline::image_kind(&image.bytes).is_some() {
                    image.bytes
                } else {
                    let img = image::load_from_memory(&image.bytes).map_err(|_| "사진을 읽지 못했어요".to_string())?;
                    let mut out = Vec::new();
                    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).map_err(|_| "사진을 읽지 못했어요".to_string())?;
                    out
                };
                nook::pipeline::save_image(&bytes)
            },
            cx,
        );
    }

    /// Files dropped on the panel: the pictures among them go into the room on screen.
    pub(super) fn pipe_drop(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        let pics = paths.iter().filter(|p| {
            let e = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            ["png", "jpg", "jpeg", "gif", "webp"].contains(&e.as_str())
        });
        for path in pics.cloned().collect::<Vec<_>>() {
            self.pipe_add_image(move || nook::pipeline::import_image(&path), cx);
        }
    }

    /// The 사진 button: a picture from the file picker, on a thread of its own (the dialog runs its own message loop).
    /// A test run opens no dialog.
    fn pipe_pick_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if crate::smoke::name().is_some() {
            return;
        }
        let owner = crate::hwnd_of(window).map_or(0, |h| h as isize);
        let (tx, rx) = futures::channel::oneshot::channel();
        std::thread::spawn(move || {
            let _ = tx.send(nook::dialog::pick_image_on_own_thread(owner, "사진"));
        });
        cx.spawn(async move |ws: WeakEntity<Workspace>, cx: &mut gpui::AsyncApp| {
            let Ok(Some(path)) = rx.await else { return };
            let _ = ws.update(cx, |ws, cx| ws.pipe_drop(&[path], cx));
        })
        .detach();
    }

    fn pipe_image_done(&mut self, req: u32, r: Result<String, String>, cx: &mut Context<Self>) {
        let Some(p) = self.pipe.as_mut() else { return };
        let Some(id) = p.img_req.remove(&req) else {
            // Taken out while it was saved: nothing waits for it.
            if let Ok(name) = r {
                discard(&name);
            }
            return;
        };
        let d = p.drafts.entry(id).or_default();
        match (r, d.images.iter_mut().find(|s| s.req == req)) {
            (Ok(name), Some(slot)) => {
                slot.name = Some(name);
                if d.note == "사진 올리는 중이에요" && d.images.iter().all(|s| s.name.is_some()) {
                    d.note.clear();
                }
            }
            (r, _) => {
                if let Ok(name) = &r {
                    discard(name);
                }
                d.images.retain(|s| s.req != req);
                d.note = r.err().unwrap_or_else(|| "사진을 못 올렸어요".into());
            }
        }
        cx.notify();
    }

    /// A waiting picture's ×: out of the draft, its file gone (it was never sent).
    pub fn pipe_unpick(&mut self, req: u32, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.pipe_current().map(|t| t.id.clone());
        let Some(p) = self.pipe.as_mut() else { return };
        let Some(id) = id else { return };
        if p.sending.as_ref().is_some_and(|s| s.task == id) {
            return;
        }
        let d = p.drafts.entry(id).or_default();
        if let Some(i) = d.images.iter().position(|s| s.req == req) {
            let slot = d.images.remove(i);
            p.img_req.remove(&req);
            if let Some(name) = slot.name {
                if let Some(Thumb::Ready(im)) = p.thumbs.remove(&name) {
                    let _ = window.drop_image(im);
                }
                discard(&name);
            }
        }
        cx.notify();
    }

    fn pipe_note(&mut self, text: &str, cx: &mut Context<Self>) {
        let id = self.pipe_current().map(|t| t.id.clone());
        if let (Some(p), Some(id)) = (self.pipe.as_mut(), id) {
            p.drafts.entry(id).or_default().note = text.to_string();
            cx.notify();
        }
    }

    /// Enter or 보내기 in a room: typed into its task's Claude Code, then logged as the user's line.
    pub fn pipe_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.pipe_current() else { return };
        if !self.pipe_can_send(t) || self.pipe.as_ref().is_none_or(|p| p.sending.is_some() || !p.open || p.zoom.is_some()) {
            return;
        }
        // The room's draft; the message goes with the room's latest task (a session's room holds several).
        let (id, task) = (t.id.clone(), t.task.clone());
        let p = self.pipe.as_mut().unwrap();
        let raw = p.input.read(cx).text().to_string();
        let d = p.drafts.entry(id.clone()).or_default();
        let text = raw.trim().to_string();
        if text.is_empty() && d.images.is_empty() {
            return;
        }
        if d.images.iter().any(|s| s.name.is_none()) {
            d.note = "사진 올리는 중이에요".into();
            return cx.notify();
        }
        let names: Vec<String> = d.images.iter().filter_map(|s| s.name.clone()).collect();
        d.note.clear();
        p.sending = Some(Sending { task: id.clone(), text: raw.clone(), names: names.clone() });
        let r = self.pipe_type_into_tab(&id, &task, &text, &names, window, cx);
        let Some(p) = self.pipe.as_mut() else { return };
        let Some(s) = p.sending.take() else { return };
        let d = p.drafts.entry(id).or_default();
        match r {
            Ok(()) => {
                // Only what was sent goes; anything added meanwhile stays.
                d.images.retain(|x| !x.name.as_ref().is_some_and(|n| s.names.contains(n)));
                d.note.clear();
                if p.input.read(cx).text() == s.text {
                    p.input.update(cx, |a, cx| a.set_text("", cx));
                    d.text.clear();
                }
            }
            Err(e) => {
                crate::log(&format!("pipeline send: {e}"));
                d.note = e;
            }
        }
        self.pipe_sync_box(cx);
        cx.notify();
    }

    /// mine's pipeline_send: the room's tab is checked (still this task's, its Claude Code still running in front),
    /// the message pasted, Enter 120 ms later, and the user's line appended to the log off the UI thread.
    fn pipe_type_into_tab(&mut self, room: &str, task: &str, text: &str, images: &[String], window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        if text.chars().count() > 8000 || images.len() > MAX_IMAGES {
            return Err("한 번에 글 8000자, 사진 6장까지예요".into());
        }
        let p = self.pipe.as_ref().ok_or("")?;
        let st = p.reader.target(task)?;
        if st.run != self.run_id {
            return Err("이 작업은 전에 켠 mine에서 시작했어요".into());
        }
        let path = nook::pipeline::events_path();
        match nook::pipeline::latest_start(&path, &st.run, &st.pane) {
            Err(_) => return Err("기록 파일을 못 읽어서 안 보냈어요".into()),
            Ok(Some(t)) if t != task => return Err("그 탭은 다른 작업으로 넘어갔어요".into()),
            Ok(_) => {}
        }
        let pane: PaneId = st.pane.parse().map_err(|_| "탭 번호가 이상해요".to_string())?;
        if p.enter_pending.contains(&pane) {
            return Err("방금 보낸 게 아직 들어가는 중이에요".into());
        }
        // Its Claude Code is being moved to another account (quitting, then resumed): typing now would stop that.
        if self.switch_moving(pane) {
            return Err("그 탭은 계정을 옮기는 중이에요".into());
        }
        let engine = self.panes.get(&pane).filter(|x| x.ended.is_none()).map(|x| Arc::clone(&x.engine)).ok_or("그 작업의 탭이 닫혔어요")?;
        let claude: u32 = st.claude.parse().map_err(|_| "이 작업을 시작한 Claude를 몰라요".to_string())?;
        // Test runs have no Claude Code: they name the program that stands in for it.
        let exe = if crate::smoke::name().is_some() { nook::paths::env("NOOK_SMOKE_CLAUDE_EXE").map(|s| s.to_string_lossy().into_owned()) } else { None }
            .unwrap_or_else(|| "claude.exe".into());
        let in_pane = engine.job().is_some_and(|j| j.pids().contains(&claude));
        if !in_pane || !nook::procmon::image_name(claude).is_some_and(|n| n.eq_ignore_ascii_case(&exe)) {
            return Err("이 작업을 하던 Claude가 그 탭에서 끝났어요".into());
        }
        // It must hold the tab's keyboard: the tab's own program, or started straight from the tab's shell.
        if claude != engine.pid() && nook::procmon::parent_pid(claude) != Some(engine.pid()) {
            return Err("그 탭의 Claude가 앞에서 돌고 있지 않아요".into());
        }
        let files = images.iter().map(|n| nook::pipeline::image_file(n).ok_or_else(|| "사진 파일이 없어요".to_string())).collect::<Result<Vec<_>, _>>()?;
        if !engine.write(&nook::pipeline::paste_payload(text, &files)) {
            return Err("그 탭에 못 보냈어요".into());
        }
        // Enter on its own, once Claude Code has taken the paste; no second message to that pane until it has.
        self.pipe.as_mut().ok_or("")?.enter_pending.insert(pane);
        let mut line = json!({
            "task_id": task,
            "repo": st.repo,
            "actor": "user",
            "kind": "say",
            "say": nook::pipeline::clean_text(text),
            "images": files.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>(),
        });
        // In its session's room even when the task's start has gone past what is read.
        if let Some(session) = room.strip_prefix("session:") {
            line["session"] = json!(session);
        }
        let wake = self.pipe.as_ref().and_then(|p| p.reader.waker());
        let (room_id, sent_text, sent_names) = (room.to_string(), text.to_string(), images.to_vec());
        cx.spawn_in(window, async move |ws: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
            cx.background_executor().timer(Duration::from_millis(120)).await;
            let entered = ws
                .update(cx, |ws, cx| {
                    if let Some(p) = ws.pipe.as_mut() {
                        p.enter_pending.remove(&pane);
                    }
                    // Still the same Claude Code in that tab: else the Enter would go to the shell under it (or
                    // nowhere, the tab closed).
                    let ok = ws.panes.get(&pane).filter(|x| x.ended.is_none()).is_some_and(|x| {
                        let here = x.engine.job().is_some_and(|j| j.pids().contains(&claude)) && nook::procmon::image_name(claude).is_some_and(|n| n.eq_ignore_ascii_case(&exe));
                        here && x.engine.write(b"\r")
                    });
                    if !ok {
                        ws.notice("이 작업을 하던 Claude가 그 탭에서 끝났어요", cx);
                        ws.pipe_restore(&room_id, &sent_text, &sent_names, cx);
                    }
                    ok
                })
                .unwrap_or(false);
            // Only what went in is logged: off the UI thread (the scripts' lock may be held a while), then the reader
            // looks at once.
            if !entered {
                return;
            }
            // Stamped as it is written (after the Enter), so it sorts with the lines around it.
            line["t"] = json!(nook::pipeline::local_now());
            let r = cx.background_executor().spawn(async move { nook::pipeline::append(&path, &line) }).await;
            if let Some(w) = wake {
                let _ = w.send(());
            }
            if let Err(e) = r {
                crate::log(&format!("pipeline log: {e}"));
                let _ = ws.update(cx, |ws, cx| ws.notice("Claude에는 보냈지만 단톡방 기록에는 못 남겼어요", cx));
            }
        })
        .detach();
        Ok(())
    }

    /// A message whose Enter did not go in: back in its room's box, unless something was written there since.
    fn pipe_restore(&mut self, task: &str, text: &str, names: &[String], cx: &mut Context<Self>) {
        let Some(p) = self.pipe.as_mut() else { return };
        let shown = p.input_task.as_deref() == Some(task);
        let box_empty = !shown || p.input.read(cx).text().trim().is_empty();
        let d = p.drafts.entry(task.to_string()).or_default();
        if box_empty && d.text.trim().is_empty() {
            d.text = text.to_string();
            if shown {
                p.input.update(cx, |a, cx| a.set_text(text, cx));
                p.has_text = !text.trim().is_empty();
            }
        }
        if d.images.is_empty() {
            for n in names {
                p.req += 1;
                d.images.push(Slot { req: p.req, name: Some(n.clone()) });
            }
        }
        cx.notify();
    }

    /// A picture in a room pressed: shown big (made at most 1600 px).
    pub fn pipe_zoom(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(p) = self.pipe.as_mut() else { return };
        p.zoom = Some((name.clone(), None));
        let Some(path) = nook::pipeline::image_file(&name) else { return };
        cx.spawn(async move |ws: WeakEntity<Workspace>, cx: &mut gpui::AsyncApp| {
            let img = cx.background_executor().spawn(async move { decode_thumb(path, 1600) }).await;
            let _ = ws.update(cx, |ws, cx| {
                if let Some(p) = ws.pipe.as_mut()
                    && let Some(z) = p.zoom.as_mut().filter(|z| z.0 == name)
                {
                    z.1 = img;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// A picture's small copy, made the first time it is drawn.
    fn pipe_thumb(&mut self, name: &str, cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {
        let p = self.pipe.as_mut()?;
        match p.thumbs.get(name) {
            Some(Thumb::Ready(i)) => return Some(i.clone()),
            Some(_) => return None,
            None => {}
        }
        p.thumbs.insert(name.to_string(), Thumb::Loading);
        let path = nook::pipeline::image_file(name)?;
        let name = name.to_string();
        cx.spawn(async move |ws: WeakEntity<Workspace>, cx: &mut gpui::AsyncApp| {
            let img = cx.background_executor().spawn(async move { decode_thumb(path, 440) }).await;
            let _ = ws.update(cx, |ws, cx| {
                // Still wanted (not taken out, the panel not closed or moved on meanwhile).
                if let Some(p) = ws.pipe.as_mut().filter(|p| p.open)
                    && matches!(p.thumbs.get(&name), Some(Thumb::Loading))
                {
                    // At the bottom before the picture grows its bubble: still at the bottom after.
                    let (o, m) = (p.scroll.offset().y, p.scroll.max_offset().y);
                    let follow = p.view.is_some() && (m + o).abs() < px(40.);
                    p.thumbs.insert(name, img.map_or(Thumb::Failed, Thumb::Ready));
                    if follow {
                        p.scroll.scroll_to_bottom();
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        None
    }

    /// The box has the keyboard.
    /// The room list has the keyboard (not a text box: shortcuts work there, but nothing should take it away).
    pub(super) fn pipe_list_focused(&self, window: &Window) -> bool {
        self.pipe.as_ref().is_some_and(|p| p.open && p.focus.is_focused(window))
    }

    pub(super) fn pipe_typing(&self, window: &Window, cx: &Context<Self>) -> bool {
        self.pipe.as_ref().is_some_and(|p| p.open && p.view.is_some() && p.input.read(cx).focus_handle().is_focused(window))
    }

    /// Tests: the panel as data.
    pub fn pipe_state(&self) -> PipeState {
        let Some(p) = self.pipe.as_ref() else {
            return PipeState {
                open: false,
                reading: false,
                view: None,
                rows: Vec::new(),
                typing_timer: false,
                sending: false,
                can_send: false,
                note: String::new(),
                draft_images: Vec::new(),
                talking: false,
                talk: talk::State::Off,
                asking: None,
                places: Vec::new(),
            };
        };
        let rows = p
            .tasks
            .iter()
            .zip(&p.rows)
            .map(|(t, r)| (t.id.clone(), p.title(t), pm::repo_name(&t.repo), t.state.label(), r.last.clone(), r.unread))
            .collect();
        let draft = p.view.as_ref().and_then(|v| p.drafts.get(v)).cloned().unwrap_or_default();
        PipeState {
            open: p.open,
            reading: p.reader.running(),
            view: p.view.clone(),
            rows,
            typing_timer: p.ticker.is_some(),
            sending: p.sending.is_some(),
            can_send: self.pipe_current().is_some_and(|t| self.pipe_can_send(t)),
            note: draft.note,
            draft_images: draft.images.iter().map(|s| s.name.clone()).collect(),
            talking: p.talk.is_some(),
            talk: p.talk_state.clone(),
            asking: p.asking.clone(),
            places: p.tasks.iter().map(|t| self.pipe_pane(t).map(|id| (self.pane_place(id), self.focused() == Some(id)))).collect(),
        }
    }

    /// Tests: the room's messages as laid out.
    pub fn pipe_room(&self) -> Vec<pm::Msg> {
        self.pipe.as_ref().and_then(|p| p.room.as_ref()).map(|r| r.2.to_vec()).unwrap_or_default()
    }

    /// Tests: a file's words as loaded, and whether a bold piece is among them (None while it is not loaded).
    pub fn pipe_file_text(&self, path: &str) -> Option<(String, bool)> {
        match self.pipe.as_ref()?.files.get(path)? {
            FileState::Ready { doc, .. } => {
                let bold = doc.blocks.iter().any(|b| format!("{b:?}").contains("Bold"));
                Some((doc.plain(), bold))
            }
            _ => None,
        }
    }

    /// Tests: what the room's box holds.
    pub fn pipe_draft(&mut self, text: &str, cx: &mut Context<Self>) {
        if let Some(p) = self.pipe.as_ref() {
            p.input.update(cx, |a, cx| a.set_text(text, cx));
        }
        self.pipe_draft_changed(cx);
    }

    pub fn pipe_box_text(&self, cx: &gpui::App) -> String {
        self.pipe.as_ref().map(|p| p.input.read(cx).text().to_string()).unwrap_or_default()
    }

    /// Tests: a picture as if pasted from the clipboard.
    pub fn pipe_paste_test_image(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        self.pipe_paste_image(gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes), cx);
    }

    pub(super) fn render_pipeline(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.pipe_open() {
            return None;
        }
        let p_ = c();
        let w = self.right_width(f32::from(window.viewport_size().width));
        let me = cx.entity().downgrade();
        let mono = self.mono_family();
        let current = self.pipe_current().cloned();
        let can = current.as_ref().is_some_and(|t| self.pipe_can_send(t));
        let icon_btn = |id: &'static str, glyph: &'static str| {
            div()
                .id(id)
                .flex_none()
                .size(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .text_size(px(14.))
                .text_color(rgb(p_.fg2))
                .hover(|s| s.bg(p_.ink(0.08)).text_color(rgb(p_.fg)))
                .child(glyph)
        };
        let pane = current.as_ref().and_then(|t| self.pipe_pane(t));
        let here = pane.is_some() && pane == self.focused();
        let named = current.as_ref().and_then(|t| Some(self.pipe.as_ref()?.title(t))).unwrap_or_default();
        let place = pane.map(|id| self.pane_place(id)).unwrap_or_default();
        let title: AnyElement = match &current {
            Some(t) => div()
                .flex()
                .items_center()
                .gap(px(4.))
                .min_w_0()
                .child(icon_btn("pipe-back", "‹").tooltip(super::hint("목록")).on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.pipe_view(None, window, cx))))
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(div().truncate().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(if named.is_empty() { pm::repo_name(&t.repo) } else { named }))
                        .when(!place.is_empty(), |d| d.child(div().truncate().text_size(px(11.)).text_color(rgb(p_.muted)).child(place))),
                )
                .into_any_element(),
            None => div().pl(px(2.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child("파이프라인").into_any_element(),
        };
        let head = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .pt(px(8.))
            .pb(px(6.))
            .pl(px(10.))
            .pr(px(8.))
            .child(title)
            .child(div().flex_1())
            .when(here, |d| d.child(here_mark()))
            .when_some(pane.filter(|_| !here), |d, id| {
                d.child(
                    div()
                        .id("pipe-go")
                        .flex_none()
                        .px(px(9.))
                        .rounded_full()
                        .text_size(px(11.5))
                        .line_height(px(22.))
                        .text_color(rgb(p_.fg2))
                        .bg(p_.ink(0.06))
                        .hover(|s| s.bg(p_.ink(0.12)).text_color(rgb(p_.fg)))
                        .tooltip(super::hint("이 방의 칸으로 가기"))
                        .child("칸으로")
                        .on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| ws.go_to_pane(id, window, cx))),
                )
            })
            .child(icon_btn("pipe-close", "✕").tooltip(super::hint("닫기")).on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.toggle_pipeline(Some(false), window, cx))));
        let body = match current.as_ref() {
            Some(t) => self.render_room(t, &mono, me.clone(), cx),
            None => self.render_rooms(cx),
        };
        let p = self.pipe.as_ref()?;
        let (scroll, panel_focus) = (p.scroll.clone(), p.focus.clone());
        let list = div().id("pipe-list").flex_1().min_h_0().overflow_y_scroll().track_scroll(&scroll).px(px(10.)).pb(px(8.)).child(body);
        let composer = current.as_ref().map(|t| self.render_pipe_box(t, can, cx));
        let zoom = self.pipe.as_ref()?.zoom.as_ref().map(|(_, im)| {
            div()
                .id("pipe-zoom")
                .occlude()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(p_.scrim())
                .children(im.clone().map(|i| img(ImageSource::Render(i)).max_w(gpui::relative(0.94)).max_h(gpui::relative(0.94)).rounded(px(12.))))
                .on_click(cx.listener(|ws, _: &ClickEvent, _w, cx| {
                    if let Some(p) = ws.pipe.as_mut() {
                        p.zoom = None;
                    }
                    cx.notify();
                }))
        });
        let panel = div()
            .id("pipeline")
            .relative()
            .flex_none()
            .w(px(w))
            .mr(px(8.))
            .mb(px(8.))
            .flex()
            .flex_col()
            .min_h_0()
            .rounded(px(14.))
            .overflow_hidden()
            .text_color(rgb(p_.fg))
            .track_focus(&panel_focus)
            // The list has the keyboard: Esc goes back (a room's box answers its own Esc).
            .on_key_down(cx.listener(|ws, ev: &gpui::KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" && ws.pipe.as_ref().is_some_and(|p| p.focus.is_focused(window)) {
                    cx.stop_propagation();
                    ws.pipe_escape(window, cx);
                }
            }))
            // A press inside goes no further (the pane under it must not take the keyboard), and no automatic focus
            // either: a left click gives the keyboard to the room's box or the list, another button leaves it be.
            .on_any_mouse_down(cx.listener(|ws, ev: &gpui::MouseDownEvent, window, cx| {
                if ev.button == MouseButton::Left {
                    ws.pipe_focus(window, cx);
                }
                cx.stop_propagation();
            }))
            .child(head)
            .child(list)
            .children(composer)
            .children(zoom);
        Some(super::chat::panel_look(panel).into_any_element())
    }

    fn render_rooms(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p_ = c();
        let Some(p) = self.pipe.as_ref() else { return div().into_any_element() };
        let center = |el: gpui::Div| el.size_full().flex().flex_col().items_center().justify_center().gap(px(6.)).text_color(rgb(p_.muted)).text_size(px(12.5));
        if !p.loaded {
            return center(div()).child("읽는 중…").into_any_element();
        }
        let talk = self.render_talk(cx);
        if p.missing || p.tasks.is_empty() {
            return match talk {
                Some(card) => div().pt(px(24.)).child(card).into_any_element(),
                None => center(div()).pt(px(40.)).child("아직 대화가 없습니다").into_any_element(),
            };
        }
        let today = pm::today();
        let ready = matches!(p.talk_state, talk::State::Ready(_));
        let now = pm::now_ms();
        let mut col = div().flex().flex_col().pt(px(2.));
        // With rooms to show, only what the user can do something about stands above them.
        if !ready && p.talk.is_some() {
            col = col.children(talk.map(|card| div().pb(px(8.)).child(card)));
        }
        // The rooms of the sessions in the panes first, each with its pane's place; those that ended below, quieter.
        let focused = self.focused();
        let mut rooms: Vec<_> = p.tasks.iter().zip(&p.rows).map(|(t, r)| (t, r, self.pipe_pane(t))).collect();
        rooms.sort_by_key(|x| x.2.is_none());
        let both = rooms.first().is_some_and(|x| x.2.is_some()) && rooms.last().is_some_and(|x| x.2.is_none());
        let heading = |s: &'static str| div().px(px(8.)).pt(px(8.)).pb(px(2.)).text_size(px(11.)).text_color(rgb(p_.muted)).child(s);
        for (i, &(t, r, pane)) in rooms.iter().enumerate() {
            if both && (i == 0 || pane.is_none() && rooms[i - 1].2.is_some()) {
                col = col.child(heading(if i == 0 { "켜진 방" } else { "지난 방" }));
            }
            let here = pane.is_some() && pane == focused;
            let place = pane.map(|id| self.pane_place(id)).unwrap_or_default();
            let title = p.title(t);
            // Whoever is at a step is shown typing before the one who tells of it.
            let asked = p.asked(t) && !p.row_cache.get(&t.id).is_some_and(|c| c.1.0.iter().any(|b| pm::fresh(b, now)));
            let (who, last) = if asked { ("claude", "Claude 입력 중…".to_string()) } else { (r.who, r.last.clone()) };
            let unread = r.unread;
            let (bg, fg) = match t.state {
                pm::State::Run => (Some(rgb(p_.accent_soft).into()), p_.fg),
                pm::State::Ask | pm::State::Fix => (Some(gpui::Hsla::from(rgb(p_.warn)).opacity(0.22)), p_.fg),
                pm::State::Done => (Some(gpui::Hsla::from(rgb(p_.ok)).opacity(0.22)), p_.fg),
                pm::State::Error => (Some(gpui::Hsla::from(rgb(p_.err)).opacity(0.22)), p_.fg),
            };
            let id = t.id.clone();
            col = col.child(
                div()
                    .id(SharedString::from(format!("pipe-task-{}", t.id)))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(8.))
                    .py(px(7.))
                    .rounded(px(10.))
                    .when(here, |d| d.bg(p_.ink(0.05)))
                    .when(both && pane.is_none() && !unread, |d| d.opacity(0.6))
                    .hover(|s| s.bg(rgb(p_.high)))
                    .child(avatar(who, 32.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .min_w_0()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(13.))
                                            .when(unread, |d| d.font_weight(FontWeight::SEMIBOLD))
                                            .child(if title.is_empty() { "(제목 없음)".to_string() } else { title }),
                                    )
                                    // Its pane's place; the folder for one that has none.
                                    .child(div().flex_shrink(1.).min_w_0().max_w(gpui::relative(0.4)).truncate().text_size(px(11.)).text_color(rgb(p_.muted)).child(if pane.is_some() { place } else { pm::repo_name(&t.repo) }))
                                    .when(here, |d| d.child(here_mark()))
                                    .child(div().flex_1())
                                    .child(div().flex_none().text_size(px(11.)).text_color(rgb(p_.muted)).child(pm::fmt_time(&t.last, today))),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .min_w_0()
                                    .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(rgb(if unread { p_.fg2 } else { p_.muted })).child(last))
                                    .child(
                                        div()
                                            .flex_none()
                                            .px(px(7.))
                                            .rounded_full()
                                            .text_size(px(11.))
                                            .line_height(px(18.))
                                            .text_color(rgb(fg))
                                            .when_some(bg, |d, b| d.bg(b))
                                            .child(t.state.label()),
                                    )
                                    .when(unread, |d| d.child(div().flex_none().size(px(7.)).rounded_full().bg(rgb(p_.accent)))),
                            ),
                    )
                    .on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| ws.pipe_view(Some(id.clone()), window, cx))),
            );
        }
        col.into_any_element()
    }

    fn render_room(&mut self, t: &pm::Task, mono: &SharedString, me: WeakEntity<Workspace>, cx: &mut Context<Self>) -> AnyElement {
        let p_ = c();
        let msgs = self.pipe.as_ref().and_then(|p| p.room.as_ref()).map(|r| Rc::clone(&r.2)).unwrap_or_default();
        let typing = self.pipe.as_ref().map(|p| p.room_typing.clone()).unwrap_or_default();
        let now = pm::now_ms();
        let mut col = div().flex().flex_col().pb(px(4.));
        if pm::talks(t) {
            col = col.child(div().pt(px(6.)).px(px(16.)).text_center().text_size(px(11.)).text_color(rgb(p_.muted)).child("AI들의 말은 OpenCode가 실제로 한 일을 보고 대신 지어요"));
        }
        if msgs.is_empty() {
            col = col.child(div().pt(px(20.)).flex().justify_center().text_size(px(12.)).text_color(rgb(p_.muted)).child("단계가 없습니다"));
        }
        let on_link: OnLink = {
            let me = me.clone();
            Rc::new(move |uri: &str, _w, cx| {
                if let Some(ws) = me.upgrade() {
                    ws.update(cx, |ws, cx| ws.open_link(uri, cx));
                }
            })
        };
        for (i, m) in msgs.iter().enumerate() {
            if !m.stamp.is_empty() {
                col = col.child(div().mt(px(16.)).mb(px(4.)).flex().justify_center().text_size(px(11.)).text_color(rgb(p_.muted)).child(m.stamp.clone()));
            }
            if m.note {
                col = col.child(
                    div()
                        .mt(px(12.))
                        .mb(px(2.))
                        .mx_auto()
                        .max_w(gpui::relative(0.88))
                        .flex()
                        .flex_col()
                        .items_center()
                        .text_size(px(11.5))
                        .text_color(rgb(p_.muted))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .justify_center()
                                .gap(px(4.))
                                .child(div().font_weight(FontWeight::SEMIBOLD).text_color(rgb(p_.fg2)).child(m.name))
                                .child(m.text.join(" · ")),
                        )
                        .when(!m.meta.is_empty(), |d| d.child(div().text_size(px(10.5)).child(m.meta.clone())))
                        .when(!m.sub.is_empty(), |d| d.child(div().text_size(px(10.5)).child(m.sub.clone()))),
                );
                continue;
            }
            col = col.child(self.render_msg(i, m, mono, &on_link, cx));
        }
        let asked = typing.is_empty() && self.pipe.as_ref().is_some_and(|p| p.asked(t));
        let busy = typing.iter().map(|b| (b.who, b.name, format!("입력 중 · {}", pm::fmt_wait(b.since, now))));
        for (k, (who, name, doing)) in busy.chain(asked.then(|| ("claude", "Claude", "입력 중…".to_string()))).enumerate() {
            col = col.child(
                div()
                    .id(("pipe-typing", k))
                    .mt(px(10.))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .gap(px(8.))
                            .child(avatar(who, 28.))
                            .child(
                                div()
                                    .px(px(14.))
                                    .py(px(11.))
                                    .rounded(px(18.))
                                    .bg(rgb(p_.high))
                                    .flex()
                                    .gap(px(4.))
                                    .children((0..3).map(|_| div().size(px(6.)).rounded_full().bg(gpui::Hsla::from(rgb(p_.fg)).opacity(0.45)))),
                            ),
                    )
                    .child(
                        div()
                            .ml(px(48.))
                            .mt(px(3.))
                            .flex()
                            .gap(px(4.))
                            .text_size(px(10.5))
                            .text_color(rgb(p_.muted))
                            .child(div().font_weight(FontWeight::SEMIBOLD).text_color(rgb(p_.fg2)).child(name))
                            .child(doing),
                    ),
            );
        }
        col.into_any_element()
    }

    fn render_msg(&mut self, i: usize, m: &pm::Msg, mono: &SharedString, on_link: &OnLink, cx: &mut Context<Self>) -> AnyElement {
        let p_ = c();
        let me = m.own;
        let head = !me && matches!(m.pos, pm::Pos::First | pm::Pos::Single);
        let pic = !me && matches!(m.pos, pm::Pos::Last | pm::Pos::Single);
        let first = matches!(m.pos, pm::Pos::First | pm::Pos::Single);
        let (r_big, r_small) = (px(18.), px(5.));
        let mut bubble = div().id(("pipe-msg", i)).min_w_0().px(px(12.)).py(px(7.)).rounded(r_big).text_size(px(13.5)).line_height(px(13.5 * 1.45));
        bubble = if me {
            let soft = gpui::Hsla::from(rgb(c().tertiary));
            bubble.bg(gpui::linear_gradient(135., gpui::linear_color_stop(rgb(p_.accent), 0.), gpui::linear_color_stop(soft.blend(gpui::Hsla::from(rgb(p_.accent)).opacity(0.55)), 1.))).text_color(rgb(p_.on_accent))
        } else {
            bubble.bg(rgb(p_.high))
        };
        bubble = match (me, m.pos) {
            (false, pm::Pos::First) => bubble.rounded_bl(r_small),
            (false, pm::Pos::Mid) => bubble.rounded_tl(r_small).rounded_bl(r_small),
            (false, pm::Pos::Last) => bubble.rounded_tl(r_small),
            (true, pm::Pos::First) => bubble.rounded_br(r_small),
            (true, pm::Pos::Mid) => bubble.rounded_tr(r_small).rounded_br(r_small),
            (true, pm::Pos::Last) => bubble.rounded_tr(r_small),
            _ => bubble,
        };
        let only_images = m.text.is_empty() && m.to.is_none() && m.files.is_empty() && !m.images.is_empty();
        if only_images {
            bubble = bubble.p_0().bg(gpui::transparent_black());
        }
        if !m.text.is_empty() || m.to.is_some() {
            let mut t = div().flex().flex_wrap().items_baseline().gap(px(4.));
            if let Some(to) = m.to {
                t = t.child(
                    div()
                        .px(px(3.))
                        .rounded(px(4.))
                        .bg(gpui::Hsla::from(rgb(p_.accent)).opacity(0.18))
                        .text_color(rgb(p_.accent))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("@{}", pm::name_of(to))),
                );
            }
            bubble = bubble.child(t.child(div().min_w_0().child(m.text.join("\n"))));
        }
        for name in &m.images {
            let thumb = self.pipe_thumb(name, cx);
            let n = name.clone();
            bubble = bubble.child(
                div()
                    .id(SharedString::from(format!("pipe-img-{i}-{name}")))
                    .my(px(2.))
                    .rounded(px(12.))
                    .overflow_hidden()
                    .max_w(px(220.))
                    .max_h(px(260.))
                    .cursor_pointer()
                    .child(match thumb {
                        Some(im) => img(ImageSource::Render(im)).max_w(px(220.)).max_h(px(260.)).into_any_element(),
                        None => div().size(px(56.)).bg(rgb(p_.highest)).into_any_element(),
                    })
                    .on_click(cx.listener(move |ws, _: &ClickEvent, _w, cx| ws.pipe_zoom(n.clone(), cx))),
            );
        }
        for (k, f) in m.files.iter().enumerate() {
            bubble = bubble.child(self.render_file(i, k, f, me, mono, on_link, cx));
        }
        let tag = (!m.tag.is_empty()).then(|| div().px(px(5.)).rounded(px(4.)).bg(rgb(p_.high)).text_color(rgb(p_.fg2)).text_size(px(10.)).line_height(px(15.)).child(m.tag));
        let meta = [m.meta.clone(), if !head && !m.tag.is_empty() { m.tag.to_string() } else { String::new() }].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · ");
        let mut el = div().flex().flex_col().mt(px(if first { 10. } else { 2. })).min_w_0().when(me, |d| d.items_end()).when(!me, |d| d.items_start());
        if let Some(r) = &m.reply {
            el = el.child(
                div()
                    .ml(px(48.))
                    .mb(px(2.))
                    .max_w(gpui::relative(0.78))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().text_size(px(11.)).text_color(rgb(p_.muted)).child(format!("{}에게 답장", r.name)))
                    .child(
                        div()
                            .px(px(11.))
                            .py(px(5.))
                            .rounded(px(14.))
                            .border_1()
                            .border_color(rgb(p_.line_card))
                            .text_size(px(12.))
                            .line_height(px(12. * 1.4))
                            .text_color(rgb(p_.muted))
                            .max_h(px(12. * 1.4 * 2. + 10.))
                            .overflow_hidden()
                            .child(r.text.clone()),
                    ),
            );
        }
        if head {
            el = el.child(div().ml(px(48.)).mb(px(3.)).flex().items_center().gap(px(5.)).text_size(px(11.5)).text_color(rgb(p_.muted)).child(m.name).children(tag));
        }
        let row = div()
            .flex()
            .items_end()
            .gap(px(8.))
            .min_w_0()
            .max_w(gpui::relative(if me { 0.82 } else { 0.86 }))
            .when(!me, |d| d.child(div().flex_none().size(px(28.)).when(pic, |d| d.child(avatar(m.who, 28.)))))
            .child(bubble);
        el = el.child(row);
        if !meta.is_empty() {
            el = el.child(div().mt(px(3.)).when(me, |d| d.mr(px(4.))).when(!me, |d| d.ml(px(48.))).text_size(px(10.5)).text_color(rgb(p_.muted)).child(meta));
        }
        if !m.sub.is_empty() {
            el = el.child(div().mt(px(3.)).ml(px(48.)).text_size(px(11.)).text_color(rgb(p_.muted)).child(m.sub.clone()));
        }
        el.into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_file(&mut self, i: usize, k: usize, f: &pm::FileRef, me: bool, mono: &SharedString, on_link: &OnLink, cx: &mut Context<Self>) -> AnyElement {
        let p_ = c();
        let Some(p) = self.pipe.as_ref() else { return div().into_any_element() };
        let open = p.open_files.contains(&f.path);
        let path = f.path.clone();
        let summary = div()
            .id(("pipe-file", i * 8 + k))
            .mt(px(4.))
            .text_size(px(12.))
            .text_color(if me { rgb(p_.on_accent) } else { rgb(p_.accent) })
            .cursor_pointer()
            .child(format!("{} {}", if open { "▾" } else { "▸" }, f.label))
            .on_click(cx.listener(move |ws, _: &ClickEvent, _w, cx| ws.pipe_toggle_file(&path, cx)));
        let mut el = div().flex().flex_col().child(summary);
        if open {
            let body: AnyElement = match p.files.get(&f.path) {
                None | Some(FileState::Loading) => div().child("읽는 중…").into_any_element(),
                Some(FileState::Failed(e)) => div().child(e.clone()).into_any_element(),
                Some(FileState::Ready { doc, truncated, list }) => {
                    let tail = truncated.then(|| div().pt(px(6.)).text_size(px(12.)).text_color(rgb(p_.muted)).child("256 KB까지만 보입니다"));
                    match list {
                        // A long one: only the blocks in view are laid out.
                        Some(state) => {
                            let doc = doc.clone();
                            let (mono, on_link) = (mono.clone(), on_link.clone());
                            div()
                                .flex()
                                .flex_col()
                                .child(
                                    gpui::list(state.clone(), move |b, _w, _cx| {
                                        let one = Doc { blocks: doc.blocks.get(b).cloned().into_iter().collect() };
                                        div().pb(px(6.)).child(crate::markdown::render(&one, &format!("pipe-doc-{b}"), &mono, &on_link)).into_any_element()
                                    })
                                    .h(px(420.)),
                                )
                                .children(tail)
                                .into_any_element()
                        }
                        None => div()
                            .id(("pipe-doc", i * 8 + k))
                            .max_h(px(420.))
                            .overflow_y_scroll()
                            .child(crate::markdown::render(doc, &format!("pipe-md-{i}-{k}"), mono, on_link))
                            .children(tail)
                            .into_any_element(),
                    }
                }
            };
            el = el.child(div().mt(px(6.)).text_size(px(12.5)).text_color(rgb(p_.fg)).child(body));
        }
        el.into_any_element()
    }

    fn render_pipe_box(&mut self, t: &pm::Task, can: bool, cx: &mut Context<Self>) -> AnyElement {
        let p_ = c();
        let Some(p) = self.pipe.as_ref() else { return div().into_any_element() };
        let d = p.drafts.get(&t.id).cloned().unwrap_or_default();
        let busy = p.sending.as_ref().is_some_and(|s| s.task == t.id);
        let input = p.input.clone();
        let has = can && !busy && (!input.read(cx).text().trim().is_empty() || !d.images.is_empty());
        let mut thumbs = div().flex().flex_wrap().gap(px(6.)).px(px(4.)).when(!d.images.is_empty(), |x| x.pb(px(6.)));
        for s in &d.images {
            let req = s.req;
            let im = s.name.as_ref().and_then(|n| self.pipe_thumb(n, cx));
            thumbs = thumbs.child(
                div()
                    .relative()
                    .size(px(56.))
                    .rounded(px(10.))
                    .overflow_hidden()
                    .bg(rgb(p_.high))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(10.))
                    .text_color(rgb(p_.muted))
                    .child(match (&s.name, im) {
                        (Some(_), Some(im)) => img(ImageSource::Render(im)).size_full().object_fit(gpui::ObjectFit::Cover).into_any_element(),
                        (None, _) => div().child("올리는 중").into_any_element(),
                        _ => div().into_any_element(),
                    })
                    .when(s.name.is_some(), |x| {
                        x.child(
                            div()
                                .id(("pipe-unpick", req as usize))
                                .absolute()
                                .top(px(2.))
                                .right(px(2.))
                                .size(px(18.))
                                .rounded_full()
                                .bg(p_.scrim())
                                .text_color(gpui::white())
                                .text_size(px(12.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child("×")
                                .on_click(cx.listener(move |ws, _: &ClickEvent, _w, cx| ws.pipe_unpick(req, _w, cx))),
                        )
                    }),
            );
        }
        let note = if !d.note.is_empty() { Some((d.note.clone(), p_.err)) } else if !can { Some((why_not(t), p_.muted)) } else { None };
        let bar = div()
            .flex()
            .items_end()
            .gap(px(4.))
            .pl(px(4.))
            .pr(px(6.))
            .py(px(3.))
            .border_1()
            .border_color(rgb(p_.line_card))
            .rounded(px(22.))
            .bg(rgb(p_.field))
            .when(!can, |x| x.opacity(0.6))
            .child(
                div()
                    .id("pipe-pick")
                    .tooltip(super::hint("사진"))
                    .flex_none()
                    .size(px(32.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .text_color(rgb(p_.fg2))
                    .when(can && !busy, |x| x.hover(|s| s.bg(p_.ink(0.08))).on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.pipe_pick_image(window, cx))))
                    .child(crate::assets::photo_mark(18., p_.fg2)),
            )
            .child(div().flex_1().min_w_0().py(px(6.)).px(px(2.)).text_size(px(13.5)).line_height(px(20.)).child(input))
            .child(
                div()
                    .id("pipe-send")
                    .flex_none()
                    .px(px(8.))
                    .py(px(6.))
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(p_.accent))
                    .when(!has, |x| x.opacity(0.))
                    .child("보내기")
                    .on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.pipe_send(window, cx))),
            );
        div()
            .flex_none()
            .px(px(10.))
            .pt(px(6.))
            .pb(px(10.))
            .child(thumbs)
            .child(bar)
            .children(note.map(|(t, col)| div().px(px(8.)).pt(px(4.)).text_size(px(11.)).text_color(rgb(col)).child(t)))
            .into_any_element()
    }
}

// ---- the talk ---------------------------------------------------------------------------------------------------

impl Workspace {
    /// The talk runs while the panel is open and the settings let it: started, stopped, or started again with another
    /// model. A test run has one only when it names a stand-in for OpenCode.
    pub(super) fn pipe_talk_sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let o = &self.config.orchestration;
        let want = self.pipe_open() && o.progress_chat && (crate::smoke::name().is_none() || nook::paths::env("NOOK_SMOKE_TALK").is_some());
        let (model, run) = (o.chat_model.clone(), self.run_id.clone());
        let Some(p) = self.pipe.as_mut() else { return };
        if p.talk.as_ref().map(|t| t.model.as_str()) == want.then_some(model.as_str()) {
            return;
        }
        p.talk = None;
        p.talk_tasks.clear();
        p.asking = None;
        p.talk_state = talk::State::Off;
        if want {
            let (tx, mut rx) = futures::channel::mpsc::unbounded::<talk::Heard>();
            p.talk_state = talk::State::Checking;
            p.talk = Some(Talk::start(model, run, move |s| tx.unbounded_send(s).is_ok()));
            let hear = cx.spawn_in(window, async move |ws: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
                while let Some(h) = rx.next().await {
                    let heard = ws.update(cx, |ws, cx| {
                        if let Some(p) = ws.pipe.as_mut() {
                            match h {
                                talk::Heard::State(s) => p.talk_state = s,
                                talk::Heard::Asking(who) => {
                                    // Only its own room moves with it.
                                    let mine = |s: &Option<String>| s.is_some() && p.view.as_deref().and_then(|v| v.strip_prefix("session:")) == s.as_deref();
                                    let follow = p.at_end() && (mine(&who) || mine(&p.asking));
                                    p.asking = who;
                                    if follow {
                                        p.scroll.scroll_to_bottom();
                                    }
                                }
                            }
                        }
                        cx.notify();
                    });
                    if heard.is_err() {
                        break;
                    }
                }
            });
            p.talk_tasks = vec![hear];
        }
        cx.notify();
    }

    /// Which Claude Code sessions run in the panes now, and what their users call them: for the rooms, and for the talk.
    /// False: the panel is closed.
    fn pipe_feed(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.pipe_open() {
            return false;
        }
        let (mut live, mut names) = self.pipe.as_ref().map(|p| (p.live.clone(), p.names.clone())).unwrap_or_default();
        let mut ids: Vec<PaneId> = self.panes.iter().filter(|(_, p)| p.ended.is_none() && p.face() == Kind::Claude).map(|(id, _)| *id).collect();
        ids.sort_unstable();
        let was = std::mem::take(&mut live);
        let mut found: Vec<Live> = Vec::new();
        for id in ids {
            self.claude_note(id);
            let Some((dir, pid, at)) = self.panes.get(&id).and_then(|p| p.note.clone()) else { continue };
            let Some(s) = super::switch::read_note(&dir, pid, at) else {
                // Caught mid-write: as it was, till the next time.
                live.extend(was.iter().find(|(_, p)| **p == id).map(|(s, p)| (s.clone(), *p)));
                continue;
            };
            // One session resumed in two panes has one room.
            if found.iter().any(|l| l.session == s.id) {
                continue;
            }
            let name = s.name.as_deref().map(|n| crate::talk_model::plain(n, 60)).unwrap_or_default();
            if name.is_empty() {
                names.remove(&s.id);
            } else {
                names.insert(s.id.clone(), name.clone());
            }
            live.insert(s.id.clone(), id);
            found.push(Live { folder: super::switch::project_key(&s.cwd), session: s.id, dir: s.dir, pane: id.to_string(), pid: s.pid, cwd: s.cwd, name });
        }
        if let Some(p) = self.pipe.as_mut()
            && (&p.live, &p.names) != (&live, &names)
        {
            (p.live, p.names) = (live, names);
            cx.notify();
        }
        if let Some(t) = self.pipe.as_ref().and_then(|p| p.talk.as_ref()) {
            t.live(found);
        }
        true
    }

    /// Looks for OpenCode again.
    pub fn pipe_talk_again(&mut self, cx: &mut Context<Self>) {
        if let Some(t) = self.pipe.as_ref().and_then(|p| p.talk.as_ref()) {
            t.retry();
        }
        cx.notify();
    }

    pub fn pipe_talk_switch(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.save_settings_values("orchestration", &[("progress_chat", Value::from(on))], window, cx);
    }

    /// Why the three do not talk and what to do about it, or that they are ready. None: nothing to say (a test run).
    fn render_talk(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use talk::State as S;
        const INSTALL: (&str, &str) = ("설치", "winget install Anomaly.OpenCode");
        const LOGIN: (&str, &str) = ("로그인", "opencode auth login");
        #[derive(PartialEq)]
        enum Do {
            On,
            Again,
            Settings,
            Off,
        }
        let p_ = c();
        let p = self.pipe.as_ref()?;
        let off = !self.config.orchestration.progress_chat;
        if !off && p.talk.is_none() {
            return None;
        }
        let who = "Claude가 일하는 동안 Claude·ChatGPT·Gemini가 그 일을 두고 여기서 이야기해요.";
        let paste = "PowerShell 탭에 붙여 넣고, 끝나면 다시 확인을 누르세요.";
        let (title, body, steps, does): (&str, String, Vec<(&'static str, &'static str)>, Vec<(&'static str, Do)>) = match &p.talk_state {
            _ if off => ("AI들의 대화를 꺼 뒀어요", format!("켜면 {who}"), vec![], vec![("켜기", Do::On)]),
            S::Off | S::Checking => ("OpenCode가 연결돼 있는지 보는 중이에요…", String::new(), vec![], vec![]),
            S::NoCli => ("OpenCode를 연결하면 AI들이 이야기해요", format!("{who} 이 PC에서는 OpenCode를 아직 못 찾았어요. {paste}"), vec![INSTALL, LOGIN], vec![("다시 확인", Do::Again), ("안 쓸래요", Do::Off)]),
            S::NoLogin => ("OpenCode에 로그인하면 AI들이 이야기해요", format!("{who} {paste}"), vec![LOGIN], vec![("다시 확인", Do::Again), ("안 쓸래요", Do::Off)]),
            S::NoModel => (
                "대사를 쓸 모델을 정해 주세요",
                "연결된 모델 가운데 요금 걱정 없이 고를 만한 것이 없었어요. 아래 명령에 나온 이름 하나를 설정의 \"대사 모델\"에 적으면 돼요.".into(),
                vec![("모델 보기", "opencode models")],
                vec![("설정 열기", Do::Settings), ("다시 확인", Do::Again), ("안 쓸래요", Do::Off)],
            ),
            S::Ready(_) => (
                "대화방이 준비됐어요",
                "Claude 탭에서 일을 시키면 Claude·ChatGPT·Gemini가 여기서 이야기해요. 부탁한 말과 Claude가 한 말의 앞부분, 고친 파일 이름이 OpenCode로 가요. 코드는 보내지 않고, 비밀번호처럼 보이는 것은 가려요.".into(),
                vec![],
                vec![],
            ),
            S::Resting => ("OpenCode가 답을 안 해서 잠깐 쉬고 있어요", "5분 뒤에 알아서 다시 해 봐요. 앞의 대화는 그대로 있어요.".into(), vec![], vec![("지금 다시", Do::Again)]),
            S::Unsafe => (
                "안전을 위해 대화를 멈췄어요",
                "대사만 써야 할 OpenCode가 파일이나 명령을 다루려고 했어요. 그 답은 버렸어요. OpenCode를 새 판으로 올리고 mine을 다시 켜 보세요.".into(),
                vec![],
                vec![],
            ),
        };
        let btn = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .flex_none()
                .h(px(28.))
                .px(px(12.))
                .flex()
                .items_center()
                .rounded_full()
                .bg(rgb(p_.highest))
                .text_size(px(12.))
                .text_color(rgb(p_.fg))
                .whitespace_nowrap()
                .cursor_pointer()
                .hover(|s| s.bg(p_.ink(0.16)))
                .child(label)
        };
        let mut card = div()
            .id("pipe-talk")
            .w_full()
            .min_w_0()
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .rounded(px(14.))
            .bg(rgb(p_.high))
            .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(p_.fg)).child(title));
        if !body.is_empty() {
            card = card.child(div().text_size(px(12.)).line_height(px(12. * 1.55)).text_color(rgb(p_.fg2)).child(body));
        }
        for (i, (label, command)) in steps.into_iter().enumerate() {
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .min_w_0()
                    .child(div().flex_none().text_size(px(11.5)).text_color(rgb(p_.fg2)).child(label))
                    .child(div().flex_1().min_w_0().px(px(8.)).py(px(5.)).rounded(px(8.)).bg(p_.ink(0.07)).text_size(px(11.)).font_family(self.mono_family()).text_color(rgb(p_.fg)).child(command))
                    .child(btn(["pipe-talk-copy-0", "pipe-talk-copy-1"][i.min(1)], "복사").on_click(cx.listener(move |ws, _: &ClickEvent, _w, cx| {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(command.to_string()));
                        ws.notice_as(format!("복사했어요: {command}"), super::overlays::ToastKind::Plain, cx);
                    }))),
            );
        }
        if !does.is_empty() {
            card = card.child(div().flex().flex_wrap().gap(px(6.)).children(does.into_iter().map(|(label, what)| {
                let id = match what {
                    Do::On => "pipe-talk-on",
                    Do::Again => "pipe-talk-again",
                    Do::Settings => "pipe-talk-settings",
                    Do::Off => "pipe-talk-off",
                };
                btn(id, label).on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| match what {
                    Do::On => ws.pipe_talk_switch(true, window, cx),
                    Do::Off => ws.pipe_talk_switch(false, window, cx),
                    Do::Settings => ws.open_settings(Some("orchestration"), window, cx),
                    Do::Again => ws.pipe_talk_again(cx),
                }))
            })));
        }
        Some(card.into_any_element())
    }
}

/// A test run's log: named by NOOK_PIPELINE_EVENTS, inside the folder that holds its NOOK_HOME (regress.ps1 and
/// measure.ps1 put their copies there), and not the pipeline's own.
pub fn test_events_ok() -> bool {
    let Some(ev) = nook::paths::env("NOOK_PIPELINE_EVENTS").map(PathBuf::from) else { return false };
    // A whole path (the smoke's shell, started elsewhere, must reach the same file), where it really is: `..`,
    // junctions and a linked file resolved; its folder must exist.
    if !ev.is_absolute() {
        return false;
    }
    let (Some(dir), Some(name)) = (ev.parent(), ev.file_name()) else { return false };
    let (Ok(dir), Some(base)) = (std::fs::canonicalize(dir), nook::paths::data_dir().parent().and_then(|b| std::fs::canonicalize(b).ok())) else { return false };
    let real = std::fs::canonicalize(&ev).unwrap_or_else(|_| dir.join(name));
    let low = |p: &std::path::Path| p.to_string_lossy().to_lowercase();
    real.starts_with(&base) && real != base && !low(&real).contains("dev-pipeline")
}

fn why_not(t: &pm::Task) -> String {
    if t.pane.as_deref().is_none_or(str::is_empty) || t.mine_run.as_deref().is_none_or(str::is_empty) {
        "mine 탭에서 시작한 작업에만 보낼 수 있어요".into()
    } else {
        "전에 켠 mine에서 시작한 작업이에요".into()
    }
}

/// A kept picture never sent: its file goes.
fn discard(name: &str) {
    if nook::pipeline::image_name_ok(name)
        && let Err(e) = std::fs::remove_file(nook::pipeline::images_dir().join(name))
    {
        crate::log(&format!("pipeline picture {name} not removed: {e}"));
    }
}
