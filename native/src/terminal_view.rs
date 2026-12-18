//! The terminal pane: the grid painted cell by cell (each glyph pinned to its column, wide characters on two),
//! mine's palette, cursor, mouse selection with copy, paste, wheel scrollback, and resizing with the window.
//!
//! Typed text comes through gpui's input handler (`EntityInputHandler`), the Windows IME included: a syllable being
//! composed (marked text) is drawn at the cursor and never sent; the IME's candidate window is placed at the cursor
//! cell (`bounds_for_range`); only committed text goes to the shell. Keys that are not text (Enter, arrows,
//! Ctrl+letter) are encoded in `key`.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point as GridPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::search::RegexSearch;
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor};
use gpui::{
    App, Bounds, ClipboardItem, Context, ElementInputHandler, EntityInputHandler, FocusHandle, Font, FontFallbacks, FontStyle,
    FontWeight, Hsla, KeyDownEvent, ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    ScrollEvent, StrikethroughStyle, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, canvas, div, fill, font,
    point, prelude::*, px, rgb, size,
};

use crate::colors;
use crate::keys;
use crate::links::{self, Link};
use crate::term_engine::{Engine, Size};
use crate::text;

/// The grid's inset in its pane card, as mine's `.tile-term` (0 6px 8px 14px): left, top, right, bottom.
pub const PAD_L: f32 = 14.;
pub const PAD_T: f32 = 0.;
pub const PAD_R: f32 = 6.;
pub const PAD_B: f32 = 8.;
/// xterm.js 6's own scrollbar (VS Code's, as in mine): this wide at the right of the text, taken from the columns as
/// mine's FitAddon does (no room kept with scrollback = 0).
pub const BAR_W: f32 = 14.;
/// A changed size reaches the console after this much quiet (mine's terminal.js): a divider drag resizes once.
const RESIZE_QUIET: Duration = Duration::from_millis(30);

#[derive(Clone, PartialEq)]
pub struct Metrics {
    pub font: Font,
    /// The same with a symbol font last (text_symbol: ⏺ ⎿ ✻ … in the cell's colour, not as a colour emoji).
    pub symbol_font: Font,
    pub font_size: Pixels,
    pub cell_w: Pixels,
    pub line_h: Pixels,
    /// The scrollbar's width (BAR_W, or 0 with no scrollback).
    pub bar: f32,
    /// Where underlines go below a row's top (gpui's place for the font's: the same on every run, a fallback
    /// font's Hangul included).
    pub ul_y: Pixels,
}

impl Metrics {
    /// The font (`fonts`: installed families, the first used, the rest for characters it lacks), font_size and
    /// line_height (1.0 = mine's default spacing).
    pub fn new(window: &Window, fonts: &[String], font_size: f32, line_height: f32) -> Metrics {
        let ts = window.text_system();
        let mut font = font(fonts.first().cloned().unwrap_or_else(|| "Cascadia Mono".into()));
        if fonts.len() > 1 {
            font.fallbacks = Some(FontFallbacks::from_fonts(fonts[1..].to_vec()));
        }
        let mut symbol_font = font.clone();
        let mut rest: Vec<String> = fonts.iter().skip(1).cloned().collect();
        rest.push(SYMBOL_FONT.into());
        symbol_font.fallbacks = Some(FontFallbacks::from_fonts(rest));
        let font_size = px(font_size);
        let id = ts.resolve_font(&font);
        let cell_w = ts.advance(id, font_size, 'm').map(|s| s.width).unwrap_or(font_size * 0.6);
        let line_h = (font_size * 1.3 * line_height).round();
        let ul_y = gpui::underline_y_offset(line_h, ts.ascent(id, font_size), ts.descent(id, font_size));
        Metrics { font, symbol_font, font_size, cell_w, line_h, bar: BAR_W, ul_y }
    }

    /// The families of settings.toml's font_family (a CSS-like list) that are installed, in its order.
    pub fn installed(window: &Window, families: &str) -> Vec<String> {
        let all = window.text_system().all_font_names();
        font_list(families).into_iter().filter_map(|f| all.iter().find(|n| n.eq_ignore_ascii_case(&f)).cloned()).collect()
    }

    /// The grid that fits `w` × `h` (the terminal area of a pane card), the scrollbar's room left at the right.
    pub fn grid_for(&self, w: f32, h: f32) -> Size {
        let (cw, lh) = (f32::from(self.cell_w), f32::from(self.line_h));
        Size {
            cols: ((w - PAD_L - PAD_R - self.bar) / cw).floor().max(2.) as usize,
            rows: ((h - PAD_T - PAD_B) / lh).floor().max(1.) as usize,
        }
    }
}

/// "\"Cascadia Mono\", Consolas, monospace" → the family names, generic ones (monospace, serif ...) left out.
pub fn font_list(s: &str) -> Vec<String> {
    s.split(',')
        .map(|f| f.trim().trim_matches(|c| c == '"' || c == '\'').trim().to_string())
        .filter(|f| !f.is_empty() && !["monospace", "serif", "sans-serif", "ui-monospace", "system-ui"].contains(&f.to_ascii_lowercase().as_str()))
        .collect()
}

/// Settings the views follow (settings.toml's [terminal]; one copy shared by every pane, changed live).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewOpts {
    /// right_click = "menu" (else copy, or paste with nothing selected); Shift does the other.
    pub right_menu: bool,
    /// Ctrl+C copies while something is selected.
    pub ctrl_c_copies: bool,
    /// A mouse selection is copied when the button comes up.
    pub copy_on_select: bool,
    /// A paste with a line break asks first.
    pub confirm_paste: bool,
    pub blink: bool,
}

impl Default for ViewOpts {
    fn default() -> Self {
        ViewOpts { right_menu: false, ctrl_c_copies: true, copy_on_select: false, confirm_paste: false, blink: true }
    }
}

/// The cursor's blink, shared by the panes: only the focused pane's is drawn blinking, by the workspace's one timer.
#[derive(Default)]
pub struct Blink {
    /// The bar is drawn now.
    pub on: Cell<bool>,
    /// Typing shows it for a while (the timer leaves it on until BLINK after the last key).
    pub typed: Cell<Option<Instant>>,
}

/// How long the cursor shows and hides (xterm's 600 ms is close; mine follows xterm).
pub const BLINK: Duration = Duration::from_millis(530);

/// The size the console should get, with a generation so a superseded wait does nothing.
#[derive(Default)]
struct Sizing {
    /// The grid size laid out last.
    want: Cell<Option<(usize, usize)>>,
    generation: Cell<u64>,
    /// The first layout resizes at once (the shell starts at an estimate).
    first_done: Cell<bool>,
}

/// The scrollbar (xterm.js 6's, VS Code's scrollableElement): shown while the pointer is over the pane or the slider
/// is held, and for a moment after any scroll; it comes in over BAR_IN and goes over BAR_OUT from where it was.
#[derive(Default)]
struct Bar {
    /// Shown (or coming in), since when, and its opacity when that began.
    shown: bool,
    since: Option<Instant>,
    from: f32,
    /// Lines were scrolled off at the last frame (else it is not drawn, and it comes back fading in).
    needed: bool,
    /// The pointer over the pane, last seen (the slider may move under it).
    at: Option<gpui::Point<Pixels>>,
    /// The pointer is over the pane; over the track; over the slider.
    over: bool,
    in_track: bool,
    hot: bool,
    /// The slider held with the left button.
    drag: Option<BarDrag>,
    /// The history size and view offset at the last frame: a change is a scroll.
    seen: Option<(usize, usize)>,
    /// When it hides unless shown again before, and whether a timer waits for that.
    hide_at: Option<Instant>,
    hide_timer: bool,
}

/// A slider drag (VS Code's _sliderPointerDown): where the pointer and the slider were when it began, the scroll
/// position then and asked for now (px from the top of the history), and slider px per px scrolled.
struct BarDrag {
    x0: f32,
    y0: f32,
    slider0: f32,
    top0: f32,
    top: f32,
    ratio: f32,
}

/// The scrollbar's place: its track (window coordinates), the slider's top and length in it, slider px per px
/// scrolled, and the view's place (px from the top of the history).
struct BarGeom {
    track: Bounds<Pixels>,
    top: f32,
    len: f32,
    ratio: f32,
    pos: f32,
}

impl Bar {
    /// Its opacity at `now` (CSS transitions: linear from where it was), and whether that is still changing.
    fn opacity(&self, now: Instant) -> (f32, bool) {
        let Some(since) = self.since else { return (if self.shown { 1. } else { 0. }, false) };
        let el = now.saturating_duration_since(since).as_secs_f32();
        if self.shown {
            let k = el / BAR_IN.as_secs_f32();
            (self.from + (1. - self.from) * k.min(1.), k < 1.)
        } else {
            let k = el / BAR_OUT.as_secs_f32();
            (self.from * (1. - k.min(1.)), k < 1. && self.from > 0.)
        }
    }

    fn set_shown(&mut self, shown: bool, now: Instant) {
        if self.shown != shown {
            self.from = self.opacity(now).0;
            self.shown = shown;
            self.since = Some(now);
        }
    }
}

/// VS Code's scrollbar math (scrollbarState.ts) for a view `visible` px tall over `total` px of lines, scrolled `pos`
/// px from the top: the slider's top and length (at least BAR_MIN), and slider px per px scrolled. None when nothing
/// is scrolled off, or the track is no longer than a slider.
pub fn slider(visible: f32, total: f32, pos: f32) -> Option<(f32, f32, f32)> {
    if total <= visible || visible <= BAR_MIN {
        return None;
    }
    let len = (visible * visible / total).floor().max(BAR_MIN);
    let ratio = (visible - len) / (total - visible);
    Some(((pos.clamp(0., total - visible) * ratio).round(), len, ratio))
}

/// Enter in a pane whose shell has ended (`[종료됨 N · Enter로 닫기]`): the workspace closes it.
pub struct CloseRequest;

impl gpui::EventEmitter<CloseRequest> for TerminalView {}

/// Right click where the menu is asked for (settings' right_click = "menu", or Shift with the default): the workspace
/// shows the pane's menu at this window position.
pub struct MenuRequest(pub gpui::Point<Pixels>);

impl gpui::EventEmitter<MenuRequest> for TerminalView {}

/// A paste with a line break while confirm_multiline_paste is on: the workspace asks, then `paste_text`.
pub struct PasteRequest(pub String);

impl gpui::EventEmitter<PasteRequest> for TerminalView {}

/// Ctrl+click on a link: the workspace opens it (http and https only).
pub struct OpenLink(pub String);

impl gpui::EventEmitter<OpenLink> for TerminalView {}

/// What the user typed or pasted into the pane (an agent's state reads Enter as a request); not the terminal's own
/// replies.
pub struct Typed(pub String);

impl gpui::EventEmitter<Typed> for TerminalView {}

/// A selection made with the mouse ended (the find bar counts again: it is no longer the match it showed).
pub struct Selected;

impl gpui::EventEmitter<Selected> for TerminalView {}

pub struct TerminalView {
    pub engine: Arc<Engine>,
    focus: FocusHandle,
    m: Metrics,
    /// Where the grid was last painted (window coordinates), for turning mouse positions into cells.
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    selecting: bool,
    /// Where and when the left button went down with Alt: let go there soon after, it was a click (the typed line's
    /// cursor moves), not a drag (a block of columns).
    alt_down: Option<(GridPoint, Instant)>,
    /// A selection dragged above (negative) or below the pane: lines scrolled every DRAG_TICK, and whether the timer
    /// doing it runs (xterm.js's drag scroll in mine).
    drag_lines: i32,
    drag_timer: bool,
    /// The pointer's column then (a block selection keeps to it).
    drag_col: (Column, Side),
    /// A button held down that the program hears about (its mouse mode was on when it went down), and the cell the
    /// last report named (motion is reported once per cell).
    mouse_btns: u8,
    mouse_cell: Option<(usize, usize)>,
    /// Wheel movement not yet worth a whole line.
    scroll_rest: f32,
    /// The IME's syllable being composed, drawn at the cursor; not sent until committed.
    marked: Option<String>,
    sizing: Rc<Sizing>,
    opts: Rc<Cell<ViewOpts>>,
    blink: Rc<Blink>,
    /// The link under the pointer while Ctrl is held (underlined, Ctrl+click opens it), and where the pointer was.
    hover: Option<Link>,
    hover_pos: Option<gpui::Point<Pixels>>,
    /// The plain-address pattern, built the first time a link is looked for.
    urls: Option<alacritty_terminal::term::search::RegexSearch>,
    /// The find bar's search on this pane: matches on screen are highlighted, the selection is the current match.
    find: Option<Rc<RefCell<RegexSearch>>>,
    /// The focus last told to a program that asked to hear of it (report_focus).
    focus_told: Option<bool>,
    /// The scrollbar: shown or fading, under the pointer, held.
    bar: Bar,
}

/// xterm's mouse report for `button` (0 left, 1 middle, 2 right, 64/65 wheel, +32 motion) at a 0-based cell: SGR
/// (1006) when the program asked for it, else the classic form (UTF-8 coordinates with 1005; past column/row 223 the
/// classic form cannot say where, and nothing is sent).
pub(crate) fn mouse_report(mode: TermMode, button: u8, pressed: bool, (col, row): (usize, usize), mods: gpui::Modifiers) -> Vec<u8> {
    let mut b = u32::from(button);
    if mods.shift {
        b += 4;
    }
    if mods.alt {
        b += 8;
    }
    if mods.control {
        b += 16;
    }
    let (x, y) = (col + 1, row + 1);
    if mode.contains(TermMode::SGR_MOUSE) {
        return format!("\x1b[<{b};{x};{y}{}", if pressed { 'M' } else { 'm' }).into_bytes();
    }
    // The classic form says a release as button 3 (which one is not said); the wheel has no release.
    if !pressed {
        if button >= 64 {
            return Vec::new();
        }
        b = (b & !3) | 3;
    }
    let mut out = b"\x1b[M".to_vec();
    out.push((32 + b).min(255) as u8);
    for v in [x, y] {
        if mode.contains(TermMode::UTF8_MOUSE) {
            let Some(c) = char::from_u32(32 + v as u32) else { return Vec::new() };
            let mut buf = [0u8; 4];
            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
        } else if v > 223 {
            return Vec::new();
        } else {
            out.push((32 + v) as u8);
        }
    }
    out
}

fn hex(v: u32) -> Hsla {
    rgb(v).into()
}

impl TerminalView {
    pub fn new(engine: Arc<Engine>, m: Metrics, opts: Rc<Cell<ViewOpts>>, blink: Rc<Blink>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        // The keyboard went elsewhere mid-syllable (a click on another pane, a box): the syllable goes to this shell as
        // typed (the way a Windows box ends it when it loses the keyboard), and the IME drops its copy (gpui's panes
        // share one window, so it would type it again wherever the keyboard is now).
        cx.on_blur(&focus, window, |this, _window, cx| {
            if let Some(m) = this.marked.take() {
                nook::ime::drop_composition();
                this.commit(&m, cx);
                cx.notify();
            }
            this.report_focus(false);
        })
        .detach();
        cx.on_focus(&focus, window, |this, _window, _cx| this.report_focus(true)).detach();
        TerminalView {
            engine,
            focus,
            m,
            bounds: Rc::new(Cell::new(None)),
            selecting: false,
            alt_down: None,
            drag_lines: 0,
            drag_timer: false,
            drag_col: (Column(0), Side::Left),
            mouse_btns: 0,
            mouse_cell: None,
            scroll_rest: 0.,
            marked: None,
            sizing: Rc::default(),
            opts,
            blink,
            hover: None,
            hover_pos: None,
            urls: None,
            find: None,
            focus_told: None,
            bar: Bar::default(),
        }
    }

    /// A program that asked to hear of focus (xterm 1004) is told the keyboard came or went (ESC [ I / ESC [ O, as
    /// xterm.js does in mine): a click on another pane, the window going behind another. Once per change.
    pub fn report_focus(&mut self, on: bool) {
        let wants = self.engine.term.lock().unwrap().mode().contains(TermMode::FOCUS_IN_OUT);
        if !wants {
            self.focus_told = None;
            return;
        }
        if self.focus_told != Some(on) {
            self.focus_told = Some(on);
            self.engine.write(if on { b"\x1b[I" } else { b"\x1b[O" });
        }
    }

    /// New font, size or line height: the grid is laid out again (and the console resized after it).
    pub fn set_metrics(&mut self, m: Metrics, cx: &mut Context<Self>) {
        self.m = m;
        self.sizing.want.set(None);
        cx.notify();
    }

    /// Typing shows the cursor (the blink starts over); drawn again if it was hidden (a key with no echo).
    fn typed(&self, cx: &mut Context<Self>) {
        if !self.blink.on.replace(true) {
            cx.notify();
        }
        self.blink.typed.set(Some(Instant::now()));
    }

    /// Where cell (`line`, `col`) of the screen is drawn: its middle, in window coordinates. For smokes.
    pub fn cell_center(&self, line: usize, col: usize) -> Option<gpui::Point<Pixels>> {
        let b = self.bounds.get()?;
        let x = b.origin.x + px(PAD_L) + self.m.cell_w * (col as f32 + 0.5);
        let y = b.origin.y + px(PAD_T) + self.m.line_h * (line as f32 + 0.5);
        Some(point(x, y))
    }

    /// The find bar searching this pane (None: closed).
    pub fn set_find(&mut self, regex: Option<RegexSearch>, cx: &mut Context<Self>) {
        self.find = regex.map(|r| Rc::new(RefCell::new(r)));
        cx.notify();
    }

    pub fn has_selection(&self) -> bool {
        self.engine.term.lock().unwrap().selection.as_ref().is_some_and(|s| !s.is_empty())
    }

    /// The selected text when it is one line (the find bar starts with it).
    pub fn selected_line(&self) -> Option<String> {
        self.engine.term.lock().unwrap().selection_to_string().filter(|s| !s.is_empty() && !s.contains('\n'))
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    pub fn is_composing(&self) -> bool {
        self.marked.is_some()
    }

    /// The shell ended mid-composition: the syllable goes (the IME's later commit is dropped by `commit`).
    pub fn end_composition(&mut self) {
        self.marked = None;
    }

    /// A shortcut mid-syllable: the syllable goes to the shell as typed and the IME drops its copy (the Korean IME
    /// does not end it on Ctrl), then the shortcut runs.
    pub fn commit_composition(&mut self, cx: &mut Context<Self>) {
        if let Some(m) = self.marked.take() {
            nook::ime::drop_composition();
            self.commit(&m, cx);
        }
    }

    /// Committed text (typed, or the IME's finished syllable) to the shell.
    pub fn commit(&mut self, text: &str, cx: &mut Context<Self>) {
        self.marked = None;
        // Typing into a pane whose shell has ended sends nothing and leaves the view and selection alone.
        if text.is_empty() || self.engine.exited() {
            cx.notify();
            return;
        }
        self.to_bottom();
        self.typed(cx);
        self.engine.term.lock().unwrap().selection = None;
        self.send(text.to_string(), cx);
        cx.notify();
    }

    /// The cursor cell in window coordinates (the IME puts its candidate window there).
    fn cursor_bounds(&self, element: Bounds<Pixels>) -> Bounds<Pixels> {
        let term = self.engine.term.lock().unwrap();
        let c = term.grid().cursor.point;
        let row = c.line.0 + term.grid().display_offset() as i32;
        let x = element.origin.x + px(PAD_L) + self.m.cell_w * c.column.0 as f32;
        let y = element.origin.y + px(PAD_T) + self.m.line_h * row as f32;
        Bounds::new(point(x, y), size(self.m.cell_w * 2., self.m.line_h))
    }

    /// The cell under a window position and which half of it.
    fn cell_at(&self, pos: gpui::Point<Pixels>) -> Option<(GridPoint, Side)> {
        let b = self.bounds.get()?;
        let x = f32::from(pos.x - b.origin.x) - PAD_L;
        let y = f32::from(pos.y - b.origin.y) - PAD_T;
        let (cw, lh) = (f32::from(self.m.cell_w), f32::from(self.m.line_h));
        let term = self.engine.term.lock().unwrap();
        let (cols, rows) = (term.columns(), term.screen_lines());
        let col = (x / cw).floor().clamp(0., (cols - 1) as f32) as usize;
        let row = (y / lh).floor().clamp(0., (rows - 1) as f32) as i32;
        let mut side = if x - col as f32 * cw > cw / 2. { Side::Right } else { Side::Left };
        let offset = term.grid().display_offset() as i32;
        // While composing, the cursor's row is drawn moved right (paint_grid): map what was clicked back to its cell;
        // a click on the syllable itself is the cursor's cell.
        let mut col = col;
        if let Some(shift) = self.marked.as_deref().map(cells_of).filter(|&s| s > 0) {
            let c = term.grid().cursor.point;
            if row == c.line.0 + offset && col >= c.column.0 {
                if col < c.column.0 + shift {
                    (col, side) = (c.column.0, Side::Left);
                } else {
                    col -= shift;
                }
            }
        }
        Some((GridPoint::new(Line(row - offset), Column(col)), side))
    }

    /// The program asked for the mouse (xterm 1000/1002/1003): its mode then, unless Shift keeps the mouse here
    /// (selecting, the clipboard; Windows Terminal's way).
    fn mouse_mode(&self, shift: bool) -> Option<TermMode> {
        if shift {
            return None;
        }
        let mode = *self.engine.term.lock().unwrap().mode();
        mode.intersects(TermMode::MOUSE_MODE).then_some(mode)
    }

    /// The on-screen cell (column, row from the top, 0-based) under a window position, kept inside the grid.
    fn screen_cell(&self, pos: gpui::Point<Pixels>) -> Option<(usize, usize)> {
        let b = self.bounds.get()?;
        let x = f32::from(pos.x - b.origin.x) - PAD_L;
        let y = f32::from(pos.y - b.origin.y) - PAD_T;
        let (cw, lh) = (f32::from(self.m.cell_w), f32::from(self.m.line_h));
        let term = self.engine.term.lock().unwrap();
        let (cols, rows) = (term.columns(), term.screen_lines());
        Some(((x / cw).floor().clamp(0., (cols - 1) as f32) as usize, (y / lh).floor().clamp(0., (rows - 1) as f32) as usize))
    }

    /// Tells the program about the mouse: `button` 0 left, 1 middle, 2 right, 64/65 wheel up/down, +32 for motion.
    /// False when it could not be said (the classic form past column 223).
    fn report_mouse(&mut self, mode: TermMode, button: u8, pressed: bool, cell: (usize, usize), mods: gpui::Modifiers) -> bool {
        self.mouse_cell = Some(cell);
        let bytes = mouse_report(mode, button, pressed, cell, mods);
        !bytes.is_empty() && self.engine.write(&bytes)
    }

    /// The lowest button held that the program heard go down (drags report it).
    fn held_button(&self) -> Option<u8> {
        (0..3).find(|b| self.mouse_btns & (1 << b) != 0)
    }

    fn mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        // A hold whose let-go never came here (the button came up where this pane did not hear it) is over.
        self.bar.drag = None;
        if self.bar_down(ev.position, cx) {
            return;
        }
        // Ctrl+click on a link opens it (and selects nothing); a plain click selects as usual.
        if ev.modifiers.control {
            self.update_hover(ev.position, true, cx);
            if let Some(link) = &self.hover {
                cx.emit(OpenLink(link.uri.clone()));
                return;
            }
        }
        // The program wants the mouse (a TUI's buttons, its own selection): the click is its.
        if let Some(mode) = self.mouse_mode(ev.modifiers.shift)
            && let Some(cell) = self.screen_cell(ev.position)
        {
            // Held only if the program heard it go down.
            if self.report_mouse(mode, 0, true, cell, ev.modifiers) {
                self.mouse_btns |= 1;
            }
            return;
        }
        let Some((p, side)) = self.cell_at(ev.position) else { return };
        // Shift+click with a selection standing grows it to here (xterm.js), unless the program has the mouse: Shift
        // then starts a selection past it.
        if ev.modifiers.shift && ev.click_count == 1 {
            let mut term = self.engine.term.lock().unwrap();
            if !term.mode().intersects(TermMode::MOUSE_MODE)
                && let Some(sel) = term.selection.as_mut()
            {
                sel.update(p, side);
                drop(term);
                self.alt_down = None;
                self.selecting = true;
                cx.notify();
                return;
            }
        }
        // Alt (xterm.js, as in mine): a drag takes a block of columns; a click on the line being typed moves its cursor
        // there when the button comes up (altClickMovesCursor).
        let column = ev.modifiers.alt && !ev.modifiers.control && ev.click_count == 1;
        self.alt_down = (column && !ev.modifiers.shift).then(|| (p, Instant::now()));
        let ty = match ev.click_count {
            _ if column => SelectionType::Block,
            2 => SelectionType::Semantic,
            n if n >= 3 => SelectionType::Lines,
            _ => SelectionType::Simple,
        };
        self.engine.term.lock().unwrap().selection = Some(Selection::new(ty, p, side));
        self.selecting = true;
        cx.notify();
    }

    fn mouse_move(&mut self, ev: &MouseMoveEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.bar_pointer(ev.position, cx);
        if self.bar.drag.is_some() {
            return;
        }
        // Motion the program asked for: with a button held (1002), or any (1003); once per cell.
        let mode = *self.engine.term.lock().unwrap().mode();
        let held = self.held_button().filter(|_| ev.pressed_button.is_some());
        let wants = match held {
            Some(_) => mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION),
            None => mode.contains(TermMode::MOUSE_MOTION) && !ev.modifiers.shift,
        };
        if wants && let Some(cell) = self.screen_cell(ev.position) {
            if self.mouse_cell != Some(cell) {
                self.report_mouse(mode, held.unwrap_or(3) + 32, true, cell, ev.modifiers);
            }
            if held.is_some() {
                return;
            }
        }
        // The button was let go outside the window (no release came here): the drag is over.
        if self.selecting && ev.pressed_button != Some(MouseButton::Left) {
            self.selecting = false;
        }
        if !self.selecting || ev.pressed_button != Some(MouseButton::Left) {
            self.update_hover(ev.position, ev.modifiers.control && ev.pressed_button.is_none(), cx);
            return;
        }
        if let Some((p, side)) = self.cell_at(ev.position) {
            if let Some(sel) = self.engine.term.lock().unwrap().selection.as_mut() {
                sel.update(p, side);
            }
            cx.notify();
        }
    }

    /// Any pointer move in the window (moves outside the pane do not reach `mouse_move`): while a selection is being
    /// dragged, how far above or below the pane the pointer is sets the drag scroll speed, as xterm.js (1 line per
    /// tick at the edge, 15 from 50 px out).
    fn drag_edge(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(b) = self.bounds.get().filter(|_| self.selecting && ev.pressed_button == Some(MouseButton::Left)) else {
            self.drag_lines = 0;
            return;
        };
        let (top, bottom) = (b.origin.y, b.origin.y + b.size.height);
        let out = if ev.position.y < top {
            f32::from(ev.position.y - top)
        } else if ev.position.y > bottom {
            f32::from(ev.position.y - bottom)
        } else {
            0.
        };
        self.drag_lines = if out == 0. {
            0
        } else {
            let o = out.clamp(-DRAG_REACH, DRAG_REACH) / DRAG_REACH;
            (o.signum() + (o * (DRAG_MAX - 1.)).round()) as i32
        };
        if let Some((p, side)) = self.cell_at(ev.position) {
            self.drag_col = (p.column, side);
        }
        if self.drag_lines != 0 && !self.drag_timer {
            self.drag_timer = true;
            cx.spawn(async move |this: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                loop {
                    cx.background_executor().timer(DRAG_TICK).await;
                    if !this.update(cx, |v, cx| v.drag_tick(cx)).unwrap_or(false) {
                        break;
                    }
                }
            })
            .detach();
        }
    }

    /// One drag scroll step: the view moves `drag_lines` and the selection reaches to the edge row it went past (its
    /// end or start, as xterm.js; a block keeps its column). False once the drag is over or back inside.
    fn drag_tick(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.selecting || self.drag_lines == 0 {
            self.drag_timer = false;
            return false;
        }
        let mut term = self.engine.term.lock().unwrap();
        term.scroll_display(Scroll::Delta(-self.drag_lines));
        let (rows, last_col) = (term.screen_lines() as i32, term.last_column());
        let offset = term.grid().display_offset() as i32;
        let down = self.drag_lines > 0;
        if let Some(sel) = term.selection.as_mut() {
            let (col, side) = match (sel.ty == SelectionType::Block, down) {
                (true, _) => self.drag_col,
                (false, true) => (last_col, Side::Right),
                (false, false) => (Column(0), Side::Left),
            };
            let line = if down { rows - 1 - offset } else { -offset };
            sel.update(GridPoint::new(Line(line), col), side);
        }
        drop(term);
        cx.notify();
        true
    }

    /// The scrollbar now (None with no bar or nothing scrolled off).
    fn bar_geom(&self) -> Option<BarGeom> {
        let b = self.bounds.get().filter(|_| self.m.bar > 0.)?;
        let (rows, history, offset) = {
            let term = self.engine.term.lock().unwrap();
            (term.screen_lines(), term.grid().history_size(), term.grid().display_offset())
        };
        let lh = f32::from(self.m.line_h);
        let visible = rows as f32 * lh;
        // A held slider is where the pointer put it (the lines follow to the nearest one).
        // (until the wheel, keys or output moved the lines elsewhere: then where they are).
        let real = history.saturating_sub(offset) as f32 * lh;
        let pos = self.bar.drag.as_ref().map(|d| d.top).filter(|t| ((t / lh).round() * lh - real).abs() < 0.5).unwrap_or(real);
        let (top, len, ratio) = slider(visible, (history + rows) as f32 * lh, pos)?;
        let x = b.origin.x + b.size.width - px(PAD_R + self.m.bar);
        let track = Bounds::new(point(x, b.origin.y + px(PAD_T)), size(px(self.m.bar), px(visible)));
        Some(BarGeom { track, top, len, ratio, pos })
    }

    /// Shown again after another tab was in front: output meanwhile is no scroll to show the scrollbar for (mine's
    /// hidden xterm showed and hid its bar unseen).
    pub fn shown_again(&mut self) {
        // The pointer state too: while hidden the pane heard no leave or let-go (a slider held across a tab switch,
        // the pointer elsewhere now); a move over it shows the bar again.
        let b = &mut self.bar;
        (b.seen, b.drag, b.hide_at) = (None, None, None);
        (b.over, b.in_track, b.hot, b.at) = (false, false, false, None);
        (b.shown, b.since, b.from) = (false, None, 0.);
    }

    /// The scrollbar for smokes: its track, the slider's top and length, and its opacity now.
    pub fn bar_state(&self) -> Option<(Bounds<Pixels>, f32, f32, f32)> {
        let g = self.bar_geom()?;
        Some((g.track, g.top, g.len, self.bar.opacity(Instant::now()).0))
    }

    /// Shows the bar (a scroll, the pointer coming over, a drag) and, unless the pointer is over the pane or a drag
    /// holds it, hides it BAR_HIDE later (VS Code's _reveal / _scheduleHide).
    fn bar_reveal(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        self.bar.set_shown(true, now);
        if self.bar.over || self.bar.drag.is_some() {
            self.bar.hide_at = None;
            return;
        }
        self.bar.hide_at = Some(now + BAR_HIDE);
        if std::mem::replace(&mut self.bar.hide_timer, true) {
            return;
        }
        cx.spawn(async move |this: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
            loop {
                let wait = this
                    .update(cx, |v, cx| {
                        match v.bar.hide_at.map(|t| t.saturating_duration_since(Instant::now())) {
                            Some(d) if !d.is_zero() => return Some(d),
                            Some(_) => {
                                v.bar.hide_at = None;
                                v.bar_hide(cx);
                            }
                            None => {}
                        }
                        v.bar.hide_timer = false;
                        None
                    })
                    .ok()
                    .flatten();
                let Some(d) = wait else { break };
                cx.background_executor().timer(d).await;
            }
        })
        .detach();
    }

    /// Hides the bar (fading) unless the pointer is over the pane or a drag holds it (VS Code's _hide).
    fn bar_hide(&mut self, cx: &mut Context<Self>) {
        if !self.bar.over && self.bar.drag.is_none() {
            self.bar.set_shown(false, Instant::now());
            cx.notify();
        }
    }

    /// The pointer came over the pane or left it (VS Code's mouseover / mouseleave on the terminal).
    fn bar_over(&mut self, over: bool, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        if self.bar.over == over {
            return;
        }
        self.bar.over = over;
        if over {
            // Where it is (back on a tab with the pointer still, no move came).
            self.bar.at = Some(pos);
            self.bar_reveal(cx);
        } else {
            (self.bar.in_track, self.bar.hot, self.bar.at) = (false, false, None);
            self.bar_hide(cx);
        }
        cx.notify();
    }

    /// Whether the pointer is over the shown bar (the arrow there) and its slider (drawn lighter).
    fn bar_pointer(&mut self, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        self.bar.at = Some(pos);
        let (in_track, hot) = self.bar_hit(self.bar_geom().as_ref());
        if (in_track, hot) != (self.bar.in_track, self.bar.hot) {
            (self.bar.in_track, self.bar.hot) = (in_track, hot);
            cx.notify();
        }
    }

    /// Whether the pointer's last place is over the shown bar's track, and over its slider.
    fn bar_hit(&self, g: Option<&BarGeom>) -> (bool, bool) {
        match (g, self.bar.at) {
            (Some(g), Some(pos)) if self.bar.shown && g.track.contains(&pos) => {
                let y = f32::from(pos.y - g.track.origin.y);
                (true, y >= g.top && y < g.top + g.len)
            }
            _ => (false, false),
        }
    }

    /// The window went behind others: a held slider is let go (the button may come up where this pane does not
    /// hear it).
    pub fn window_left(&mut self, cx: &mut Context<Self>) {
        if self.bar.drag.is_some() {
            self.bar_end(cx);
        }
    }

    /// A left press on the shown bar: the slider is held; a press beside it on the track first moves the slider's
    /// middle there (VS Code's scrollbar, not by pages). True when the press was the bar's.
    fn bar_down(&mut self, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let Some(g) = self.bar_geom().filter(|_| self.bar.shown) else { return false };
        if !g.track.contains(&pos) {
            return false;
        }
        let y = f32::from(pos.y - g.track.origin.y);
        let (mut slider0, mut top0) = (g.top, g.pos);
        if y < g.top || y >= g.top + g.len {
            top0 = self.scroll_to_px(((y - g.len / 2.) / g.ratio).round());
            slider0 = (top0 * g.ratio).round();
        }
        self.bar.drag = Some(BarDrag { x0: f32::from(pos.x), y0: f32::from(pos.y), slider0, top0, top: top0, ratio: g.ratio });
        self.bar_reveal(cx);
        cx.notify();
        true
    }

    /// The held slider follows the pointer from where it began (back there while the pointer is far beside the bar).
    fn bar_drag(&mut self, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        let Some(d) = self.bar.drag.as_ref() else { return };
        let want = if (f32::from(pos.x) - d.x0).abs() > BAR_RESET {
            d.top0
        } else {
            ((d.slider0 + f32::from(pos.y) - d.y0) / d.ratio).round()
        };
        let top = self.scroll_to_px(want);
        if let Some(d) = self.bar.drag.as_mut() {
            d.top = top;
        }
        cx.notify();
    }

    fn bar_end(&mut self, cx: &mut Context<Self>) {
        if self.bar.drag.take().is_some() {
            self.bar_hide(cx);
            cx.notify();
        }
    }

    /// Scrolls the view to `want` px from the top of the history (kept within it; the nearest line, as xterm.js's
    /// viewport): the position taken.
    fn scroll_to_px(&mut self, want: f32) -> f32 {
        let lh = f32::from(self.m.line_h);
        let mut term = self.engine.term.lock().unwrap();
        let (history, offset) = (term.grid().history_size(), term.grid().display_offset());
        let want = want.clamp(0., history as f32 * lh);
        let target = history as i32 - (want / lh).round() as i32;
        if target != offset as i32 {
            term.scroll_display(Scroll::Delta(target - offset as i32));
        }
        want
    }

    /// The bar for this frame: the slider's top, length and colour (the theme's text at 20 %, 40 % under the
    /// pointer, 50 % held, times how far it has come in), or None. A scroll since the last frame shows it for a
    /// moment; frames keep coming while it fades.
    fn bar_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<(f32, f32, Hsla)> {
        if self.m.bar <= 0. {
            (self.bar.in_track, self.bar.hot, self.bar.drag) = (false, false, None);
            return None;
        }
        let now_at = {
            let term = self.engine.term.lock().unwrap();
            (term.grid().history_size(), term.grid().display_offset())
        };
        if self.bar.seen.replace(now_at).is_some_and(|s| s != now_at) {
            self.bar_reveal(cx);
        }
        let now = Instant::now();
        let Some(g) = self.bar_geom() else {
            // Nothing scrolled off: gone at once, and it comes back fading in.
            (self.bar.needed, self.bar.in_track, self.bar.hot) = (false, false, false);
            // A hold on a bar that went (scrollback cleared) is over: its ratio is no longer the lines'.
            self.bar.drag = None;
            return None;
        };
        // The slider may have moved under a still pointer (a scroll, a press on the track).
        (self.bar.in_track, self.bar.hot) = self.bar_hit(Some(&g));
        if !std::mem::replace(&mut self.bar.needed, true) {
            (self.bar.from, self.bar.since) = (0., Some(now));
        }
        let (alpha, moving) = self.bar.opacity(now);
        if moving {
            window.request_animation_frame();
        }
        let tone = if self.bar.drag.is_some() {
            0.5
        } else if self.bar.hot {
            0.4
        } else {
            0.2
        };
        let mut c: Hsla = rgb(colors::term().foreground).into();
        c.a = alpha * tone;
        (alpha > 0.).then_some((g.top, g.len, c))
    }

    fn mouse_up(&mut self, ev: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if ev.button == MouseButton::Left && self.bar.drag.is_some() {
            self.bar_end(cx);
            // The slider may have moved under the pointer (a press on the track).
            self.bar_pointer(ev.position, cx);
            return;
        }
        // A button the program heard go down hears it come up (wherever that is), while it still wants the mouse.
        let b = match ev.button {
            MouseButton::Left => 0,
            MouseButton::Middle => 1,
            MouseButton::Right => 2,
            _ => return,
        };
        if self.mouse_btns & (1 << b) != 0 {
            self.mouse_btns &= !(1 << b);
            let mode = *self.engine.term.lock().unwrap().mode();
            if mode.intersects(TermMode::MOUSE_MODE)
                && let Some(cell) = self.screen_cell(ev.position)
            {
                self.report_mouse(mode, b, false, cell, ev.modifiers);
            }
            return;
        }
        if b != 0 {
            return;
        }
        let was = std::mem::replace(&mut self.selecting, false);
        let alt = self.alt_down.take();
        // Let go outside the pane (moves over another pane do not reach this one): the selection ends at the edge
        // nearest to where the button came up.
        if was
            && let Some((p, side)) = self.cell_at(ev.position)
            && let Some(sel) = self.engine.term.lock().unwrap().selection.as_mut()
        {
            sel.update(p, side);
        }
        let mut term = self.engine.term.lock().unwrap();
        // An Alt+click (up within half a second, one character taken at most, as xterm.js): as many left or right
        // arrows as characters between the cursor and the cell, on the line being typed only.
        if was
            && let Some((p, at)) = alt
            && at.elapsed() < ALT_CLICK
            && term.selection_to_string().is_none_or(|s| s.chars().count() <= 1)
        {
            term.selection = None;
            let keys = arrows_between(&term, p);
            drop(term);
            if let Some(keys) = keys {
                self.send_raw(&keys, cx);
            }
            cx.emit(Selected);
            cx.notify();
            return;
        }
        if term.selection.as_ref().is_some_and(|s| s.is_empty()) {
            term.selection = None;
        }
        // copy_on_select: a selection made with the mouse goes to the clipboard, if it holds more than blanks.
        let copy = (was && self.opts.get().copy_on_select).then(|| term.selection_to_string()).flatten().filter(|s| !s.trim().is_empty());
        drop(term);
        if was {
            cx.emit(Selected);
        }
        if let Some(text) = copy {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        cx.notify();
    }

    /// The link under `pos` while Ctrl is held, redrawn when it changes.
    fn update_hover(&mut self, pos: gpui::Point<Pixels>, ctrl: bool, cx: &mut Context<Self>) {
        self.hover_pos = ctrl.then_some(pos);
        let link = ctrl.then(|| self.cell_strictly_at(pos)).flatten().and_then(|at| self.link_at(at));
        if link != self.hover {
            self.hover = link;
            cx.notify();
        }
    }

    fn link_at(&mut self, at: GridPoint) -> Option<Link> {
        let urls = self.urls.get_or_insert_with(links::url_regex);
        let evicted = self.engine.evicted.load(std::sync::atomic::Ordering::Acquire);
        links::link_at(&self.engine.term.lock().unwrap(), urls, at, evicted)
    }

    /// The screen changed under a link being pointed at (output, scrolling, a reset): look again under the pointer
    /// (the cell there may now be another one).
    pub fn refresh_hover(&mut self, window: &Window, cx: &mut Context<Self>) {
        // Ctrl held over the pane (the link may also come back under the pointer, scrolled back into place). Ctrl let
        // go meanwhile (an unfocused pane does not hear it): nothing is underlined any more.
        if self.hover_pos.is_none() {
            return;
        }
        if !window.modifiers().control {
            self.hover_pos = None;
            if self.hover.take().is_some() {
                cx.notify();
            }
            return;
        }
        let link = self.hover_pos.and_then(|p| self.cell_strictly_at(p)).and_then(|at| self.link_at(at));
        if link != self.hover {
            self.hover = link;
            cx.notify();
        }
    }

    /// The cell exactly under a window position: None over the padding around the grid (a link next to it must not
    /// open; selecting clamps instead, `cell_at`).
    fn cell_strictly_at(&self, pos: gpui::Point<Pixels>) -> Option<GridPoint> {
        let b = self.bounds.get()?;
        let x = f32::from(pos.x - b.origin.x) - PAD_L;
        let y = f32::from(pos.y - b.origin.y) - PAD_T;
        let (cw, lh) = (f32::from(self.m.cell_w), f32::from(self.m.line_h));
        let term = self.engine.term.lock().unwrap();
        let (cols, rows) = (term.columns() as f32, term.screen_lines() as f32);
        if x < 0. || y < 0. || x >= cols * cw || y >= rows * lh || self.marked.is_some() {
            return None;
        }
        let offset = term.grid().display_offset() as i32;
        Some(GridPoint::new(Line((y / lh) as i32 - offset), Column((x / cw) as usize)))
    }

    fn modifiers(&mut self, ev: &ModifiersChangedEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.update_hover(window.mouse_position(), ev.modifiers.control, cx);
    }

    /// Right click: copy when something is selected, else paste (Windows Terminal's default); or the pane's menu.
    fn right_click(&mut self, ev: &MouseDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        // The program wants the mouse: the right button is its too (Shift+right still copies, pastes or opens the menu).
        if let Some(mode) = self.mouse_mode(ev.modifiers.shift)
            && let Some(cell) = self.screen_cell(ev.position)
        {
            if self.report_mouse(mode, 2, true, cell, ev.modifiers) {
                self.mouse_btns |= 1 << 2;
            }
            return;
        }
        if self.opts.get().right_menu != ev.modifiers.shift {
            cx.emit(MenuRequest(ev.position));
            return;
        }
        if !self.copy(cx) {
            self.paste(cx);
        }
    }

    fn scroll(&mut self, ev: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let lh = f32::from(self.m.line_h);
        self.scroll_rest += f32::from(ev.delta.pixel_delta(self.m.line_h).y) / lh;
        let lines = self.scroll_rest.trunc();
        if lines != 0. {
            self.scroll_rest -= lines;
            let mode = *self.engine.term.lock().unwrap().mode();
            // The program wants the mouse: the wheel is its (a report per line).
            if let Some(mode) = self.mouse_mode(ev.modifiers.shift).filter(|_| mode.intersects(TermMode::MOUSE_MODE))
                && let Some(cell) = self.screen_cell(ev.position)
            {
                let button = if lines > 0. { 64 } else { 65 };
                for _ in 0..(lines.abs() as usize).min(30) {
                    self.report_mouse(mode, button, true, cell, ev.modifiers);
                }
                return;
            }
            // A full-screen program without the mouse (less, an editor, alternate scroll on): arrow keys.
            if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) && !ev.modifiers.shift {
                let key: &[u8] = match (lines > 0., mode.contains(TermMode::APP_CURSOR)) {
                    (true, true) => b"\x1bOA",
                    (true, false) => b"\x1b[A",
                    (false, true) => b"\x1bOB",
                    (false, false) => b"\x1b[B",
                };
                let n = (lines.abs() as usize).min(30);
                self.engine.write(&key.repeat(n));
                return;
            }
            // Alt: five times as fast (xterm.js's fastScrollModifier, mine).
            let lines = if ev.modifiers.alt { lines * 5. } else { lines };
            self.engine.term.lock().unwrap().scroll_display(Scroll::Delta(lines as i32));
            self.refresh_hover(window, cx);
            cx.notify();
        }
    }

    /// Copies the selection and clears it. False if nothing was selected.
    pub fn copy(&mut self, cx: &mut Context<Self>) -> bool {
        let mut term = self.engine.term.lock().unwrap();
        let text = term.selection_to_string().filter(|s| !s.is_empty());
        let Some(text) = text else { return false };
        term.selection = None;
        drop(term);
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        cx.notify();
        true
    }

    /// Pastes the clipboard: escape codes taken out (mine's ui/text.js); a line break asks first when
    /// confirm_multiline_paste is on. Not text (a picture): a plain Ctrl+V, so a program that reads the clipboard
    /// itself (Claude Code takes pictures) gets it (mine).
    pub fn paste(&mut self, cx: &mut Context<Self>) {
        if self.engine.exited() {
            return;
        }
        let item = cx.read_from_clipboard();
        let Some(text) = item.as_ref().and_then(|c| c.text()) else {
            self.to_bottom();
            self.typed(cx);
            self.engine.term.lock().unwrap().selection = None;
            // An agent counts a picture as something to send; an empty clipboard is not.
            if item.is_some_and(|c| c.entries().iter().any(|e| matches!(e, gpui::ClipboardEntry::Image(_)))) {
                self.send("\x16".into(), cx);
            } else {
                self.engine.write(b"\x16");
            }
            return;
        };
        let clean = text::sanitize_paste(&text);
        if self.opts.get().confirm_paste && text::runs_on_paste(&clean) {
            cx.emit(PasteRequest(clean));
            return;
        }
        self.paste_text(&clean, cx);
    }

    /// Writes already-clean text as a paste: line ends as Enter, bracketed when the program asked for it.
    pub fn paste_text(&mut self, clean: &str, cx: &mut Context<Self>) {
        if self.engine.exited() {
            return;
        }
        let clean = clean.replace("\r\n", "\r").replace('\n', "\r");
        let bracketed = self.engine.term.lock().unwrap().mode().contains(TermMode::BRACKETED_PASTE);
        let bytes = if bracketed { format!("\x1b[200~{clean}\x1b[201~") } else { clean };
        self.to_bottom();
        // As typing does: a selection left from before (scrolled away now) must not turn the next Ctrl+C into a copy.
        self.engine.term.lock().unwrap().selection = None;
        self.typed(cx);
        self.send(bytes, cx);
    }

    /// Sends what the user typed, pasted or dropped; an agent hears of it only when the program took it.
    pub fn send(&mut self, text: String, cx: &mut Context<Self>) {
        self.send_raw(text.as_bytes(), cx);
    }

    fn send_raw(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        if self.engine.write(bytes) {
            cx.emit(Typed(String::from_utf8_lossy(bytes).into_owned()));
        }
    }

    /// Scrollback by page or to an end (keymap actions).
    pub fn scroll_by(&mut self, s: Scroll, window: &Window, cx: &mut Context<Self>) {
        self.engine.term.lock().unwrap().scroll_display(s);
        self.refresh_hover(window, cx);
        cx.notify();
    }

    fn to_bottom(&self) {
        let mut term = self.engine.term.lock().unwrap();
        if term.grid().display_offset() != 0 {
            term.scroll_display(Scroll::Bottom);
        }
    }

    fn key(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        let m = &k.modifiers;
        // The shell is gone: Enter closes the pane once its last output is on screen; copy and scrollback still work
        // below, nothing is sent.
        let ended = self.engine.exited();
        if ended && k.key == "enter" && !m.control && !m.alt && !m.shift {
            if self.engine.ended() {
                cx.emit(CloseRequest);
            }
            cx.stop_propagation();
            return;
        }
        // Copy, paste and scrolling keys are the keymap's (settings.toml [keys]); only mine's smart Ctrl+C lives
        // here: with ctrl_c_copies on, Ctrl+C copies while something is selected (even blank cells: a visible
        // selection must not turn into an interrupt) and clears it.
        // Not with Alt: Ctrl+Alt is AltGr, which types characters on some layouts.
        // A syllable being composed: the IME owns the keys; nothing is encoded for the shell (Ctrl+Shift+C there must
        // not become an interrupt; Astra 12/14) — but a Ctrl chord ends the syllable where it is and goes on as it
        // would without one (the text boxes do the same).
        if self.marked.is_some() {
            if !(m.control && !m.alt) || k.key.is_empty() {
                return;
            }
            self.commit_composition(cx);
        }
        if m.control && !m.alt && !m.shift && k.key == "c" && self.opts.get().ctrl_c_copies && self.has_selection() {
            self.copy(cx);
            self.engine.term.lock().unwrap().selection = None;
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if ended {
            return;
        }
        let app_cursor = self.engine.term.lock().unwrap().mode().contains(TermMode::APP_CURSOR);
        if let Some(bytes) = keys::encode(k, app_cursor) {
            self.to_bottom();
            self.typed(cx);
            self.engine.term.lock().unwrap().selection = None;
            self.send_raw(&bytes, cx);
            cx.stop_propagation();
        }
    }
}

/// Drag scroll (xterm.js's DRAG_SCROLL_*): a step every 50 ms, up to 15 lines once the pointer is 50 px out.
const DRAG_TICK: Duration = Duration::from_millis(50);
const DRAG_REACH: f32 = 50.;
const DRAG_MAX: f32 = 15.;

/// Longest press that is still an Alt+click (xterm.js's ALT_CLICK_MOVE_CURSOR_TIME).
const ALT_CLICK: Duration = Duration::from_millis(500);

/// The scrollbar (VS Code's scrollableElement and scrollbarState, xterm.css): a slider at least 20 px long; hidden
/// 500 ms after a scroll unless the pointer is over the pane; in over 100 ms, out over 800 ms; a slider drag with the
/// pointer more than 140 px beside the bar goes back to where it began (on Windows).
const BAR_MIN: f32 = 20.;
const BAR_HIDE: Duration = Duration::from_millis(500);
const BAR_IN: Duration = Duration::from_millis(100);
const BAR_OUT: Duration = Duration::from_millis(800);
const BAR_RESET: f32 = 140.;

/// The arrow keys that move a shell's cursor to `target` on the line being typed (its row, and rows it wraps on to),
/// one per character (a wide one is one press); None off that line, on the alternate screen, scrolled back, or there.
fn arrows_between<T>(term: &alacritty_terminal::Term<T>, target: GridPoint) -> Option<Vec<u8>> {
    use alacritty_terminal::index::Boundary;
    if term.mode().contains(TermMode::ALT_SCREEN) || term.grid().display_offset() != 0 {
        return None;
    }
    let cursor = term.grid().cursor.point;
    let (a, b) = if target < cursor { (target, cursor) } else { (cursor, target) };
    // Rows between must be one line wrapped on (a click on an earlier command's line does nothing).
    let last = term.last_column();
    for line in a.line.0..b.line.0 {
        if !term.grid()[Line(line)][last].flags.contains(Flags::WRAPLINE) {
            return None;
        }
    }
    let mut n = 0usize;
    let mut pt = a;
    while pt < b && n < 1000 {
        if !term.grid()[pt].flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
            n += 1;
        }
        let next = pt.add(term, Boundary::Grid, 1);
        if next == pt {
            break;
        }
        pt = next;
    }
    if n == 0 {
        return None;
    }
    let app = term.mode().contains(TermMode::APP_CURSOR);
    let key = match (target > cursor, app) {
        (true, false) => "\x1b[C",
        (true, true) => "\x1bOC",
        (false, false) => "\x1b[D",
        (false, true) => "\x1bOD",
    };
    Some(key.repeat(n).into_bytes())
}

/// Windows' monochrome symbol font (every symbol a terminal program prints, in the cell's colour).
const SYMBOL_FONT: &str = "Segoe UI Symbol";

/// A symbol whose usual look is text (⏺ ⎿ ✻ ✗ ↻ ⚠ …, U+2100–2BFF less the ones shown as emoji by default, and not
/// asked for as emoji with U+FE0F): drawn from the terminal's font, else the symbol font, in the cell's colour — not as
/// a colour emoji from Windows' own fallback, which drops the colour a program gave it (Claude Code's ⏺ is green, red
/// or plain by what it marks). Browsers (mine) and Windows Terminal draw these as text too.
pub fn text_symbol(c: char, marks: Option<&[char]>) -> bool {
    let u = c as u32;
    if !(0x2100..=0x2BFF).contains(&u) || marks.is_some_and(|m| m.contains(&'\u{FE0F}')) {
        return false;
    }
    // Emoji_Presentation=Yes in this range (Unicode emoji-data): these stay colour emoji.
    !matches!(u,
        0x231A..=0x231B | 0x23E9..=0x23EC | 0x23F0 | 0x23F3 | 0x25FD..=0x25FE | 0x2614..=0x2615 | 0x2648..=0x2653 | 0x267F
        | 0x2693 | 0x26A1 | 0x26AA..=0x26AB | 0x26BD..=0x26BE | 0x26C4..=0x26C5 | 0x26CE | 0x26D4 | 0x26EA | 0x26F2..=0x26F3
        | 0x26F5 | 0x26FA | 0x26FD | 0x2705 | 0x270A..=0x270B | 0x2728 | 0x274C | 0x274E | 0x2753..=0x2755 | 0x2757
        | 0x2795..=0x2797 | 0x27B0 | 0x27BF | 0x2B1B..=0x2B1C | 0x2B50 | 0x2B55)
}

/// A run of cells in one row drawn with one style; each glyph is forced onto its cell width. A wide glyph is a batch
/// of its own, centered on its two cells.
struct Batch {
    x: Pixels,
    y: Pixels,
    text: String,
    /// Colour, bold, italic, underline and its own colour, strikethrough, a text symbol (text_symbol).
    style: (Hsla, bool, bool, Ul, Option<Hsla>, bool, bool),
    start_col: usize,
    end_col: usize,
    row: i32,
    wide: bool,
    /// The grid's origin (x and y are its column and row from it).
    origin: gpui::Point<Pixels>,
}

/// The screen rows a find match covers (`offset`: the view's), each with its first and last column: a match that
/// wraps takes the rest of its first row and the start of its last, as xterm.js's search decorations; a wide
/// character at its end takes both cells.
fn match_rows(m: &alacritty_terminal::term::search::Match, offset: i32, rows: i32, cols: usize, wide_end: bool) -> Vec<(i32, usize, usize)> {
    let (first, last) = (m.start().line.0 + offset, m.end().line.0 + offset);
    (first.max(0)..=last.min(rows - 1))
        .map(|row| {
            let c0 = if row == first { m.start().column.0 } else { 0 };
            let c1 = if row == last { (m.end().column.0 + usize::from(wide_end)).min(cols - 1) } else { cols - 1 };
            (row, c0, c1)
        })
        .collect()
}

/// Dim text (SGR 2): its colour at half strength (xterm.js's DIM_OPACITY in mine).
const DIM: f32 = 0.5;

/// The underline a cell asks for (SGR 4, 4:2 to 4:5, 21; xterm.js draws each kind in mine); a link under the
/// pointer with Ctrl held gets a plain one.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Ul {
    None,
    Single,
    Double,
    Curly,
    Dotted,
    Dashed,
}

fn underline_of(flags: Flags, link: bool) -> Ul {
    if flags.contains(Flags::UNDERCURL) {
        Ul::Curly
    } else if flags.contains(Flags::DOUBLE_UNDERLINE) {
        Ul::Double
    } else if flags.contains(Flags::DOTTED_UNDERLINE) {
        Ul::Dotted
    } else if flags.contains(Flags::DASHED_UNDERLINE) {
        Ul::Dashed
    } else if flags.contains(Flags::UNDERLINE) || link {
        Ul::Single
    } else {
        Ul::None
    }
}

/// `v` in device pixels, rounded as gpui snaps quads (half toward zero).
fn device(v: Pixels, scale: f32) -> f32 {
    let x = f32::from(v) * scale;
    (x.abs() - 0.5).ceil().copysign(x)
}

/// xterm.js's underline thickness in device pixels: one per 15 px of font, at least one.
fn underline_width(font_size: Pixels, scale: f32) -> f32 {
    (f32::from(font_size) * scale / 15.).floor().max(1.)
}

fn paint_text(b: Batch, m: &Metrics, window: &mut Window, cx: &mut App) {
    let (fg, bold, italic, ul, ul_color, strike, symbol) = b.style;
    let ul_fg = ul_color.unwrap_or(fg);
    let run = TextRun {
        len: b.text.len(),
        font: Font {
            weight: if bold { FontWeight::BOLD } else { FontWeight::NORMAL },
            style: if italic { FontStyle::Italic } else { FontStyle::Normal },
            ..if symbol { m.symbol_font.clone() } else { m.font.clone() }
        },
        color: fg,
        background_color: None,
        underline: None,
        strikethrough: strike.then(|| StrikethroughStyle { thickness: px(1.), color: Some(fg) }),
    };
    let line = window.text_system().shape_line(b.text.into(), m.font_size, &[run], (!b.wide).then_some(m.cell_w));
    // A wide glyph (Hangul from the fallback font) sits centered on its two cells, not against the left one.
    let x = if b.wide { b.x + ((m.cell_w * 2. - line.width) / 2.).max(px(0.)) } else { b.x };
    let _ = line.paint(point(x, b.y), m.line_h, TextAlign::Left, None, window, cx);
    // Underlines over the cells the text takes (not its glyphs' width: a wide Hangul or a fallback font's run is
    // underlined whole and joined to the next), `lw` thick, as xterm.js's TextureAtlas: plain; wavy; two lines 2 lw
    // apart; dots lw long and lw apart in step along the row; per cell a dash over 60 %, a gap over 30 % and the
    // last 10 % on (it joins the next cell's dash).
    if ul != Ul::None {
        // In whole device pixels, rounded as gpui rounds the cells' backgrounds (half toward zero), from the grid's
        // origin by whole columns and rows: a batch's right edge is the next one's left to the bit, so they meet
        // without a gap or an overlap, and the lines stay in their row.
        let s = window.scale_factor();
        let dev = |v: Pixels| device(v, s);
        let lw = underline_width(m.font_size, s);
        let cells = if b.wide { 2 } else { b.end_col.saturating_sub(b.start_col) };
        let col_x = |c: usize| dev(b.origin.x + m.cell_w * c as f32);
        let (l, r) = (col_x(b.start_col), col_x(b.start_col + cells));
        // A tall font's place with a thick (double or wavy) line would reach the next row: kept above it.
        let tall = if matches!(ul, Ul::Double | Ul::Curly) { 3. } else { 1. };
        let row_bottom = dev(b.origin.y + m.line_h * (b.row + 1) as f32);
        let y = dev(b.origin.y + m.line_h * b.row as f32 + m.ul_y).min(row_bottom - lw * tall);
        let put = |window: &mut Window, x0: f32, y0: f32, len: f32| {
            window.paint_quad(fill(Bounds::new(point(px(x0 / s), px(y0 / s)), size(px(len / s), px(lw / s))), ul_fg));
        };
        match ul {
            Ul::Single => put(window, l, y, r - l),
            Ul::Curly => {
                let style = UnderlineStyle { thickness: px(lw / s), color: Some(ul_fg), wavy: true };
                window.paint_underline(point(px(l / s), px(y / s)), px((r - l) / s), &style);
            }
            Ul::Double => {
                put(window, l, y, r - l);
                put(window, l, y + lw * 2., r - l);
            }
            Ul::Dotted => {
                // Dots lw long every 2 lw along the row, counted from the grid's left edge.
                let grid = dev(b.origin.x);
                let mut at = grid + ((l - grid) / (lw * 2.)).floor() * lw * 2.;
                while at < r {
                    let (a, e) = (at.max(l), (at + lw).min(r));
                    if e > a {
                        put(window, a, y, e - a);
                    }
                    at += lw * 2.;
                }
            }
            _ => {
                for c in b.start_col..b.start_col + cells {
                    let (cl, cr) = (col_x(c), col_x(c + 1));
                    let (dash, gap) = (((cr - cl) * 0.6).floor(), ((cr - cl) * 0.3).floor());
                    put(window, cl, y, dash);
                    put(window, cl + dash + gap, y, cr - cl - dash - gap);
                }
            }
        }
    }
}

/// What the view adds to the grid: focus (cursor style), the syllable being composed, the find bar's search.
struct Overlay<'a> {
    focused: bool,
    /// The cursor is drawn this frame (off half the time while it blinks).
    cursor_on: bool,
    marked: Option<&'a str>,
    find: Option<&'a RefCell<RegexSearch>>,
    /// The link under the pointer with Ctrl held: underlined.
    link: Option<&'a alacritty_terminal::term::search::Match>,
}

/// Grids painted so far, all panes (smokes: a theme change draws each visible pane once).
pub static PAINTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn paint_grid(engine: &Engine, m: &Metrics, o: Overlay, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    PAINTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let Overlay { focused, cursor_on, marked, find, link } = o;
    let origin = bounds.origin + point(px(PAD_L), px(PAD_T));
    let scale = window.scale_factor();
    // The theme's terminal colours, once per frame.
    let tp = colors::term();
    // Read the grid into quads and text batches under the lock, then paint without it (Astra 12/12: the parser waited
    // through every quad submission).
    let mut quads: Vec<(Bounds<Pixels>, Hsla)> = Vec::new();
    let mut batches: Vec<Batch> = Vec::new();
    // Box drawing and block elements, drawn as shapes filling their cells (box_glyphs.rs).
    let mut shapes: Vec<(crate::box_glyphs::Glyph, Bounds<Pixels>, Hsla)> = Vec::new();
    // The find matches' outlines, over everything (xterm.js's decorations sit above its canvas).
    let mut outlines: Vec<(Bounds<Pixels>, Hsla)> = Vec::new();
    let (cursor_at, cursor_shape, block, cols, cursor_color, cursor_wide) = {
        let term = engine.term.lock().unwrap();
        let cols = term.columns();
        // The find bar's matches on screen, in order, walked alongside the cells (they come row by row too).
        let matches = find.map(|f| crate::search::visible(&term, &mut f.borrow_mut())).unwrap_or_default();
        let mut next_match = 0;
        let content = term.renderable_content();
        let offset = content.display_offset as i32;
        let (colors_, sel, cursor, mode) = (content.colors, content.selection, content.cursor, content.mode);
        let _ = mode;
        // The selection is the find's current match only when it is one of the matches (one made by hand is not).
        let sel_is_match = sel.is_some_and(|s| {
            matches.iter().any(|m| *m.start() == s.start && *m.end() == s.end)
                || (matches.len() >= crate::search::MAX_MATCHES
                    // Only a selection on screen is drawn as one (one far off would be searched up to every frame).
                    && s.end >= GridPoint::new(Line(-offset), Column(0))
                    && s.start <= GridPoint::new(Line(term.screen_lines() as i32 - 1 - offset), term.last_column())
                    && find.zip(matches.last()).is_some_and(|(f, last)| crate::search::is_match_after(&term, &mut f.borrow_mut(), *last.end(), s.start, s.end)))
        });
        // While a syllable is being composed, the rest of the cursor's row is drawn moved right by its width, as
        // Windows Terminal does: the syllable no longer hides the character after the cursor (user 12/13: 가나다라
        // with the cursor before 다 showed 가나ㄱ라 while typing ㄱ).
        let shift = marked.filter(|t| !t.is_empty()).map_or(0, cells_of);
        let cur = (cursor.point.line.0 + offset, cursor.point.column.0);
        // The default background a program may have set (OSC 11), else the card's (mine's): painted only when set.
        let default_bg = colors::resolve(Color::Named(NamedColor::Background), colors_, &tp);
        // The cursor's colour: a program's own (OSC 12) over the theme's.
        let cursor_color = colors::resolve(Color::Named(NamedColor::Cursor), colors_, &tp);
        if colors_[NamedColor::Background].is_some() {
            quads.push((bounds, default_bg));
        }
        // The block covers the cell it is on only when a program asks for it; the default is a bar between cells,
        // so it is plain which character Backspace (left of it) and Delete (right of it) remove (user 12/11).
        let block = focused && cursor_on && marked.is_none() && cursor.shape == CursorShape::Block;
        for item in content.display_iter {
            let cell = &item.cell;
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) || cell.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            let row = item.point.line.0 + offset;
            let wide = cell.flags.contains(Flags::WIDE_CHAR);
            let col = shifted(row, item.point.column.0, cur, shift);
            if col + if wide { 2 } else { 1 } > cols {
                // Pushed past the right edge while composing.
                continue;
            }
            let bold = cell.flags.contains(Flags::BOLD);
            let mut fg = colors::resolve(cell.fg, colors_, &tp);
            let mut bg = (!colors::is_default_bg(cell.bg)).then(|| colors::resolve(cell.bg, colors_, &tp));
            if cell.flags.contains(Flags::INVERSE) {
                let back = bg.unwrap_or(default_bg);
                bg = Some(fg);
                fg = back;
            }
            let selected = sel.is_some_and(|s| s.contains(item.point));
            // Dim text, but not under the selection (xterm.js draws selected text at full strength).
            if cell.flags.contains(Flags::DIM) && !selected {
                fg = fg.opacity(DIM);
            }
            while matches.get(next_match).is_some_and(|r| *r.end() < item.point) {
                next_match += 1;
            }
            if matches.get(next_match).is_some_and(|r| *r.start() <= item.point) {
                bg = Some(hex(tp.find_match));
            }
            if selected {
                // With the find bar open the selection is its current match.
                bg = Some(hex(if sel_is_match { tp.find_active } else { tp.selection }));
            }
            if block && item.point == cursor.point {
                bg = Some(cursor_color);
                fg = colors::readable_on(cursor_color, hex(tp.cursor_accent));
            }
            let x = origin.x + m.cell_w * col as f32;
            let y = origin.y + m.line_h * row as f32;
            let w = m.cell_w * if wide { 2. } else { 1. };
            if let Some(b) = bg {
                // Its edges are the grid's column and row lines (origin + whole cells), the same numbers the next
                // cell and the underlines start from: no pixel gap or overlap between them at any scale.
                let (right, bottom) = (origin.x + m.cell_w * (col + if wide { 2 } else { 1 }) as f32, origin.y + m.line_h * (row + 1) as f32);
                quads.push((Bounds::from_corners(point(x, y), point(right, bottom)), b));
            }
            // Hidden text (SGR 8): nothing over its background, no line either (xterm.js skips the glyph).
            if cell.flags.contains(Flags::HIDDEN) {
                continue;
            }
            let c = cell.c;
            let marks = cell.zerowidth();
            // A plain space draws nothing, unless it carries a combining mark or a line.
            if c == ' ' && marks.is_none() && !cell.flags.intersects(Flags::ALL_UNDERLINES | Flags::STRIKEOUT) {
                continue;
            }
            if !wide && marks.is_none() && let Some(g) = crate::box_glyphs::glyph(c) {
                shapes.push((g, Bounds::new(point(x, y), size(w, m.line_h)), fg));
                continue;
            }
            let ul = underline_of(cell.flags, link.is_some_and(|r| r.contains(&item.point)));
            // A program's own underline colour (SGR 58), else the text's.
            let ul_color = cell.underline_color().filter(|_| ul != Ul::None).map(|u| colors::resolve(u, colors_, &tp));
            let style = (fg, bold, cell.flags.contains(Flags::ITALIC), ul, ul_color, cell.flags.contains(Flags::STRIKEOUT), text_symbol(c, marks));
            let joins = !wide && batches.last().is_some_and(|b| !b.wide && b.row == row && b.end_col == col && b.style == style);
            if !joins {
                batches.push(Batch { x, y, text: String::new(), style, start_col: col, end_col: col, row, wide, origin });
            }
            let b = batches.last_mut().unwrap();
            b.text.push(c);
            if let Some(extra) = marks {
                b.text.extend(extra);
            }
            b.end_col = col + 1;
        }
        // Each find match's rows get mine's outline (xterm.js search decorations: 1 px just outside them; in the dark
        // tone only the current match's shows apart from its colour).
        let rows = term.screen_lines() as i32;
        let current = sel.filter(|_| sel_is_match).map(|s| s.start..=s.end).filter(|r| !matches.contains(r));
        // The current match's outline goes last, over its neighbours' (xterm.js adds its decoration after theirs).
        let mut current_outline = Vec::new();
        for mt in matches.iter().chain(current.iter()) {
            let active = sel_is_match && sel.is_some_and(|s| s.start == *mt.start() && s.end == *mt.end());
            let color = hex(if active { tp.find_active_border } else { tp.find_match_border });
            let wide_end = term.grid()[*mt.end()].flags.contains(Flags::WIDE_CHAR);
            for (row, c0, c1) in match_rows(mt, offset, rows, cols, wide_end) {
                // Pushed right while composing: kept to the grid (not over the scrollbar).
                let (c0, c1) = (shifted(row, c0, cur, shift), shifted(row, c1, cur, shift).min(cols - 1));
                if c0 >= cols {
                    continue;
                }
                // From the grid's column and row lines, as the cells' backgrounds: the outline meets its match's
                // background at any scale.
                // In device pixels (a long edge's width would lose the last bit on its way through gpui's bounds).
                let s = scale;
                let (l, r) = (device(origin.x + m.cell_w * c0 as f32, s), device(origin.x + m.cell_w * (c1 + 1) as f32, s));
                let (t, btm) = (device(origin.y + m.line_h * row as f32, s), device(origin.y + m.line_h * (row + 1) as f32, s));
                let one = s.round().max(1.);
                let rect = |x0: f32, y0: f32, x1: f32, y1: f32| Bounds::new(point(px(x0 / s), px(y0 / s)), size(px((x1 - x0) / s), px((y1 - y0) / s)));
                let to = if active { &mut current_outline } else { &mut outlines };
                to.push((rect(l - one, t - one, r + one, t), color));
                to.push((rect(l - one, btm, r + one, btm + one), color));
                to.push((rect(l - one, t, l, btm), color));
                to.push((rect(r, t, r + one, btm), color));
            }
        }
        outlines.append(&mut current_outline);
        let cursor_wide = term.grid()[cursor.point].flags.contains(Flags::WIDE_CHAR);
        ((cursor.point.line.0 + offset, cursor.point.column.0), cursor.shape, block, cols, cursor_color, cursor_wide)
    };
    for (b, color) in quads {
        window.paint_quad(fill(b, color));
    }
    for (g, b, color) in shapes {
        crate::box_glyphs::paint(g, b, color, window);
    }
    for b in batches {
        paint_text(b, m, window, cx);
    }
    // Not over the scrollbar's place (a match at the last column, or pushed there while composing).
    let bar_x = if m.bar > 0. { bounds.origin.x + bounds.size.width - px(PAD_R + m.bar) } else { bounds.origin.x + bounds.size.width };
    for (b, color) in outlines {
        let w = b.size.width.min(bar_x - b.origin.x);
        if w > px(0.) {
            window.paint_quad(fill(Bounds::new(b.origin, size(w, b.size.height)), color));
        }
    }
    // Bar or underline over the text, as xterm.js's webgl cursor in mine: the bar 2 px (cursorWidth 2), the underline
    // 1 px under the whole character; unfocused, the same bar whatever the program asked for (cursorInactiveStyle
    // "bar"), steady.
    if marked.is_none() && cursor_on && cursor_shape != CursorShape::Hidden && !block && cursor_at.0 >= 0 {
        let x = origin.x + m.cell_w * cursor_at.1 as f32;
        let y = origin.y + m.line_h * cursor_at.0 as f32;
        let color = cursor_color;
        if focused && cursor_shape == CursorShape::Underline {
            let w = m.cell_w * if cursor_wide { 2. } else { 1. };
            window.paint_quad(fill(Bounds::new(point(x, y + m.line_h - px(1.)), size(w, px(1.))), color));
        } else {
            window.paint_quad(fill(Bounds::new(point(x, y), size(px(2.), m.line_h)), color));
        }
    }
    // The syllable being composed, last: a cursor-colored block over whatever is under it (Astra 12/12: the old text
    // showed through), each character on its own cells, a narrow one on one cell.
    if let Some(text) = marked.filter(|t| !t.is_empty()) {
        // At the right edge a wide syllable moves left to stay inside the grid (the shell wraps it once committed).
        let start = cursor_at.1.min(cols.saturating_sub(cells_of(text)));
        let mut x = origin.x + m.cell_w * start as f32;
        let y = origin.y + m.line_h * cursor_at.0 as f32;
        for ch in text.chars() {
            let wide = unicode_wide(ch);
            let w = m.cell_w * if wide { 2. } else { 1. };
            window.paint_quad(fill(Bounds::new(point(x, y), size(w, m.line_h)), cursor_color));
            paint_text(Batch { x, y, text: ch.to_string(), style: (colors::readable_on(cursor_color, hex(tp.cursor_accent)), false, false, Ul::None, None, false, false), start_col: 0, end_col: 0, row: -1, wide, origin }, m, window, cx);
            x += w;
        }
    }
}

/// The column a cell is drawn at: in the cursor's row, cells from the cursor on move right by `shift` (the width of
/// the syllable being composed there).
fn shifted(row: i32, col: usize, cursor: (i32, usize), shift: usize) -> usize {
    if shift > 0 && row == cursor.0 && col >= cursor.1 { col + shift } else { col }
}

/// How many cells `text` takes (wide characters two).
fn cells_of(text: &str) -> usize {
    text.chars().map(|c| if unicode_wide(c) { 2 } else { 1 }).sum()
}

/// Hangul and other East Asian wide characters take two cells (enough for a syllable being composed).
fn unicode_wide(c: char) -> bool {
    matches!(c as u32, 0x1100..=0x115F | 0x2E80..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6)
}

impl EntityInputHandler for TerminalView {
    fn text_for_range(&mut self, _range: Range<usize>, _adjusted: &mut Option<Range<usize>>, _w: &mut Window, _cx: &mut Context<Self>) -> Option<String> {
        None
    }

    fn selected_text_range(&mut self, _ignore_disabled: bool, _w: &mut Window, _cx: &mut Context<Self>) -> Option<UTF16Selection> {
        let n = self.marked.as_ref().map_or(0, |m| m.encode_utf16().count());
        Some(UTF16Selection { range: n..n, reversed: false })
    }

    fn marked_text_range(&self, _w: &mut Window, _cx: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|m| 0..m.encode_utf16().count())
    }

    fn unmark_text(&mut self, _w: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(&mut self, _range: Option<Range<usize>>, text: &str, _w: &mut Window, cx: &mut Context<Self>) {
        self.commit(text, cx);
    }

    fn replace_and_mark_text_in_range(&mut self, _range: Option<Range<usize>>, text: &str, _sel: Option<Range<usize>>, _w: &mut Window, cx: &mut Context<Self>) {
        // The shell has ended: nothing is composed for it (and the view stays where it was scrolled).
        if self.engine.exited() {
            self.marked = None;
            return;
        }
        if !text.is_empty() {
            // Composing while scrolled back (also scrolled during the composition): show the live screen, where the
            // syllable and the candidate window go.
            self.to_bottom();
        }
        self.marked = (!text.is_empty()).then(|| text.to_owned());
        cx.notify();
    }

    fn bounds_for_range(&mut self, _range: Range<usize>, element: Bounds<Pixels>, _w: &mut Window, _cx: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        Some(self.cursor_bounds(element))
    }

    fn character_index_for_point(&mut self, _p: gpui::Point<Pixels>, _w: &mut Window, _cx: &mut Context<Self>) -> Option<usize> {
        None
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (engine, m, cell, sizing) = (Arc::clone(&self.engine), self.m.clone(), Rc::clone(&self.bounds), Rc::clone(&self.sizing));
        let focused = self.focus.is_focused(window) && (window.is_window_active() || crate::smoke::name().is_some());
        let marked = self.marked.clone();
        let find = self.find.clone();
        let link = self.hover.as_ref().map(|l| l.range.clone());
        // Blinking (the focused pane only): the workspace's timer flips `on`; an unfocused cursor is a steady bar.
        let cursor_on = !focused || !self.opts.get().blink || self.blink.on.get();
        let (focus, view) = (self.focus.clone(), cx.entity());
        let bar = self.bar_frame(window, cx);
        // The pointer over the text (xterm.js in mine, Windows Terminal): an I-beam; the arrow while a program has the
        // mouse or over the scrollbar; a hand over a link.
        let mouse_wanted = self.engine.term.lock().unwrap().mode().intersects(TermMode::MOUSE_MODE);
        let pointer = if self.bar.in_track || self.bar.drag.is_some() {
            gpui::CursorStyle::Arrow
        } else if self.hover.is_some() {
            gpui::CursorStyle::PointingHand
        } else if mouse_wanted {
            gpui::CursorStyle::Arrow
        } else {
            gpui::CursorStyle::IBeam
        };
        div()
            .id("terminal")
            .size_full()
            .track_focus(&self.focus)
            .cursor(pointer)
            // The pointer left the pane: no link stays underlined there. (Keys do not count as leaving: keyboard
            // scrolling with the pointer still over a link keeps looking under it.)
            .hover_listener_mode(gpui::HoverListenerMode::InputModalityIndependent)
            .on_hover(cx.listener(|v, hovered: &bool, window, cx| {
                v.bar_over(*hovered, window.mouse_position(), cx);
                if !hovered && (v.hover_pos.take().is_some() | v.hover.take().is_some()) {
                    cx.notify();
                }
            }))
            .on_modifiers_changed(cx.listener(Self::modifiers))
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::right_click))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            // A selection dragged out of the pane ends where the button comes up (over its head, another pane); a
            // button the program heard go down hears it come up there too.
            .on_mouse_up_out(MouseButton::Left, cx.listener(|v, ev: &MouseUpEvent, w, cx| if v.selecting || v.mouse_btns & 1 != 0 || v.bar.drag.is_some() { v.mouse_up(ev, w, cx) }))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Right, cx.listener(|v, ev: &MouseUpEvent, w, cx| if v.mouse_btns & 4 != 0 { v.mouse_up(ev, w, cx) }))
            .on_scroll(cx.listener(Self::scroll))
            .child(
                canvas(
                    {
                        let (view, m) = (view.clone(), m.clone());
                        move |bounds, _window, cx| {
                            cell.set(Some(bounds));
                            let want = m.grid_for(f32::from(bounds.size.width), f32::from(bounds.size.height));
                            resize_later(&engine, &sizing, (want.cols, want.rows), view, cx);
                            engine
                        }
                    },
                    move |bounds, engine, window, cx| {
                        let weak = view.downgrade();
                        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                            if phase == gpui::DispatchPhase::Bubble {
                                let _ = weak.update(cx, |v, cx| {
                                    v.drag_edge(ev, cx);
                                    // A held slider follows the pointer anywhere in the window; the button let go
                                    // outside it ends the hold.
                                    if v.bar.drag.is_some() {
                                        if ev.pressed_button == Some(MouseButton::Left) {
                                            v.bar_drag(ev.position, cx);
                                        } else {
                                            v.bar_end(cx);
                                        }
                                    }
                                });
                            }
                        });
                        window.handle_input(&focus, ElementInputHandler::new(bounds, view), cx);
                        let t0 = std::time::Instant::now();
                        let o = Overlay { focused, cursor_on, marked: marked.as_deref(), find: find.as_deref(), link: link.as_ref() };
                        paint_grid(&engine, &m, o, bounds, window, cx);
                        // The scrollbar's slider over the right of the text area (its track is not drawn).
                        if let Some((top, len, color)) = bar {
                            let x = bounds.origin.x + bounds.size.width - px(PAD_R + m.bar);
                            window.paint_quad(fill(Bounds::new(point(x, bounds.origin.y + px(PAD_T + top)), size(px(m.bar), px(len))), color));
                        }
                        crate::frames::add_paint(t0.elapsed());
                    },
                )
                .size_full(),
            )
    }
}

/// Resizes the console to `want` once the layout has held it for RESIZE_QUIET (the first layout at once): dragging
/// a divider resizes each shell once, not on every mouse move (no ResizePseudoConsole storm, no reflow churn).
fn resize_later(engine: &Arc<Engine>, sizing: &Rc<Sizing>, want: (usize, usize), view: gpui::Entity<TerminalView>, cx: &mut App) {
    if sizing.want.get() == Some(want) {
        return;
    }
    sizing.want.set(Some(want));
    let generation = sizing.generation.get() + 1;
    sizing.generation.set(generation);
    if engine.size() == want {
        sizing.first_done.set(true);
        return;
    }
    if !sizing.first_done.replace(true) {
        engine.resize(Size { cols: want.0, rows: want.1 });
        return;
    }
    let (engine, sizing) = (Arc::clone(engine), Rc::clone(sizing));
    cx.spawn(async move |cx| {
        cx.background_executor().timer(RESIZE_QUIET).await;
        if sizing.generation.get() != generation || engine.size() == want {
            return;
        }
        engine.resize(Size { cols: want.0, rows: want.1 });
        view.update(cx, |_, cx| cx.notify());
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_match_rows() {
        let at = |l: i32, c: usize| GridPoint::new(Line(l), Column(c));
        // One row; scrolled back 2 (line -2 shows on row 0).
        assert_eq!(match_rows(&(at(3, 4)..=at(3, 9)), 0, 24, 80, false), vec![(3, 4, 9)]);
        assert_eq!(match_rows(&(at(-2, 0)..=at(-2, 1)), 2, 24, 80, true), vec![(0, 0, 2)]);
        // Wrapped over three rows.
        assert_eq!(match_rows(&(at(5, 70)..=at(7, 3)), 0, 24, 80, false), vec![(5, 70, 79), (6, 0, 79), (7, 0, 3)]);
        // Partly above the screen: its visible rows only.
        assert_eq!(match_rows(&(at(-1, 70)..=at(0, 3)), 0, 24, 80, false), vec![(0, 0, 3)]);
    }

    #[test]
    fn cell_edges_round_as_their_neighbours() {
        // A cell's background (from its left line to the next, through gpui's width round trip) ends on the pixel
        // the next cell, the underlines and the outlines start from, at the scales and sizes a pane can have.
        let rtz = |x: f32| (x.abs() - 0.5).ceil().copysign(x);
        for scale in [1., 1.25, 1.5, 1.75, 2.] {
            for o in 0..60 {
                let origin = px(40. + o as f32 * 3.37);
                for k in 0..80 {
                    let cw = px(6.5 + k as f32 * 0.071);
                    for col in [0usize, 1, 7, 39, 79, 119] {
                        let (x, right) = (origin + cw * col as f32, origin + cw * (col + 1) as f32);
                        let bg = Bounds::from_corners(point(x, px(0.)), point(right, px(1.)));
                        assert_eq!(rtz(f32::from(bg.right()) * scale), device(right, scale), "scale {scale} origin {origin:?} cell {cw:?} col {col}");
                    }
                }
            }
        }
    }

    #[test]
    fn underline_width_as_xterm() {
        assert_eq!(underline_width(px(14.), 1.), 1.);
        assert_eq!(underline_width(px(45.), 1.), 3.);
        assert_eq!(underline_width(px(14.), 1.5), 1.);
        assert_eq!(underline_width(px(20.), 1.5), 2.);
    }

    #[test]
    fn underline_kinds() {
        assert_eq!(underline_of(Flags::empty(), false), Ul::None);
        assert_eq!(underline_of(Flags::empty(), true), Ul::Single);
        assert_eq!(underline_of(Flags::UNDERLINE, false), Ul::Single);
        assert_eq!(underline_of(Flags::DOUBLE_UNDERLINE, true), Ul::Double);
        assert_eq!(underline_of(Flags::UNDERCURL, false), Ul::Curly);
        assert_eq!(underline_of(Flags::DOTTED_UNDERLINE, false), Ul::Dotted);
        assert_eq!(underline_of(Flags::DASHED_UNDERLINE, false), Ul::Dashed);
    }

    #[test]
    fn slider_as_vs_code() {
        // 30 rows of 18 px over 300 lines: 54 px long (30/300 of 540), at the top, the bottom, and kept within.
        let (v, t) = (540., 5400.);
        assert_eq!(slider(v, t, 0.), Some((0., 54., 486. / 4860.)));
        assert_eq!(slider(v, t, 4860.).map(|s| s.0), Some(486.));
        assert_eq!(slider(v, t, 99_999.).map(|s| s.0), Some(486.));
        // 10 000 lines: the 20 px floor.
        assert_eq!(slider(v, 180_000., 0.).map(|s| s.1), Some(20.));
        // Nothing scrolled off, or a track no longer than a slider: no bar.
        assert_eq!(slider(v, v, 0.), None);
        assert_eq!(slider(18., 5400., 0.), None);
    }

    #[test]
    fn bar_fades_in_and_out() {
        let t0 = Instant::now();
        let mut b = Bar::default();
        assert_eq!(b.opacity(t0), (0., false));
        b.set_shown(true, t0);
        assert_eq!(b.opacity(t0 + Duration::from_millis(50)), (0.5, true));
        assert_eq!(b.opacity(t0 + Duration::from_millis(100)).0, 1.);
        // Hidden halfway in: out from 0.5 over 800 ms.
        let mut c = Bar::default();
        c.set_shown(true, t0);
        c.set_shown(false, t0 + Duration::from_millis(50));
        let (o, moving) = c.opacity(t0 + Duration::from_millis(450));
        assert!((o - 0.25).abs() < 1e-4 && moving, "{o}");
        assert_eq!(c.opacity(t0 + Duration::from_millis(900)), (0., false));
    }

    #[test]
    fn alt_click_moves_the_cursor_along_the_typed_line() {
        use alacritty_terminal::event::VoidListener;
        use alacritty_terminal::term::Config;
        use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};
        let term_with = |text: &str| {
            let mut term = alacritty_terminal::Term::new(Config::default(), &crate::term_engine::Size { cols: 10, rows: 4 }, VoidListener);
            let mut p: Processor<StdSyncHandler> = Processor::new();
            p.advance(&mut term, text.as_bytes());
            term
        };
        // "PS> abcdef" with the cursor at its end (column 10 wraps: the prompt line is 10 cells).
        let term = term_with("old line\r\nPS> abc");
        let at = |l: i32, c: usize| GridPoint::new(Line(l), Column(c));
        // Cursor after "abc" (row 1, column 7); a click on 'a' (column 4): three lefts.
        assert_eq!(arrows_between(&term, at(1, 4)), Some(b"\x1b[D\x1b[D\x1b[D".to_vec()));
        assert_eq!(arrows_between(&term, at(1, 9)), Some(b"\x1b[C\x1b[C".to_vec()));
        // On the cursor itself, or on an earlier line: nothing.
        assert_eq!(arrows_between(&term, at(1, 7)), None);
        assert_eq!(arrows_between(&term, at(0, 2)), None);
        // A line wrapped on to the next row: counted across it; a wide character is one press.
        let term = term_with("PS> 0123456789한X");
        let cur = term.grid().cursor.point;
        assert_eq!(cur.line.0, 1);
        let keys = arrows_between(&term, at(0, 4)).unwrap();
        assert_eq!(keys.len() / 3, 6 + 4 + 1 + 1, "0-5 on row 0, 6-9 on row 1, 한 (two cells, one press), X");
    }

    #[test]
    fn symbols_whose_look_is_text_keep_their_colour() {
        // Claude Code's marks and the usual CLI symbols: text.
        for c in ['⏺', '⎿', '✻', '✗', '✓', '❯', '●', '↻', '⚠', '▶', '→'] {
            assert!(text_symbol(c, None), "{c}");
        }
        // Emoji by default (and letters, CJK, real emoji out of the range): left to the colour emoji font.
        for c in ['✅', '❌', '⚡', '⭐', '⌛', 'a', '한', '🙂'] {
            assert!(!text_symbol(c, None), "{c}");
        }
        // Asked for as emoji (U+FE0F after it).
        assert!(!text_symbol('⚠', Some(&['\u{FE0F}'])));
    }

    #[test]
    fn font_lists_read_like_css() {
        assert_eq!(font_list(r#""Cascadia Mono", Consolas, "D2Coding", 'Malgun Gothic', monospace"#), ["Cascadia Mono", "Consolas", "D2Coding", "Malgun Gothic"]);
        assert_eq!(font_list("  "), Vec::<String>::new());
    }

    #[test]
    fn composing_moves_the_rest_of_the_row_right() {
        // 가나다라 with the cursor before 다 (column 4), ㄱ being composed (two cells): 다 from 4 to 6, 라 from 6 to 8.
        let shift = cells_of("ㄱ");
        assert_eq!(shift, 2);
        assert_eq!(shifted(0, 4, (0, 4), shift), 6);
        assert_eq!(shifted(0, 6, (0, 4), shift), 8);
        // Before the cursor, other rows, and nothing composed: where they are.
        assert_eq!(shifted(0, 2, (0, 4), shift), 2);
        assert_eq!(shifted(1, 4, (0, 4), shift), 4);
        assert_eq!(shifted(0, 4, (0, 4), 0), 4);
        assert_eq!(cells_of("a한"), 3);
    }

    #[test]
    fn mouse_reports_as_xterm_says() {
        let none = gpui::Modifiers::default();
        let sgr = TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE;
        assert_eq!(mouse_report(sgr, 0, true, (4, 2), none), b"\x1b[<0;5;3M");
        assert_eq!(mouse_report(sgr, 0, false, (4, 2), none), b"\x1b[<0;5;3m");
        assert_eq!(mouse_report(sgr, 64, true, (0, 0), gpui::Modifiers { control: true, ..none }), b"\x1b[<80;1;1M");
        let classic = TermMode::MOUSE_REPORT_CLICK;
        assert_eq!(mouse_report(classic, 0, true, (4, 2), none), b"\x1b[M %#");
        assert_eq!(mouse_report(classic, 2, false, (4, 2), none), b"\x1b[M#%#", "a release is button 3");
        assert!(mouse_report(classic, 65, false, (4, 2), none).is_empty(), "the wheel has no release");
        assert!(mouse_report(classic, 0, true, (300, 2), none).is_empty(), "past column 223 the classic form cannot say");
        assert_eq!(mouse_report(classic | TermMode::UTF8_MOUSE, 0, true, (300, 2), none), "\x1b[M \u{14d}#".as_bytes());
    }
}
