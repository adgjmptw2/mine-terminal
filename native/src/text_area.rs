//! A text box of several lines for the side chat and the pipeline room (mine's `<textarea>`): lines wrap at the box's
//! width, the box grows with them up to `max_height` and then scrolls. Typing comes through gpui's input handler like
//! `TextInput`, so the Windows IME works (the syllable being composed is underlined, its candidate window opens at it,
//! and Enter / Esc wait while a syllable is composed). Enter is `Submit`, Shift+Enter a new line.

use std::ops::Range;

use gpui::{
    App, AvailableSpace, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, Element, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, FocusHandle, Font, GlobalElementId, Hsla, InspectorElementId, KeyDownEvent, LayoutId,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollEvent, SharedString, Style, Subscription,
    TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, WrappedLine, div, fill, point, prelude::*, px, relative, rgb,
};

use crate::text_input::{next_char, next_word, prev_char, prev_word};
use crate::theme::c;

pub enum AreaEvent {
    /// The text changed: typed, pasted, deleted, or a syllable being composed.
    Changed,
    /// Enter without Shift, not while composing.
    Submit,
    /// Esc, not while composing.
    Cancel,
    /// The keyboard focus went elsewhere.
    Blur,
    /// Ctrl+V with a picture on the clipboard (a box that takes pictures; text on the clipboard pastes as well).
    PasteImage(gpui::Image),
}

impl EventEmitter<AreaEvent> for TextArea {}

/// What the last frame drew: the text shaped into lines (one per `\n`-separated line, each wrapped into rows).
struct Laid {
    text: String,
    lines: Vec<WrappedLine>,
    /// Byte offset in `text` where each line starts.
    starts: Vec<usize>,
    /// The top of each line, from the top of the text.
    tops: Vec<Pixels>,
    height: Pixels,
}

pub struct TextArea {
    focus: FocusHandle,
    text: String,
    placeholder: SharedString,
    max_height: Pixels,
    /// Byte offsets into `text`; the caret is `sel.end` (`sel.start` when `reversed`).
    sel: Range<usize>,
    reversed: bool,
    /// The syllable being composed (byte range in `text`).
    marked: Option<Range<usize>>,
    laid: Option<Laid>,
    /// The font, size, line height and wrap width the text was drawn with (to shape it again for the IME).
    font: Option<(Font, Pixels, Pixels, Pixels)>,
    bounds: Option<Bounds<Pixels>>,
    /// How far the text is scrolled up.
    scroll: Pixels,
    /// The next frame scrolls the caret into sight (it moved or the text changed; not after the wheel).
    follow: bool,
    /// A caret where a line wraps is drawn at the end of the row above (End, a click right of a row's end) instead of
    /// the start of the row below.
    upstream: bool,
    selecting: bool,
    /// Typing does nothing (a room that cannot be written to, a message on its way).
    locked: bool,
    /// Ctrl+V hands a picture on the clipboard to the owner (`PasteImage`).
    images: bool,
    _blur: Subscription,
}

/// Dropped mid-syllable (a palette, find bar or prompt closed before its blur could run): the IME drops its copy too.
impl Drop for TextArea {
    fn drop(&mut self) {
        if self.marked.is_some() {
            nook::ime::drop_composition();
        }
    }
}

/// Several lines of plain text: Windows line ends as `\n`, a tab as spaces, other control characters out.
pub fn clean(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n").replace('\t', "    ").chars().filter(|c| *c == '\n' || !c.is_control()).collect()
}

impl TextArea {
    pub fn new(placeholder: &str, max_height: f32, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        let blur = cx.on_blur(&focus, window, |this, _window, cx| {
            // Leaving mid-syllable keeps what is composed (a browser commits it too).
            this.end_composition(cx);
            this.selecting = false;
            cx.emit(AreaEvent::Blur);
            cx.notify();
        });
        TextArea {
            focus,
            text: String::new(),
            placeholder: SharedString::from(placeholder.to_string()),
            max_height: px(max_height),
            sel: 0..0,
            reversed: false,
            marked: None,
            laid: None,
            font: None,
            bounds: None,
            scroll: px(0.),
            follow: true,
            upstream: false,
            selecting: false,
            locked: false,
            images: false,
            _blur: blur,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Ctrl+V gives pictures to the owner.
    pub fn take_images(&mut self) {
        self.images = true;
    }

    pub fn set_locked(&mut self, locked: bool, cx: &mut Context<Self>) {
        if self.locked != locked {
            self.locked = locked;
            self.end_composition(cx);
            cx.notify();
        }
    }

    pub fn set_placeholder(&mut self, p: &str, cx: &mut Context<Self>) {
        if self.placeholder.as_ref() != p {
            self.placeholder = SharedString::from(p.to_string());
            cx.notify();
        }
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    /// Ends the syllable being composed where it is (it stays in the text) and has the IME drop its copy, so it is not
    /// typed again wherever the keyboard goes next.
    pub fn end_composition(&mut self, cx: &mut Context<Self>) {
        if self.marked.take().is_some() {
            nook::ime::drop_composition();
            cx.notify();
        }
    }

    /// Replaces the text (no `Changed`), the caret at its end.
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.end_composition(cx);
        self.text = clean(text);
        self.sel = self.text.len()..self.text.len();
        self.reversed = false;
        self.follow = true;
        cx.notify();
    }

    fn caret(&self) -> usize {
        if self.reversed { self.sel.start } else { self.sel.end }
    }

    fn move_to(&mut self, at: usize, cx: &mut Context<Self>) {
        self.sel = at..at;
        self.reversed = false;
        self.follow = true;
        self.upstream = false;
        cx.notify();
    }

    fn select_to(&mut self, at: usize, cx: &mut Context<Self>) {
        if self.reversed {
            self.sel.start = at;
        } else {
            self.sel.end = at;
        }
        if self.sel.end < self.sel.start {
            self.reversed = !self.reversed;
            self.sel = self.sel.end..self.sel.start;
        }
        self.follow = true;
        self.upstream = false;
        cx.notify();
    }

    fn replace(&mut self, range: Range<usize>, new: &str, cx: &mut Context<Self>) {
        let new = clean(new);
        self.text.replace_range(range.clone(), &new);
        let at = range.start + new.len();
        self.sel = at..at;
        self.reversed = false;
        self.marked = None;
        self.follow = true;
        self.upstream = false;
        cx.emit(AreaEvent::Changed);
        cx.notify();
    }

    fn copy(&self, cx: &mut Context<Self>) {
        if !self.sel.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.text[self.sel.clone()].to_string()));
        }
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else { return };
        if self.images
            && let Some(image) = item.entries().iter().find_map(|e| match e {
                gpui::ClipboardEntry::Image(i) => Some(i.clone()),
                _ => None,
            })
        {
            cx.emit(AreaEvent::PasteImage(image));
        }
        if let Some(t) = item.text() {
            self.replace(self.sel.clone(), &t, cx);
        }
    }

    /// The layout of the text as it is now: the last frame's, or shaped here (the IME may ask between an edit and the
    /// next frame).
    fn fresh(&self, window: &mut Window) -> Option<Laid> {
        let (font, size, lh, wrap) = self.font.clone()?;
        Some(lay(&self.text, &[run(self.text.len(), font, rgb(c().fg).into())], size, lh, wrap, window))
    }

    fn with_laid<R>(&self, window: &mut Window, f: impl FnOnce(&Laid, Pixels) -> R) -> Option<R> {
        let lh = self.font.as_ref()?.2;
        match &self.laid {
            Some(l) if l.text == self.text => Some(f(l, lh)),
            _ => self.fresh(window).map(|l| f(&l, lh)),
        }
    }

    /// The caret's place from the top-left of the text.
    fn caret_point(&self, window: &mut Window) -> Option<Point<Pixels>> {
        let (at, up) = (self.caret(), self.upstream);
        self.with_laid(window, |l, lh| position(l, at, lh, up))
    }

    /// The text index nearest a point measured from the top-left of the text, and whether it is the end of the row
    /// above (a wrap point reached from the right).
    fn index_for(&self, p: Point<Pixels>, window: &mut Window) -> (usize, bool) {
        self.with_laid(window, |l, lh| index_at(l, &self.text, p, lh)).unwrap_or((self.text.len(), false))
    }

    /// Moves (or selects) to a place found by a point: its row kept.
    fn go_point(&mut self, (at, up): (usize, bool), shift: bool, cx: &mut Context<Self>) {
        if shift { self.select_to(at, cx) } else { self.move_to(at, cx) }
        self.upstream = up;
    }

    fn row_step(&mut self, down: bool, shift: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((p, lh)) = self.caret_point(window).zip(self.font.as_ref().map(|f| f.2)) else { return };
        let y = if down { p.y + lh * 1.5 } else { p.y - lh * 0.5 };
        let hit = if y < px(0.) { (0, false) } else { self.index_for(point(p.x, y), window) };
        self.go_point(hit, shift, cx);
    }

    fn row_edge(&mut self, end: bool, shift: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((p, lh)) = self.caret_point(window).zip(self.font.as_ref().map(|f| f.2)) else { return };
        let hit = self.index_for(point(if end { px(1e6) } else { px(0.) }, p.y + lh * 0.5), window);
        self.go_point(hit, shift, cx);
    }

    fn key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        // A syllable is being composed: Enter, Esc, arrows and Backspace are the IME's (see TextInput::key).
        if k.key.is_empty() {
            return;
        }
        if self.marked.is_some() {
            // A shortcut mid-syllable (Ctrl+V, Ctrl+A…): the Korean IME does not end the syllable on Ctrl, so it stays
            // as typed and the shortcut runs.
            if !(k.modifiers.control && !k.modifiers.alt) {
                return;
            }
            self.end_composition(cx);
        }
        let m = &k.modifiers;
        if m.platform || m.function {
            return;
        }
        // Not with Alt: Ctrl+Alt is AltGr, which types characters on some layouts.
        let ctrl = m.control && !m.alt;
        let (shift, len, caret) = (m.shift, self.text.len(), self.caret());
        // Locked: Enter and Esc still say so, nothing changes the text.
        let edits = ["enter", "backspace", "delete", "x", "v", "insert"];
        if self.locked && edits.contains(&k.key.as_str()) && !(k.key == "enter" && !shift) && !(k.key == "insert" && ctrl) {
            return cx.stop_propagation();
        }
        let go = |this: &mut Self, at: usize, cx: &mut Context<Self>| if shift { this.select_to(at, cx) } else { this.move_to(at, cx) };
        match k.key.as_str() {
            "enter" if shift && !m.control && !m.alt => self.replace(self.sel.clone(), "\n", cx),
            "enter" if !m.alt && !shift => cx.emit(AreaEvent::Submit),
            "escape" => cx.emit(AreaEvent::Cancel),
            "left" => {
                let at = if ctrl {
                    prev_word(&self.text, caret)
                } else if !shift && !self.sel.is_empty() {
                    self.sel.start
                } else {
                    prev_char(&self.text, caret)
                };
                go(self, at, cx);
            }
            "right" => {
                let at = if ctrl {
                    next_word(&self.text, caret)
                } else if !shift && !self.sel.is_empty() {
                    self.sel.end
                } else {
                    next_char(&self.text, caret)
                };
                go(self, at, cx);
            }
            "up" if !ctrl => self.row_step(false, shift, window, cx),
            "down" if !ctrl => self.row_step(true, shift, window, cx),
            "home" if ctrl => go(self, 0, cx),
            "end" if ctrl => go(self, len, cx),
            "home" => self.row_edge(false, shift, window, cx),
            "end" => self.row_edge(true, shift, window, cx),
            "backspace" | "delete" if !(k.key == "delete" && shift) => {
                if self.sel.is_empty() {
                    let back = k.key == "backspace";
                    let to = match (back, ctrl) {
                        (true, true) => prev_word(&self.text, caret),
                        (true, false) => prev_char(&self.text, caret),
                        (false, true) => next_word(&self.text, caret),
                        (false, false) => next_char(&self.text, caret),
                    };
                    if to == caret {
                        return cx.stop_propagation();
                    }
                    self.select_to(to, cx);
                }
                self.replace(self.sel.clone(), "", cx);
            }
            "a" if ctrl && !shift => {
                self.sel = 0..len;
                self.reversed = false;
                cx.notify();
            }
            "c" if ctrl => self.copy(cx),
            "insert" if ctrl && !shift => self.copy(cx),
            "x" if ctrl && !shift => {
                self.copy(cx);
                self.replace(self.sel.clone(), "", cx);
            }
            "delete" if shift && !m.control => {
                self.copy(cx);
                self.replace(self.sel.clone(), "", cx);
            }
            "v" if ctrl => self.paste(cx),
            "insert" if shift && !m.control => self.paste(cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn local(&self, p: Point<Pixels>) -> Point<Pixels> {
        match self.bounds {
            Some(b) => point(p.x - b.left(), p.y - b.top() + self.scroll),
            None => p,
        }
    }

    fn mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Not to the pane or tab under it (they would take the focus or start a drag).
        cx.stop_propagation();
        window.focus(&self.focus, cx);
        // A click mid-syllable: the syllable stays as typed, then the click places the caret.
        self.end_composition(cx);
        let hit = self.index_for(self.local(ev.position), window);
        if ev.click_count >= 2 {
            self.sel = word_around(&self.text, hit.0);
            self.reversed = false;
            return cx.notify();
        }
        self.selecting = true;
        self.go_point(hit, ev.modifiers.shift, cx);
    }

    fn mouse_move(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.selecting && ev.pressed_button == Some(MouseButton::Left) {
            let hit = self.index_for(self.local(ev.position), window);
            self.go_point(hit, true, cx);
        }
    }

    fn mouse_up(&mut self, _ev: &MouseUpEvent, _window: &mut Window, _cx: &mut Context<Self>) {
        self.selecting = false;
    }

    fn wheel(&mut self, ev: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(l), Some(b)) = (&self.laid, self.bounds) else { return };
        let room = (l.height - b.size.height).max(px(0.));
        if room <= px(0.) {
            return;
        }
        let dy = ev.delta.pixel_delta(window.line_height()).y;
        self.scroll = (self.scroll - dy).clamp(px(0.), room);
        self.follow = false;
        cx.stop_propagation();
        cx.notify();
    }

    fn utf16_at(&self, at: usize) -> usize {
        self.text[..at.min(self.text.len())].encode_utf16().count()
    }

    fn utf8_at(&self, at: usize) -> usize {
        let mut n = 0;
        for (i, c) in self.text.char_indices() {
            if n >= at {
                return i;
            }
            n += c.len_utf16();
        }
        self.text.len()
    }

    fn range_from_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.utf8_at(r.start)..self.utf8_at(r.end)
    }

    fn range_to_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.utf16_at(r.start)..self.utf16_at(r.end)
    }
}

fn run(len: usize, font: Font, color: Hsla) -> TextRun {
    TextRun { len, font, color, background_color: None, underline: None, strikethrough: None }
}

/// The text shaped into lines wrapped at `wrap`.
fn lay(text: &str, runs: &[TextRun], size: Pixels, lh: Pixels, wrap: Pixels, window: &mut Window) -> Laid {
    let lines: Vec<WrappedLine> =
        window.text_system().shape_text(SharedString::from(text.to_string()), size, runs, Some(wrap), None).map(|l| l.into_vec()).unwrap_or_default();
    let (mut starts, mut tops) = (Vec::with_capacity(lines.len()), Vec::with_capacity(lines.len()));
    let (mut at, mut y) = (0, px(0.));
    for l in &lines {
        starts.push(at);
        tops.push(y);
        at += l.len() + 1;
        y += lh * (l.wrap_boundaries.len() + 1) as f32;
    }
    Laid { text: text.to_string(), lines, starts, tops, height: y.max(lh) }
}

/// The line holding byte `at` (the last one whose start is at or before it).
fn line_of(l: &Laid, at: usize) -> usize {
    l.starts.partition_point(|s| *s <= at).saturating_sub(1)
}

/// Where a line wraps: the byte (in the line) each row after the first starts at.
fn wraps(line: &WrappedLine) -> impl Iterator<Item = usize> + '_ {
    line.wrap_boundaries.iter().filter_map(|b| line.unwrapped_layout.runs.get(b.run_ix)?.glyphs.get(b.glyph_ix).map(|g| g.index))
}

/// Where byte `at` is drawn, from the top-left of the text. A wrap point is the start of the row below unless
/// `upstream` (gpui puts it at the end of the row above).
fn position(l: &Laid, at: usize, lh: Pixels, upstream: bool) -> Point<Pixels> {
    if l.lines.is_empty() {
        return point(px(0.), px(0.));
    }
    let i = line_of(l, at);
    let local = at - l.starts[i];
    let line = &l.lines[i];
    let p = line.position_for_index(local, lh).unwrap_or(point(px(0.), px(0.)));
    if !upstream && local > 0 && wraps(line).any(|w| w == local) {
        return point(px(0.), l.tops[i] + p.y + lh);
    }
    point(p.x, l.tops[i] + p.y)
}

/// The character boundary nearest a point from the top-left of the text, and whether it is a wrap point reached from
/// the right (the end of the row above rather than the start of the row below).
fn index_at(l: &Laid, text: &str, p: Point<Pixels>, lh: Pixels) -> (usize, bool) {
    if l.lines.is_empty() || p.y < px(0.) {
        return (0, false);
    }
    let i = l.tops.partition_point(|t| *t <= p.y).saturating_sub(1);
    let line = &l.lines[i];
    let rows = line.wrap_boundaries.len() + 1;
    let y = (p.y - l.tops[i]).min(lh * rows as f32 - px(1.));
    let mut at = line.closest_index_for_position(point(p.x.max(px(0.)), y), lh).unwrap_or_else(|i| i).min(line.len());
    // The row the point is on: a wrap point that starts a later row than this one is this row's end.
    let row = (y / lh).floor() as usize;
    // gpui puts a point on the left half of a line's last character after it (the line's last row only): the nearer
    // edge instead (TextInput's `nearest` does the same for one line).
    if at == line.len() && at > 0 {
        let s = l.starts[i];
        let last = prev_char(&text[s..s + line.len()], at);
        // A wrap point is where its row starts (gpui gives the end of the row above).
        let start_of = |k: usize| {
            line.position_for_index(k, lh).map(|q| if k > 0 && wraps(line).any(|w| w == k) { point(px(0.), q.y + lh) } else { q })
        };
        if let (Some(a), Some(b)) = (start_of(last), line.position_for_index(at, lh))
            && a.y == b.y
            && (a.y / lh).round() as usize == row
            && p.x < (a.x + b.x) / 2.
        {
            at = last;
        }
    }
    let starts_later = wraps(line).position(|w| w == at).is_some_and(|k| k + 1 > row);
    (l.starts[i] + at, at > 0 && starts_later)
}

/// A double-click: the word under it (or the run of spaces).
fn word_around(text: &str, at: usize) -> Range<usize> {
    let space = |c: char| c.is_whitespace();
    let kind = text[at..].chars().next().or_else(|| text[..at].chars().next_back()).map(space).unwrap_or(false);
    let start = text[..at].char_indices().rev().take_while(|(_, c)| space(*c) == kind && *c != '\n').last().map_or(at, |(i, _)| i);
    let end = at + text[at..].chars().take_while(|c| space(*c) == kind && *c != '\n').map(char::len_utf8).sum::<usize>();
    start..end
}

impl EntityInputHandler for TextArea {
    fn text_for_range(&mut self, r: Range<usize>, actual: &mut Option<Range<usize>>, _w: &mut Window, _cx: &mut Context<Self>) -> Option<String> {
        let range = self.range_from_utf16(&r);
        actual.replace(self.range_to_utf16(&range));
        Some(self.text[range].to_string())
    }

    fn selected_text_range(&mut self, _ignore_disabled: bool, _w: &mut Window, _cx: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.range_to_utf16(&self.sel), reversed: self.reversed })
    }

    /// A locked box takes no typing: the IME is off there (or what it composed would go to the next box).
    fn accepts_text_input(&self, _w: &mut Window, _cx: &mut Context<Self>) -> bool {
        !self.locked
    }

    fn marked_text_range(&self, _w: &mut Window, _cx: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|r| self.range_to_utf16(r))
    }

    fn unmark_text(&mut self, _w: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(&mut self, r: Option<Range<usize>>, text: &str, _w: &mut Window, cx: &mut Context<Self>) {
        // Nothing composed and nothing to put: an IME saying its dropped syllable is gone (not a delete of the
        // selection).
        if r.is_none() && text.is_empty() && self.marked.is_none() {
            return;
        }
        if self.locked {
            return;
        }
        let range = r.as_ref().map(|r| self.range_from_utf16(r)).or(self.marked.clone()).unwrap_or(self.sel.clone());
        self.replace(range, text, cx);
    }

    fn replace_and_mark_text_in_range(&mut self, r: Option<Range<usize>>, text: &str, new_sel: Option<Range<usize>>, _w: &mut Window, cx: &mut Context<Self>) {
        if r.is_none() && text.is_empty() && self.marked.is_none() {
            return;
        }
        if self.locked {
            return;
        }
        let range = r.as_ref().map(|r| self.range_from_utf16(r)).or(self.marked.clone()).unwrap_or(self.sel.clone());
        // A syllable is one line: no line breaks in it.
        let text: String = clean(text).chars().filter(|c| *c != '\n').collect();
        self.text.replace_range(range.clone(), &text);
        self.marked = (!text.is_empty()).then(|| range.start..range.start + text.len());
        let start16 = self.utf16_at(range.start);
        let len16 = text.encode_utf16().count();
        self.sel = new_sel
            .map(|s| self.range_from_utf16(&(start16 + s.start.min(len16)..start16 + s.end.min(len16))))
            .unwrap_or(range.start + text.len()..range.start + text.len());
        self.reversed = false;
        self.follow = true;
        cx.emit(AreaEvent::Changed);
        cx.notify();
    }

    fn bounds_for_range(&mut self, r: Range<usize>, bounds: Bounds<Pixels>, window: &mut Window, _cx: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let range = self.range_from_utf16(&r);
        let lh = self.font.as_ref()?.2;
        // The caret itself (an empty range there) where it is drawn, its row kept.
        let up = self.upstream && range.is_empty() && range.start == self.caret();
        let (a, b, height) = self.with_laid(window, |l, lh| (position(l, range.start, lh, up), position(l, range.end, lh, up), l.height))?;
        // Scrolled the way the next frame will scroll it (the caret in sight).
        let view = bounds.size.height;
        let caret = self.caret_point(window)?;
        let scroll = fit(self.scroll, caret.y, lh, view, height);
        let top = bounds.top() - scroll + a.y;
        let right = if b.y == a.y { b.x } else { a.x + lh };
        Some(Bounds::from_corners(point(bounds.left() + a.x, top), point(bounds.left() + right, top + lh)))
    }

    fn character_index_for_point(&mut self, p: Point<Pixels>, window: &mut Window, _cx: &mut Context<Self>) -> Option<usize> {
        self.bounds?;
        let at = self.index_for(self.local(p), window);
        Some(self.utf16_at(at.0))
    }
}

/// The scroll that keeps a caret at `y` (its row `lh` high) in a view `view` high, from `old`, never past the text.
fn fit(old: Pixels, y: Pixels, lh: Pixels, view: Pixels, height: Pixels) -> Pixels {
    let mut s = old;
    if y + lh - s > view {
        s = y + lh - view;
    }
    if y < s {
        s = y;
    }
    s.min((height - view).max(px(0.))).max(px(0.))
}

impl Render for TextArea {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w_full()
            .overflow_hidden()
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_scroll(cx.listener(Self::wheel))
            .child(Area { area: cx.entity() })
    }
}

/// The text, selection and caret, shaped and painted each frame; the input handler is registered here.
struct Area {
    area: Entity<TextArea>,
}

struct Prepaint {
    laid: Laid,
    font: (Font, Pixels, Pixels, Pixels),
    scroll: Pixels,
    caret: Option<Bounds<Pixels>>,
    selection: Vec<Bounds<Pixels>>,
    placeholder: bool,
}

/// A caret is this far in from the right edge, so it is not cut off.
const CARET_ROOM: f32 = 2.;

impl Element for Area {
    type RequestLayoutState = ();
    type PrepaintState = Prepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _id: Option<&GlobalElementId>, _i: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let a = self.area.read(cx);
        let shown = if a.text.is_empty() { a.placeholder.to_string() } else { a.text.clone() };
        let max = a.max_height;
        let style = window.text_style();
        let (font, size) = (style.font(), style.font_size.to_pixels(window.rem_size()));
        let lh = window.line_height();
        let mut st = Style::default();
        st.size.width = relative(1.).into();
        let id = window.request_measured_layout(st, move |known, avail, window, _cx| {
            let w = known.width.or(match avail.width {
                AvailableSpace::Definite(w) => Some(w),
                _ => None,
            });
            let Some(w) = w else { return gpui::size(px(0.), lh) };
            let l = lay(&shown, &[run(shown.len(), font.clone(), rgb(c().fg).into())], size, lh, (w - px(CARET_ROOM)).max(px(1.)), window);
            gpui::size(w, l.height.min(max).max(lh))
        });
        (id, ())
    }

    fn prepaint(&mut self, _id: Option<&GlobalElementId>, _i: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _r: &mut (), window: &mut Window, cx: &mut App) -> Prepaint {
        let a = self.area.read(cx);
        let style = window.text_style();
        let empty = a.text.is_empty();
        let (shown, color): (String, Hsla) = if empty { (a.placeholder.to_string(), rgb(c().muted).into()) } else { (a.text.clone(), style.color) };
        let base = run(shown.len(), style.font(), color);
        let runs: Vec<TextRun> = match &a.marked {
            Some(m) if !empty => [
                TextRun { len: m.start, ..base.clone() },
                TextRun { len: m.end - m.start, underline: Some(UnderlineStyle { color: Some(color), thickness: px(1.), wavy: false }), ..base.clone() },
                TextRun { len: shown.len() - m.end, ..base },
            ]
            .into_iter()
            .filter(|r| r.len > 0)
            .collect(),
            _ => vec![base],
        };
        let size = style.font_size.to_pixels(window.rem_size());
        let lh = window.line_height();
        let wrap = (bounds.size.width - px(CARET_ROOM)).max(px(1.));
        let laid = lay(&shown, &runs, size, lh, wrap, window);
        let caret_at = if empty { point(px(0.), px(0.)) } else { position(&laid, a.caret(), lh, a.upstream) };
        let view = bounds.size.height;
        let scroll = if a.follow { fit(a.scroll, caret_at.y, lh, view, laid.height) } else { a.scroll.min((laid.height - view).max(px(0.))) };
        let origin = point(bounds.left(), bounds.top() - scroll);
        let (caret, selection) = if a.sel.is_empty() || empty {
            (Some(Bounds::new(origin + caret_at, gpui::size(px(1.5), lh))), Vec::new())
        } else {
            let (p, q) = (position(&laid, a.sel.start, lh, false), position(&laid, a.sel.end, lh, a.upstream && !a.reversed));
            let row = |x0: Pixels, x1: Pixels, y: Pixels| Bounds::from_corners(origin + point(x0, y), origin + point(x1, y + lh));
            let mut s = Vec::new();
            if p.y == q.y {
                s.push(row(p.x, q.x, p.y));
            } else {
                s.push(row(p.x, wrap, p.y));
                if q.y - p.y > lh {
                    s.push(Bounds::from_corners(origin + point(px(0.), p.y + lh), origin + point(wrap, q.y)));
                }
                s.push(row(px(0.), q.x, q.y));
            }
            (None, s)
        };
        Prepaint { laid, font: (style.font(), size, lh, wrap), scroll, caret, selection, placeholder: empty }
    }

    fn paint(&mut self, _id: Option<&GlobalElementId>, _i: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _r: &mut (), p: &mut Prepaint, window: &mut Window, cx: &mut App) {
        let focus = self.area.read(cx).focus.clone();
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.area.clone()), cx);
        // A locked box shows no caret (nothing typed goes in).
        let focused = focus.is_focused(window) && !self.area.read(cx).locked;
        let lh = p.font.2;
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for s in &p.selection {
                window.paint_quad(fill(*s, Hsla::from(rgb(c().accent)).opacity(0.3)));
            }
            for (line, top) in p.laid.lines.iter().zip(&p.laid.tops) {
                let y = bounds.top() - p.scroll + *top;
                if y > bounds.bottom() || y + line.size(lh).height < bounds.top() {
                    continue;
                }
                let _ = line.paint(point(bounds.left(), y), lh, TextAlign::Left, None, window, cx);
            }
            if focused && let Some(c) = p.caret {
                window.paint_quad(fill(c, rgb(crate::theme::c().fg)));
            }
        });
        let laid = std::mem::replace(&mut p.laid, Laid { text: String::new(), lines: Vec::new(), starts: Vec::new(), tops: Vec::new(), height: px(0.) });
        let (font, scroll, placeholder) = (p.font.clone(), p.scroll, p.placeholder);
        self.area.update(cx, |a, _| {
            // The placeholder's layout is not the text's: shaped again when asked.
            a.laid = (!placeholder).then_some(laid);
            a.font = Some(font);
            a.bounds = Some(bounds);
            a.scroll = scroll;
            a.follow = false;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_of_plain_text() {
        assert_eq!(clean("a\r\nb\rc\td\x1be"), "a\nb\nc    de");
        assert_eq!(clean("첫 줄\n둘째"), "첫 줄\n둘째");
    }

    #[test]
    fn scroll_keeps_the_caret_row_in_sight() {
        let (lh, view, h) = (px(20.), px(60.), px(200.));
        assert_eq!(fit(px(0.), px(80.), lh, view, h), px(40.), "below: scrolled down to show the row");
        assert_eq!(fit(px(40.), px(60.), lh, view, h), px(40.), "inside: stays");
        assert_eq!(fit(px(100.), px(20.), lh, view, h), px(20.), "above: scrolled up to it");
        assert_eq!(fit(px(150.), px(40.), lh, view, px(50.)), px(0.), "text that fits is not scrolled");
    }

    #[test]
    fn double_click_takes_a_word_or_spaces() {
        let t = "작업 공간  abc\nxy";
        assert_eq!(&t[word_around(t, 0)], "작업");
        assert_eq!(&t[word_around(t, 3)], "작업");
        let sp = t.find("  ").unwrap();
        assert_eq!(&t[word_around(t, sp + 1)], "  ");
        let x = t.find('x').unwrap();
        assert_eq!(&t[word_around(t, x)], "xy", "not across the line break");
        assert_eq!(word_around(t, t.len()), t.len() - 2..t.len());
    }
}
