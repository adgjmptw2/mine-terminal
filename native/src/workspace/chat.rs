//! The side chat (mine's ui/chat.js, after Aynx's side chat, MIT): a panel on the right where Claude Code or Codex
//! answers in bubbles, with permission and question cards. One conversation, in the folder of the workspace it started
//! in, with that workspace's accounts. The program starts with the first message (never by itself) and ends when the
//! panel closes or a new conversation begins; sending again later continues the same one (Claude `--resume`, Codex
//! `thread/resume`). The lib (`nook::chat`) carries the lines; chat_proto.rs speaks the protocols.

use std::rc::Rc;

use futures::StreamExt;
use gpui::{
    AnyElement, AsyncWindowContext, ClickEvent, Context, Entity, FontWeight, ListAlignment, ListState, MouseButton, MouseDownEvent,
    SharedString, Subscription, Task, WeakEntity, Window, div, list, prelude::*, px, rgb,
};
use nook::agents::Kind;
use nook::chat::{Chats, Cli, Out};

use super::Workspace;
use crate::chat_proto::{Ask, Claude, Codex, EndStatus, Ev, Proto};
use crate::markdown::{Doc, OnLink};
use crate::text_area::{AreaEvent, TextArea};
use crate::text_input::{InputEvent, TextInput};
use crate::theme::c;

const fn label(cli: Cli) -> &'static str {
    match cli {
        Cli::Claude => "Claude",
        Cli::Codex => "Codex",
    }
}

const fn kind(cli: Cli) -> Kind {
    match cli {
        Cli::Claude => Kind::Claude,
        Cli::Codex => Kind::Codex,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Starting,
    Busy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolState {
    Run,
    Ok,
    Err,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Done {
    Allow,
    Deny,
    Gone,
    Answer(Vec<String>),
}

pub(super) struct Card {
    pub ask: Ask,
    /// The program that asked: an answer goes only to it (a later one may reuse the request's id).
    epoch: u64,
    pub done: Option<Done>,
    /// Per question: the option picked.
    picked: Vec<Option<usize>>,
    /// Per question: its "직접 쓰기" box.
    free: Vec<Entity<TextInput>>,
    _subs: Vec<Subscription>,
}

/// A streamed answer is read again (its markdown) at most this often: a 40 KB one takes ~3 ms a read.
const LIVE_EVERY: std::time::Duration = std::time::Duration::from_millis(80);

pub(super) enum Item {
    User(String),
    Bot { text: String, doc: Option<Rc<Doc>> },
    Tool { id: String, name: String, title: String, state: ToolState },
    Ask(Card),
    Note { text: String, warn: bool },
}

pub(super) struct Chat {
    pub open: bool,
    cli: Cli,
    /// The workspace the conversation is in (its folder and accounts), and the folder its program first ran in: a
    /// workspace gone, its folder gone, or its id given to another folder, and the next message starts over.
    ws: Option<String>,
    /// That workspace's folder as set (a reused id with another folder is another workspace).
    ws_dir: Option<String>,
    place: Option<std::path::PathBuf>,
    /// `place` is known (the program started once; it may have had no folder and run where mine runs).
    placed: bool,
    /// Its workspace was closed: the next message starts over.
    gone: bool,
    pub(super) items: Vec<Item>,
    epoch: Option<u64>,
    proto: Option<Proto>,
    pub(super) phase: Phase,
    /// What continues the conversation in a new program.
    pub(super) session: Option<String>,
    queued: Vec<String>,
    /// Another Claude account was picked during a turn: the program goes when the turn ends (the next message starts
    /// it again under the new account, the conversation resumed).
    restart: bool,
    /// The bubble being streamed into.
    live: Option<usize>,
    /// When a streamed bubble was last read again (its markdown), and the bubble whose newest text waits for the next
    /// read: a long answer is read again at most every LIVE_EVERY, not on every frame of its stream.
    live_read: Option<std::time::Instant>,
    read_due: Option<usize>,
    chats: Chats,
    pub(super) input: Entity<TextArea>,
    list: ListState,
    reader: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl Chat {
    fn push(&mut self, it: Item) -> usize {
        let n = self.items.len();
        self.items.push(it);
        self.list.splice(n..n, 1);
        n
    }

    fn changed(&mut self, i: usize) {
        if i < self.items.len() {
            self.list.remeasure_items(i..i + 1);
        }
    }

    fn clear(&mut self) {
        self.items.clear();
        self.live = None;
        self.list.reset(0);
    }

    fn note(&mut self, text: String, warn: bool) {
        self.push(Item::Note { text, warn });
    }

    /// The program ends (the conversation can go on later).
    fn stop_program(&mut self) {
        self.restart = false;
        // What waited for its turn goes with it (sent again later it would surprise).
        self.queued.clear();
        if self.epoch.is_some() || self.phase == Phase::Starting {
            self.chats.close();
        }
        self.epoch = None;
        self.proto = None;
        self.reader = None;
        if self.phase != Phase::Idle {
            self.phase = Phase::Idle;
            self.live = None;
        }
        self.end_open();
    }

    /// Nothing can answer the cards now, and the tools still running will not finish.
    fn end_open(&mut self) {
        for i in 0..self.items.len() {
            let changed = match &mut self.items[i] {
                Item::Ask(c) if c.done.is_none() => {
                    c.done = Some(Done::Gone);
                    true
                }
                Item::Tool { state: s @ ToolState::Run, .. } => {
                    *s = ToolState::Err;
                    true
                }
                _ => false,
            };
            if changed {
                self.changed(i);
            }
        }
    }

    /// A new conversation in workspace `ws` (its folder as set: `dir`).
    fn reset(&mut self, ws: String, dir: Option<String>) {
        self.stop_program();
        self.clear();
        self.session = None;
        self.queued.clear();
        self.ws = Some(ws);
        self.ws_dir = dir;
        self.place = None;
        self.placed = false;
        self.gone = false;
    }

    fn write(&mut self, lines: Vec<String>) {
        if let Some(e) = self.epoch {
            for l in lines {
                if !self.chats.write(e, &l) {
                    break;
                }
            }
        }
    }
}

/// What the smokes read.
pub struct ChatState {
    pub open: bool,
    pub cli: &'static str,
    pub phase: Phase,
    pub session: Option<String>,
    pub live: bool,
    /// Each item as "user:…", "bot:…", "tool:<state>:<name>", "ask:<open|done>:<title>", "note:…".
    pub items: Vec<String>,
}

impl Workspace {
    fn chat_new(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Chat {
        let input = cx.new(|cx| TextArea::new("메시지", 160., window, cx));
        let sub = cx.subscribe_in(&input, window, |ws, _, ev: &AreaEvent, window, cx| match ev {
            AreaEvent::Submit => ws.chat_enter(window, cx),
            AreaEvent::Cancel => ws.toggle_chat(Some(false), window, cx),
            AreaEvent::Changed | AreaEvent::Blur | AreaEvent::PasteImage(_) => {}
        });
        let list = ListState::new(0, ListAlignment::Top, px(400.));
        list.set_follow_mode(gpui::FollowMode::Tail);
        Chat {
            open: false,
            cli: Cli::Claude,
            ws: None,
            ws_dir: None,
            place: None,
            placed: false,
            gone: false,
            items: Vec::new(),
            epoch: None,
            proto: None,
            phase: Phase::Idle,
            session: None,
            queued: Vec::new(),
            restart: false,
            live: None,
            live_read: None,
            read_due: None,
            chats: Chats::default(),
            input,
            list,
            reader: None,
            _subs: vec![sub],
        }
    }

    pub fn chat_open(&self) -> bool {
        self.chat.as_ref().is_some_and(|c| c.open)
    }

    /// Opens or closes the panel (`show`: None toggles). Closed, it costs nothing: its program ends.
    pub fn toggle_chat(&mut self, show: Option<bool>, window: &mut Window, cx: &mut Context<Self>) {
        let show = show.unwrap_or(!self.chat_open());
        if show {
            // One panel on the right at a time.
            if self.pipe_open() {
                self.toggle_pipeline(Some(false), window, cx);
            }
            if self.chat.is_none() {
                let chat = self.chat_new(window, cx);
                self.chat = Some(chat);
            }
            let chat = self.chat.as_mut().unwrap();
            chat.open = true;
            let h = chat.input.read(cx).focus_handle().clone();
            window.focus(&h, cx);
        } else if let Some(chat) = self.chat.as_mut() {
            let was = chat.open;
            chat.open = false;
            chat.stop_program();
            if was {
                self.focus_active(window, cx);
            }
        }
        cx.notify();
    }

    /// "새 대화": the program ends, the conversation starts over in the workspace in front.
    fn chat_restart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ws = self.active_ws.clone();
        let dir = self.space(&ws).map(|s| s.path.clone());
        let Some(chat) = self.chat.as_mut() else { return };
        chat.reset(ws, dir);
        let h = chat.input.read(cx).focus_handle().clone();
        window.focus(&h, cx);
        cx.notify();
    }

    /// Another tool is another conversation.
    pub fn chat_set_cli(&mut self, cli: Cli, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat.as_ref().is_none_or(|c| c.cli == cli) {
            return;
        }
        self.chat_restart(window, cx);
        if let Some(chat) = self.chat.as_mut() {
            chat.cli = cli;
        }
        cx.notify();
    }

    /// Enter in the box: sends it (an empty box sends nothing).
    fn chat_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.chat.as_ref().filter(|c| c.open) else { return };
        let text = chat.input.read(cx).text().to_string();
        if chat.phase == Phase::Idle || !text.trim().is_empty() {
            chat.input.update(cx, |a, cx| a.set_text("", cx));
            self.chat_send(&text, window, cx);
        }
    }

    /// Whether the conversation is still where it began: its workspace there, with the folder its program ran in.
    fn chat_place_ok(&self) -> bool {
        let Some(chat) = self.chat.as_ref() else { return true };
        let Some(ws) = chat.ws.as_deref() else { return true };
        let same = self.space(ws).is_some_and(|s| chat.ws_dir.as_ref().is_none_or(|d| *d == s.path));
        !chat.gone && same && (!chat.placed || self.folder_for(ws) == chat.place)
    }

    /// Workspace `id` was closed: a conversation there ends its program (its cards can no longer answer) and the next
    /// message starts over where the user is.
    pub(super) fn chat_ws_closed(&mut self, id: &str) {
        if let Some(chat) = self.chat.as_mut().filter(|c| c.ws.as_deref() == Some(id)) {
            chat.stop_program();
            chat.gone = true;
        }
    }

    /// The send button (drawn while idle): nothing once a turn runs (a click that started on the other button).
    fn chat_send_click(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat.as_ref().is_some_and(|c| c.phase == Phase::Idle) {
            self.chat_button(window, cx);
        }
    }

    /// The stop button (drawn while working): nothing once idle.
    fn chat_stop_click(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat.as_ref().is_some_and(|c| c.phase != Phase::Idle) {
            self.chat_button(window, cx);
        }
    }

    /// The send / stop button.
    pub fn chat_button(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A click drawn before the panel closed does nothing.
        let Some(chat) = self.chat.as_mut().filter(|c| c.open) else { return };
        if chat.phase != Phase::Idle {
            // What waits for its turn goes too.
            chat.queued.clear();
            if chat.phase == Phase::Starting {
                // Not started yet: nothing to interrupt, the program ends.
                chat.stop_program();
                chat.note("중지됨".into(), false);
                self.chat_cards_gone(window, cx);
            } else if let Some(p) = chat.proto.as_mut() {
                let out = p.stop();
                chat.write(out);
            }
            cx.notify();
            return;
        }
        let text = chat.input.read(cx).text().to_string();
        chat.input.update(cx, |a, cx| a.set_text("", cx));
        self.chat_send(&text, window, cx);
    }

    pub fn chat_send(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = text.trim().to_string();
        if text.is_empty() {
            return;
        }
        if self.chat.as_ref().is_none_or(|c| !c.open) {
            return;
        }
        let active = self.active_ws.clone();
        let active_dir = self.space(&active).map(|s| s.path.clone());
        let moved = !self.chat_place_ok();
        let chat = self.chat.as_mut().unwrap();
        if moved {
            // Its workspace or folder is not the one it ran in: what it had stays with it, this starts over here.
            chat.reset(active.clone(), active_dir.clone());
        }
        chat.push(Item::User(text.clone()));
        if chat.ws.is_none() {
            (chat.ws, chat.ws_dir) = (Some(active), active_dir);
        }
        match chat.proto.as_mut() {
            Some(p) if p.ready() && chat.phase == Phase::Idle => {
                let out = p.user(&text);
                chat.write(out);
                chat.phase = Phase::Busy;
            }
            // One turn at a time: it goes when the one running ends.
            Some(p) if p.ready() => chat.queued.push(text),
            _ => {
                chat.queued.push(text);
                if chat.epoch.is_none() && chat.phase != Phase::Starting {
                    self.chat_start(window, cx);
                }
            }
        }
        cx.notify();
    }

    /// A Claude account was picked for workspace `ws`: the side chat's Claude there lets its program go (now when
    /// idle, else after its turn); the next message starts it again with the new account and `--resume`, so the
    /// conversation goes on (as a tab's session moves, switch.rs).
    pub(super) fn chat_follow_pick(&mut self, ws: &str) {
        let active = self.active_ws.clone();
        let Some(chat) = self.chat.as_ref() else { return };
        if chat.cli != Cli::Claude || chat.ws.as_deref().unwrap_or(&active) != ws || chat.epoch.is_none() {
            return;
        }
        let idle = chat.phase == Phase::Idle && chat.queued.is_empty();
        let may = self.chat_may_follow();
        let Some(chat) = self.chat.as_mut() else { return };
        match (idle, may) {
            (true, true) => chat.stop_program(),
            // Idle, and this pick cannot take the conversation: an earlier pick's restart goes too.
            (true, false) => chat.restart = false,
            // In a turn (its session may not be known yet): decided when the turn ends, with the pick then.
            (false, _) => chat.restart = true,
        }
    }

    /// The account the chat's workspace uses now is signed in and sees this conversation (else --resume would find
    /// nothing there), and the conversation is still where it ran.
    fn chat_may_follow(&self) -> bool {
        let Some(chat) = self.chat.as_ref() else { return false };
        let ws = chat.ws.clone().unwrap_or_else(|| self.active_ws.clone());
        let Some((_, dir)) = self.destination(&ws) else { return false };
        let cwd = chat.place.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
        chat.session.as_deref().is_some_and(|id| super::switch::transcript_visible(&dir, id, &cwd)) && self.chat_place_ok()
    }

    /// The environment the chat's program gets: the workspace's accounts and MINE_SETTINGS (no pane or run: it is not
    /// a tab), as mine's chat_start.
    fn chat_env(&mut self, ws: &str, cx: &mut Context<Self>) -> Vec<(String, String)> {
        let chosen = self.chosen_accounts(ws, cx);
        let refs: Vec<&nook::accounts::Account> = chosen.iter().collect();
        let mut env: Vec<(String, String)> = nook::accounts::launch_env(std::env::vars(), &refs)
            .into_iter()
            .filter(|(k, _)| !["MINE_SETTINGS", "MINE_PANE", "MINE_RUN"].iter().any(|v| k.eq_ignore_ascii_case(v)))
            .collect();
        env.push(("MINE_SETTINGS".into(), nook::config::path().display().to_string()));
        env
    }

    fn chat_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.chat.as_ref() else { return };
        let (cli, ws, resume) = (chat.cli, chat.ws.clone().unwrap_or_else(|| self.active_ws.clone()), chat.session.clone());
        // A smoke never starts the real tools: only the fakes it names.
        // Read as the lib reads it (an empty value is none: the real tool would start).
        let fake = nook::paths::env(match cli {
            Cli::Claude => "NOOK_CHAT_CMD_CLAUDE",
            Cli::Codex => "NOOK_CHAT_CMD_CODEX",
        })
        .is_some();
        if crate::smoke::name().is_some() && !fake {
            return self.chat_failed("시작하지 못했습니다".into(), cx);
        }
        let cwd = self.folder_for(&ws);
        if let Some(chat) = self.chat.as_mut().filter(|c| !c.placed) {
            (chat.place, chat.placed) = (cwd.clone(), true);
        }
        let env = self.chat_env(&ws, cx);
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<Out>();
        let Some(chat) = self.chat.as_mut() else { return };
        chat.phase = Phase::Starting;
        let resume = resume.filter(|_| cli == Cli::Claude);
        match chat.chats.start(cli, cwd.clone(), env, resume.as_deref(), move |o| tx.unbounded_send(o).is_ok()) {
            Ok(epoch) => {
                crate::log(&format!("chat {} started (pid {:?})", label(cli), chat.chats.pid()));
                chat.epoch = Some(epoch);
                let mut proto = match cli {
                    Cli::Claude => Proto::Claude(Claude::new()),
                    Cli::Codex => Proto::Codex(Codex::new(cwd.map(|d| d.display().to_string()), chat.session.clone())),
                };
                let first = proto.start();
                chat.proto = Some(proto);
                chat.write(first);
                chat.reader = Some(cx.spawn_in(window, async move |ws: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
                    while let Some(o) = rx.next().await {
                        // Everything already there in one go: one frame for a burst of deltas.
                        let mut batch = vec![o];
                        while let Ok(o) = rx.try_recv() {
                            batch.push(o);
                        }
                        let r = cx.update(|window, app| ws.update(app, |ws, cx| ws.chat_out(batch, window, cx)));
                        if !matches!(r, Ok(Ok(()))) {
                            break;
                        }
                    }
                }));
            }
            Err(e) => self.chat_failed(e, cx),
        }
    }

    fn chat_failed(&mut self, error: String, cx: &mut Context<Self>) {
        let Some(chat) = self.chat.as_mut() else { return };
        chat.phase = Phase::Idle;
        chat.queued.clear();
        let text = format!("{}: {error}", label(chat.cli));
        chat.note(text, true);
        cx.notify();
    }

    fn chat_out(&mut self, batch: Vec<Out>, window: &mut Window, cx: &mut Context<Self>) {
        for o in batch {
            match o {
                Out::Line(epoch, line) => {
                    let Some(chat) = self.chat.as_mut() else { return };
                    if chat.epoch != Some(epoch) {
                        continue;
                    }
                    let Some(p) = chat.proto.as_mut() else { continue };
                    let st = p.line(&line);
                    chat.write(st.out);
                    for e in st.events {
                        self.chat_apply(e, window, cx);
                    }
                    // The id that continues the conversation, as soon as it is known (a close mid-turn keeps it).
                    if let Some(chat) = self.chat.as_mut()
                        && let Some(s) = chat.proto.as_ref().and_then(|p| p.session())
                        && chat.session.as_deref() != Some(s)
                    {
                        chat.session = Some(s.to_string());
                    }
                }
                Out::Exit(epoch, detail) => self.chat_exit(epoch, &detail),
            }
        }
        self.chat_cards_gone(window, cx);
        cx.notify();
    }

    fn chat_exit(&mut self, epoch: u64, detail: &str) {
        let Some(chat) = self.chat.as_mut() else { return };
        chat.chats.ended(epoch);
        if chat.epoch != Some(epoch) {
            return;
        }
        let was = chat.phase;
        // Ended before its first turn while resuming: the next message starts a new conversation.
        if was == Phase::Starting {
            chat.session = None;
        }
        chat.epoch = None;
        chat.restart = false;
        chat.queued.clear();
        chat.proto = None;
        chat.phase = Phase::Idle;
        chat.live = None;
        chat.end_open();
        if was != Phase::Idle {
            let lines: Vec<&str> = detail.lines().collect();
            let text = if detail.is_empty() { "끝남".to_string() } else { format!("끝남: {}", lines[lines.len().saturating_sub(2)..].join(" ")) };
            chat.note(text, true);
        }
    }

    fn chat_apply(&mut self, e: Ev, window: &mut Window, cx: &mut Context<Self>) {
        let mut restart = false;
        let mut closed = None;
        let Some(chat) = self.chat.as_mut() else { return };
        match e {
            Ev::Ready => {
                if let Some(s) = chat.proto.as_ref().and_then(|p| p.session()) {
                    chat.session = Some(s.to_string());
                }
                chat.phase = Phase::Idle;
                Self::chat_next(chat);
            }
            Ev::Turn => {
                chat.phase = Phase::Busy;
                chat.live = None;
            }
            Ev::Delta(t) => match chat.live {
                Some(i) => {
                    let soon = chat.live_read.is_some_and(|r| r.elapsed() < LIVE_EVERY);
                    if let Some(Item::Bot { text, doc }) = chat.items.get_mut(i) {
                        text.push_str(&t);
                        if !soon {
                            *doc = None;
                        }
                    }
                    if soon {
                        // Read again shortly (one wait at a time; it reads whatever came meanwhile).
                        if chat.read_due.replace(i).is_none() {
                            cx.spawn(async move |ws: WeakEntity<Workspace>, cx: &mut gpui::AsyncApp| {
                                cx.background_executor().timer(LIVE_EVERY).await;
                                let _ = ws.update(cx, |ws, cx| ws.chat_read_due(cx));
                            })
                            .detach();
                        }
                    } else {
                        chat.live_read = Some(std::time::Instant::now());
                        chat.changed(i);
                    }
                }
                None => {
                    let i = chat.push(Item::Bot { text: t, doc: None });
                    chat.live = Some(i);
                    chat.live_read = Some(std::time::Instant::now());
                }
            },
            Ev::Break => chat.live = None,
            Ev::Say(t) => {
                chat.push(Item::Bot { text: t, doc: None });
                chat.live = None;
            }
            Ev::Tool { id, name, title } => {
                chat.live = None;
                chat.push(Item::Tool { id, name, title, state: ToolState::Run });
            }
            Ev::ToolEnd { id, error } => {
                // The latest running row with that id (a tool may reuse an id in a later turn).
                let run = |x: &Item| matches!(x, Item::Tool { id: t, state: ToolState::Run, .. } if *t == id);
                if let Some(i) = chat.items.iter().rposition(run) {
                    if let Item::Tool { state, .. } = &mut chat.items[i] {
                        *state = if error { ToolState::Err } else { ToolState::Ok };
                    }
                    chat.changed(i);
                }
            }
            Ev::Ask(ask) => {
                chat.live = None;
                let n = ask.questions.len();
                let card = chat.items.len();
                let mut subs = Vec::new();
                let free = (0..n)
                    .map(|_| {
                        let input = cx.new(|cx| TextInput::new("", "직접 쓰기", window, cx));
                        // Typing a free answer lets go of the option picked.
                        subs.push(cx.subscribe_in(&input, window, move |ws, inp: &Entity<TextInput>, ev: &InputEvent, _w, cx| {
                            if matches!(ev, InputEvent::Changed) && !inp.read(cx).text().is_empty() {
                                ws.chat_unpick(card, inp, cx);
                            }
                        }));
                        input
                    })
                    .collect();
                let epoch = chat.epoch.unwrap_or(0);
                chat.push(Item::Ask(Card { ask, epoch, done: None, picked: vec![None; n], free, _subs: subs }));
            }
            Ev::AskGone(id) => {
                if let Some(i) = chat.items.iter().position(|x| matches!(x, Item::Ask(c) if c.ask.id == id && c.done.is_none())) {
                    if let Item::Ask(c) = &mut chat.items[i] {
                        c.done = Some(Done::Gone);
                    }
                    chat.changed(i);
                    closed = Some(i);
                }
            }
            Ev::End { status, error } => {
                chat.live = None;
                chat.phase = Phase::Idle;
                // Tools the turn left without an end (stopped mid-run): ended with it.
                for i in 0..chat.items.len() {
                    if let Item::Tool { state: s @ ToolState::Run, .. } = &mut chat.items[i] {
                        *s = if status == EndStatus::Done { ToolState::Ok } else { ToolState::Err };
                        chat.changed(i);
                    }
                }
                if let Some(s) = chat.proto.as_ref().and_then(|p| p.session()) {
                    chat.session = Some(s.to_string());
                }
                match status {
                    EndStatus::Stopped => chat.note("중지됨".into(), false),
                    EndStatus::Error => chat.note(if error.is_empty() { "오류".into() } else { error }, true),
                    EndStatus::Done => {}
                }
                // An account picked during the turn: decided below, now that the session is known.
                restart = std::mem::take(&mut chat.restart);
                if !restart {
                    Self::chat_next(chat);
                }
            }
            Ev::Note(t) => chat.note(t, true),
            Ev::Dead => {
                chat.queued.clear();
                // It refused before its first turn (a conversation to resume it does not know, another account):
                // the next message starts a new one instead of failing the same way.
                if chat.phase == Phase::Starting {
                    chat.session = None;
                }
                chat.stop_program();
            }
        }
        if let Some(i) = closed {
            self.chat_card_closed(i, window, cx);
        }
        if restart {
            let may = self.chat_may_follow();
            let Some(chat) = self.chat.as_mut() else { return };
            if may {
                // The program goes now, and what was sent meanwhile goes to the next one (the new account, the
                // conversation resumed).
                let queued = std::mem::take(&mut chat.queued);
                chat.stop_program();
                chat.queued = queued;
                if !chat.queued.is_empty() {
                    self.chat_start(window, cx);
                }
            } else {
                // The pick cannot take it (signed out, cannot see it, moved folder): it goes on where it is.
                Self::chat_next(chat);
            }
        }
    }

    /// The first message waiting goes (the program is ready and no turn runs).
    fn chat_next(chat: &mut Chat) {
        if chat.queued.is_empty() || chat.phase != Phase::Idle {
            return;
        }
        let text = chat.queued.remove(0);
        if let Some(p) = chat.proto.as_mut() {
            let out = p.user(&text);
            chat.write(out);
            chat.phase = Phase::Busy;
        }
    }

    fn chat_unpick(&mut self, card: usize, inp: &Entity<TextInput>, cx: &mut Context<Self>) {
        let Some(chat) = self.chat.as_mut() else { return };
        if let Some(Item::Ask(c)) = chat.items.get_mut(card)
            && let Some(q) = c.free.iter().position(|f| f == inp)
            && c.picked[q].is_some()
        {
            c.picked[q] = None;
            cx.notify();
        }
    }

    /// An option of question `q` on card `i` picked (its free box emptied).
    pub fn chat_pick(&mut self, i: usize, q: usize, opt: usize, cx: &mut Context<Self>) {
        let Some(chat) = self.chat.as_mut() else { return };
        let Some(Item::Ask(c)) = chat.items.get_mut(i) else { return };
        if c.done.is_some() || q >= c.picked.len() {
            return;
        }
        c.picked[q] = Some(opt);
        c.free[q].update(cx, |f, cx| f.set_text("", cx));
        chat.changed(i);
        cx.notify();
    }

    /// Allow once / deny on card `i` (a question card's 거절 too).
    pub fn chat_decide(&mut self, i: usize, allow: bool, window: &mut Window, cx: &mut Context<Self>) {
        // Its program runs where the header no longer points (a folder come back elsewhere): no answer goes.
        if !self.chat_place_ok() {
            return;
        }
        let Some(chat) = self.chat.as_mut() else { return };
        let Some(Item::Ask(c)) = chat.items.get(i) else { return };
        if c.done.is_some() || chat.epoch != Some(c.epoch) {
            return;
        }
        let (id, question) = (c.ask.id.clone(), c.ask.is_question());
        let Some(p) = chat.proto.as_mut() else { return };
        let out = p.decide(&id, allow);
        chat.write(out);
        if let Some(Item::Ask(c)) = chat.items.get_mut(i) {
            c.done = Some(if allow && !question { Done::Allow } else { Done::Deny });
        }
        chat.changed(i);
        self.chat_card_closed(i, window, cx);
        cx.notify();
    }

    /// Card `i` is answered or gone: its boxes are not drawn any more, so one of them holding the keyboard hands it
    /// to the chat's box (else keys would go into a hidden box and shortcuts stay off).
    fn chat_card_closed(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.chat.as_ref() else { return };
        let Some(Item::Ask(c)) = chat.items.get(i) else { return };
        if c.free.iter().any(|f| f.read(cx).focus_handle().is_focused(window)) {
            let h = chat.input.read(cx).focus_handle().clone();
            window.focus(&h, cx);
        }
    }

    /// A streamed bubble's newest text, held back since its last read: read and drawn now.
    fn chat_read_due(&mut self, cx: &mut Context<Self>) {
        let Some(chat) = self.chat.as_mut() else { return };
        let Some(i) = chat.read_due.take() else { return };
        if let Some(Item::Bot { doc, .. }) = chat.items.get_mut(i) {
            *doc = None;
            chat.live_read = Some(std::time::Instant::now());
            chat.changed(i);
            cx.notify();
        }
    }

    /// Cards closed without an answer (the program ended or was stopped): a free answer box that had the keyboard is
    /// gone from the screen, so the keyboard goes back to the chat's box.
    pub(super) fn chat_cards_gone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.chat.as_ref() else { return };
        let stranded = chat.items.iter().any(|it| {
            matches!(it, Item::Ask(c) if c.done.is_some() && c.free.iter().any(|f| f.read(cx).focus_handle().is_focused(window)))
        });
        if stranded {
            let h = chat.input.read(cx).focus_handle().clone();
            window.focus(&h, cx);
        }
    }

    /// 보내기 on question card `i`: each question's free answer, else its option.
    pub fn chat_answer(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.chat_place_ok() {
            return;
        }
        let Some(chat) = self.chat.as_mut() else { return };
        let Some(Item::Ask(c)) = chat.items.get(i) else { return };
        if c.done.is_some() || chat.proto.is_none() || chat.epoch != Some(c.epoch) {
            return;
        }
        let answers: Vec<(String, String)> = c
            .ask
            .questions
            .iter()
            .enumerate()
            .filter_map(|(qi, q)| {
                let free = c.free[qi].read(cx).text().trim().to_string();
                let a = if free.is_empty() { c.picked[qi].and_then(|o| q.options.get(o)).map(|o| o.label.clone()).unwrap_or_default() } else { free };
                (!a.is_empty()).then(|| (q.key.clone(), a))
            })
            .collect();
        if answers.is_empty() {
            return;
        }
        let id = c.ask.id.clone();
        let out = chat.proto.as_mut().map(|p| p.answer(&id, &answers)).unwrap_or_default();
        chat.write(out);
        if let Some(Item::Ask(c)) = chat.items.get_mut(i) {
            c.done = Some(Done::Answer(answers.into_iter().map(|(_, a)| a).collect()));
        }
        chat.changed(i);
        self.chat_card_closed(i, window, cx);
        cx.notify();
    }

    /// The chat's box has the keyboard, or one of a card's boxes.
    pub(super) fn chat_typing(&self, window: &Window, cx: &Context<Self>) -> bool {
        let Some(chat) = self.chat.as_ref().filter(|c| c.open) else { return false };
        chat.input.read(cx).focus_handle().is_focused(window)
            || chat.items.iter().any(|it| matches!(it, Item::Ask(c) if c.done.is_none() && c.free.iter().any(|f| f.read(cx).focus_handle().is_focused(window))))
    }

    /// Tests: the conversation as data.
    pub fn chat_state(&self) -> ChatState {
        let Some(chat) = self.chat.as_ref() else {
            return ChatState { open: false, cli: "claude", phase: Phase::Idle, session: None, live: false, items: Vec::new() };
        };
        let items = chat
            .items
            .iter()
            .map(|it| match it {
                Item::User(t) => format!("user:{t}"),
                Item::Bot { text, .. } => format!("bot:{text}"),
                Item::Tool { name, state, .. } => format!("tool:{}:{name}", match state {
                    ToolState::Run => "run",
                    ToolState::Ok => "ok",
                    ToolState::Err => "err",
                }),
                Item::Ask(c) => format!("ask:{}:{}:{}", if c.done.is_some() { "done" } else { "open" }, c.ask.title, if c.ask.is_question() { "question" } else { "permission" }),
                Item::Note { text, .. } => format!("note:{text}"),
            })
            .collect();
        ChatState {
            open: chat.open,
            cli: match chat.cli {
                Cli::Claude => "claude",
                Cli::Codex => "codex",
            },
            phase: chat.phase,
            session: chat.session.clone(),
            live: chat.epoch.is_some(),
            items,
        }
    }

    /// Tests: what the box holds (typed as a paste would put it).
    pub fn chat_draft(&mut self, text: &str, cx: &mut Context<Self>) {
        if let Some(chat) = self.chat.as_ref() {
            chat.input.update(cx, |a, cx| a.set_text(text, cx));
        }
    }

    /// The keyboard to the chat's box.
    pub fn focus_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(chat) = self.chat.as_ref().filter(|c| c.open) {
            let h = chat.input.read(cx).focus_handle().clone();
            window.focus(&h, cx);
        }
    }

    /// Tests: how many panes there are.
    pub fn panes_len(&self) -> usize {
        self.panes.len()
    }

    /// Screenshots: long words with no place to break (a path, an address, a code line) in both kinds of bubble.
    pub fn chat_demo_long(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_chat(Some(true), window, cx);
        if let Some(chat) = self.chat.as_mut() {
            chat.push(Item::User(r"D:\projects\very-long-folder-name\src\components\authentication\RefreshTokenProvider.tsx 이거 봐줘".into()));
        }
        let md = "https://github.com/example-organization/example-repository/blob/main/src/very/long/path/to/the/file.rs#L120-L180 를 봤어요.\n\n```rust\nlet refreshed = session_store.refresh_token_with_retry(&client, &credentials, RetryPolicy::exponential(Duration::from_millis(250), 5)).await?;\n```\n`a_very_long_identifier_without_any_break_points_in_it_at_all` 도 바꿨어요.";
        for e in [Ev::Turn, Ev::Delta(md.into()), Ev::Break] {
            self.chat_apply(e, window, cx);
        }
        cx.notify();
    }

    /// Screenshots: a conversation with every kind of row, no program behind it.
    pub fn chat_demo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::chat_proto::{Opt, Question};
        self.toggle_chat(Some(true), window, cx);
        if let Some(chat) = self.chat.as_mut() {
            chat.push(Item::User("이 함수 왜 느려?".into()));
        }
        let md = "**원인**은 `parse`를 매번 다시 부르는 거예요.\n\n- 줄마다 정규식을 새로 만듦\n- 결과를 캐시 안 함\n\n```rust\nstatic RE: LazyLock<Regex> = ...;\n```\n자세한 건 https://docs.rs/regex 참고.";
        let events = vec![
            Ev::Turn,
            Ev::Delta(md.into()),
            Ev::Tool { id: "t1".into(), name: "Read".into(), title: r"D:\nook\native\src\markdown.rs".into() },
            Ev::ToolEnd { id: "t1".into(), error: false },
            Ev::Ask(Ask { id: "p1".into(), title: "Bash".into(), detail: "cargo test --offline".into(), reason: String::new(), questions: Vec::new() }),
            Ev::Ask(Ask {
                id: "q1".into(),
                title: "질문".into(),
                detail: String::new(),
                reason: String::new(),
                questions: vec![Question {
                    key: "k".into(),
                    header: "범위".into(),
                    question: "어디까지 고칠까요?".into(),
                    multi: false,
                    options: vec![Opt { label: "이 파일만".into(), description: String::new() }, Opt { label: "전부".into(), description: String::new() }],
                }],
            }),
        ];
        for e in events {
            self.chat_apply(e, window, cx);
        }
        cx.notify();
    }

    /// Tests: the box has the keyboard.
    pub fn chat_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        self.chat.as_ref().is_some_and(|c| c.open && c.input.read(cx).focus_handle().is_focused(window))
    }

    /// The pid of the chat's program (smokes check it ends).
    pub fn chat_pid(&self) -> Option<u32> {
        self.chat.as_ref().and_then(|c| c.chats.pid())
    }

    /// The chat or the pipeline panel is open on the right.
    pub(super) fn right_open(&self) -> bool {
        self.chat_open() || self.pipe_open()
    }

    /// The right panel's width for a window `w` wide (mine: clamp(320px, 32vw, 460px)), 0 when none is open.
    pub(super) fn right_width(&self, w: f32) -> f32 {
        if !self.right_open() {
            return 0.;
        }
        (w * 0.32).clamp(320., 460.)
    }

    pub(super) fn render_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.chat_open() {
            return None;
        }
        let p = c();
        let w = self.right_width(f32::from(window.viewport_size().width));
        let me = cx.entity().downgrade();
        // Where the next message goes: its workspace, or (moved or gone) the one in front.
        let ws_id = self.chat.as_ref().and_then(|c| c.ws.clone()).filter(|_| self.chat_place_ok()).unwrap_or_else(|| self.active_ws.clone());
        let ws_name: SharedString = self.space(&ws_id).map(|s| s.name.clone()).unwrap_or_default().into();
        let mono = self.mono_family();
        let chat = self.chat.as_mut()?;
        let cli = chat.cli;
        let busy = chat.phase != Phase::Idle;
        let seg = |c2: Cli| {
            let on = cli == c2;
            div()
                .id(("chat-cli", c2 as usize))
                .flex_none()
                .h(px(28.))
                .pl(px(6.))
                .pr(px(12.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded_full()
                .text_size(px(12.5))
                .when(on, |d| d.bg(rgb(p.accent)).text_color(rgb(p.on_accent)))
                .when(!on, |d| d.hover(|s| s.bg(p.ink(0.08))))
                .child(crate::assets::logo(kind(c2), 16.))
                .child(label(c2))
                .on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| ws.chat_set_cli(c2, window, cx)))
        };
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
                .text_color(rgb(p.fg2))
                .hover(|s| s.bg(p.ink(0.08)).text_color(rgb(p.fg)))
                .child(glyph)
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
            .child(div().flex().p(px(2.)).gap(px(2.)).rounded_full().bg(p.ink(0.05)).child(seg(Cli::Claude)).child(seg(Cli::Codex)))
            .child(div().ml(px(6.)).min_w_0().text_size(px(12.)).text_color(rgb(p.muted)).truncate().child(ws_name))
            .child(div().flex_1())
            .child(icon_btn("chat-new", "+").tooltip(super::hint("새 대화")).on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.chat_restart(window, cx))))
            .child(icon_btn("chat-close", "✕").tooltip(super::hint("닫기")).on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.toggle_chat(Some(false), window, cx))));
        let body: AnyElement = if chat.items.is_empty() {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .text_color(rgb(p.muted))
                .child(crate::assets::logo(kind(cli), 44.))
                .child(label(cli))
                .into_any_element()
        } else {
            let me2 = me.clone();
            list(chat.list.clone(), move |i, window, cx| {
                let Some(ws) = me2.upgrade() else { return div().into_any_element() };
                ws.update(cx, |ws, cx| ws.chat_item(i, &mono, window, cx))
            })
            .flex_1()
            .px(px(12.))
            .into_any_element()
        };
        let send = div()
            .id(if busy { "chat-stop" } else { "chat-send" })
            .flex_none()
            .h(px(34.))
            .px(px(14.))
            .flex()
            .items_center()
            .rounded_full()
            .text_size(px(13.))
            .when(!busy, |d| d.bg(rgb(p.accent)).text_color(rgb(p.on_accent)))
            .when(busy, |d| d.bg(rgb(p.high)).text_color(rgb(p.fg)))
            .child(if busy { "중지" } else { "보내기" })
            .on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| if busy { ws.chat_stop_click(window, cx) } else { ws.chat_send_click(window, cx) }));
        let focused = chat.input.read(cx).focus_handle().is_focused(window);
        let composer = div()
            .flex_none()
            .flex()
            .items_end()
            .gap(px(6.))
            .p(px(8.))
            .border_t_1()
            .border_color(rgb(p.line))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h(px(34.))
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(12.))
                    .bg(rgb(p.field))
                    .text_size(px(13.5))
                    .line_height(px(13.5 * 1.45))
                    .when(focused, |d| d.border_2().border_color(rgb(p.accent)).px(px(8.)).py(px(5.)))
                    .child(chat.input.clone()),
            )
            .child(send);
        let panel = div()
            .id("chat")
            .flex_none()
            .w(px(w))
            .mr(px(8.))
            .mb(px(8.))
            .flex()
            .flex_col()
            .min_h_0()
            .rounded(px(14.))
            .overflow_hidden()
            .text_color(rgb(p.fg))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(head)
            .child(body)
            .child(composer);
        Some(panel_look(panel).into_any_element())
    }

    /// One row of the conversation.
    fn chat_item(&mut self, i: usize, mono: &SharedString, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = c();
        let me = cx.entity().downgrade();
        let Some(chat) = self.chat.as_mut() else { return div().into_any_element() };
        let cli = chat.cli;
        let row = div().w_full().pt(px(if i == 0 { 6. } else { 8. })).when(i + 1 == chat.items.len(), |d| d.pb(px(10.)));
        let Some(it) = chat.items.get_mut(i) else { return div().into_any_element() };
        let el: AnyElement = match it {
            Item::User(t) => div()
                .flex()
                .justify_end()
                .child(
                    div()
                        .id(("chat-user", i))
                        .max_w(gpui::relative(0.88))
                        .px(px(11.))
                        .py(px(8.))
                        .rounded(px(14.))
                        .rounded_br(px(4.))
                        .bg(rgb(p.accent_soft))
                        .text_size(px(13.5))
                        .line_height(px(13.5 * 1.5))
                        .child(t.clone())
                        .on_mouse_down(MouseButton::Right, copy_menu(me.clone(), t.clone())),
                )
                .into_any_element(),
            Item::Bot { text, doc } => {
                let d = doc.get_or_insert_with(|| Rc::new(Doc::new(text))).clone();
                let me2 = me.clone();
                let on_link: OnLink = Rc::new(move |uri: &str, _w, cx| {
                    if let Some(ws) = me2.upgrade() {
                        ws.update(cx, |ws, cx| ws.open_link(uri, cx));
                    }
                });
                div()
                    .flex()
                    .gap(px(8.))
                    .items_start()
                    .child(div().flex_none().mt(px(2.)).child(crate::assets::logo_round(kind(cli), 22., 0.5)))
                    .child(
                        div()
                            .id(("chat-bot", i))
                            .max_w(gpui::relative(0.88))
                            .min_w_0()
                            .px(px(11.))
                            .py(px(8.))
                            .rounded(px(14.))
                            .rounded_tl(px(4.))
                            .bg(rgb(p.high))
                            .text_size(px(13.5))
                            .line_height(px(13.5 * 1.5))
                            .child(crate::markdown::render(&d, &format!("chat-md-{i}"), mono, &on_link))
                            .on_mouse_down(MouseButton::Right, copy_menu(me.clone(), text.clone())),
                    )
                    .into_any_element()
            }
            Item::Tool { name, title, state, .. } => {
                let dot = match state {
                    ToolState::Run => p.accent,
                    ToolState::Ok => p.ok,
                    ToolState::Err => p.err,
                };
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .pl(px(30.))
                    .min_w_0()
                    .text_size(px(12.))
                    .text_color(rgb(p.muted))
                    .child(div().flex_none().size(px(7.)).rounded_full().bg(rgb(dot)))
                    .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).text_color(rgb(p.fg2)).child(name.clone()))
                    .child(div().min_w_0().truncate().font_family(mono.clone()).child(title.clone()))
                    .into_any_element()
            }
            Item::Note { text, warn } => div()
                .w_full()
                .flex()
                .justify_center()
                .text_size(px(12.))
                .text_color(rgb(if *warn { p.warn } else { p.muted }))
                .child(text.clone())
                .into_any_element(),
            Item::Ask(card) => render_card(card, i, mono, cx),
        };
        row.child(el).into_any_element()
    }
}

/// mine's `#chat, #pipeline`: the panel colour (glass: see-through with its rim) and a tile's shadow.
pub(super) fn panel_look(d: gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div> {
    let p = c();
    let (a, b) = p.shadow_tile();
    let mut shadows = vec![
        gpui::BoxShadow { color: a, offset: gpui::point(px(0.), px(1.)), blur_radius: px(2.), spread_radius: px(0.), inset: false },
        gpui::BoxShadow { color: b, offset: gpui::point(px(0.), px(3.)), blur_radius: px(10.), spread_radius: px(0.), inset: false },
    ];
    if let Some(rim) = p.rim() {
        shadows = vec![rim];
    }
    let bg = if p.glass { p.glass(p.panel) } else { rgb(p.panel).into() };
    d.bg(bg).shadow(shadows)
}

impl Workspace {
    /// The terminal's font (its first installed family), for code in the chat.
    pub(super) fn mono_family(&self) -> SharedString {
        self.fonts.1.first().cloned().unwrap_or_else(|| "Cascadia Mono".into()).into()
    }
}

/// A right-click on a bubble: a menu with 복사 (the whole bubble's text).
fn copy_menu(me: WeakEntity<Workspace>, text: String) -> impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static {
    move |ev: &MouseDownEvent, _w, cx| {
        cx.stop_propagation();
        if let Some(ws) = me.upgrade() {
            let (at, text) = (ev.position, text.clone());
            ws.update(cx, |ws, cx| ws.open_copy_menu(at, text, cx));
        }
    }
}

fn pill(id: (&'static str, usize), text: &str, primary: bool, on: bool) -> gpui::Stateful<gpui::Div> {
    let p = c();
    div()
        .id(id)
        .flex_none()
        .h(px(28.))
        .px(px(12.))
        .flex()
        .items_center()
        .rounded_full()
        .text_size(px(12.5))
        .when(primary || on, |d| d.bg(rgb(p.accent)).text_color(rgb(p.on_accent)))
        .when(!(primary || on), |d| d.bg(rgb(p.high)).text_color(rgb(p.fg)))
        .child(text.to_string())
}

fn render_card(card: &Card, i: usize, mono: &SharedString, cx: &mut Context<Workspace>) -> AnyElement {
    let p = c();
    let ask = &card.ask;
    let done = card.done.clone();
    let open = done.is_none();
    let mut el = div()
        .ml(px(30.))
        .px(px(12.))
        .py(px(10.))
        .rounded(px(12.))
        .bg(rgb(p.surface_card))
        .border_1()
        .border_color(rgb(if open { p.accent } else { p.line }))
        .when(!open, |d| d.opacity(0.75))
        .flex()
        .flex_col()
        .gap(px(6.))
        .text_size(px(13.))
        .child(div().font_weight(FontWeight::SEMIBOLD).child(ask.title.clone()));
    if ask.is_question() {
        for (qi, q) in ask.questions.iter().enumerate() {
            let mut opts = div().flex().flex_wrap().gap(px(6.)).my(px(4.));
            for (oi, o) in q.options.iter().enumerate() {
                let on = card.picked.get(qi).copied().flatten() == Some(oi);
                let b = pill(("chat-opt", i * 1000 + qi * 50 + oi), &o.label, false, on);
                opts = opts.child(if open { b.on_click(cx.listener(move |ws, _: &ClickEvent, _w, cx| ws.chat_pick(i, qi, oi, cx))) } else { b });
            }
            el = el.child(
                div()
                    .flex()
                    .flex_col()
                    .when(!q.header.is_empty(), |d| d.child(div().text_size(px(11.)).text_color(rgb(p.muted)).child(q.header.clone())))
                    .child(div().child(q.question.clone()))
                    .child(opts)
                    .when(open, |d| {
                        d.child(div().h(px(28.)).px(px(10.)).rounded(px(8.)).bg(rgb(p.field)).text_size(px(12.5)).child(card.free[qi].clone()))
                    }),
            );
        }
    } else {
        if !ask.detail.is_empty() {
            el = el.child(
                div()
                    .text_size(px(12.))
                    .bg(p.ink(0.05))
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .font_family(mono.clone())
                    .max_h(px(160.))
                    .overflow_hidden()
                    .child(ask.detail.clone()),
            );
        }
        if !ask.reason.is_empty() {
            el = el.child(div().text_size(px(12.)).text_color(rgb(p.fg2)).child(ask.reason.clone()));
        }
    }
    let el = match done {
        Some(d) => {
            let text = match d {
                Done::Gone => "닫힘".to_string(),
                Done::Allow => "허용함".to_string(),
                Done::Deny => "거절함".to_string(),
                Done::Answer(a) => format!("답함: {}", a.join(", ")),
            };
            el.child(div().text_size(px(12.)).text_color(rgb(p.muted)).child(text))
        }
        None if ask.is_question() => el.child(
            div()
                .flex()
                .gap(px(6.))
                .child(pill(("chat-answer", i), "보내기", true, false).on_click(cx.listener(move |ws, _: &ClickEvent, w, cx| ws.chat_answer(i, w, cx))))
                .child(pill(("chat-deny", i), "거절", false, false).on_click(cx.listener(move |ws, _: &ClickEvent, w, cx| ws.chat_decide(i, false, w, cx)))),
        ),
        None => el.child(
            div()
                .flex()
                .gap(px(6.))
                .child(pill(("chat-allow", i), "한 번 허용", true, false).on_click(cx.listener(move |ws, _: &ClickEvent, w, cx| ws.chat_decide(i, true, w, cx))))
                .child(pill(("chat-deny", i), "거절", false, false).on_click(cx.listener(move |ws, _: &ClickEvent, w, cx| ws.chat_decide(i, false, w, cx)))),
        ),
    };
    el.into_any_element()
}
