//! A one-line text box for the window's own inputs (tab rename, find bar), modelled on gpui's examples/input.rs.
//! Typing comes through gpui's input handler, so the Windows IME works: the syllable being composed sits in the text
//! underlined, the IME's candidate window opens at it (`bounds_for_range`), and Enter / Esc wait while a syllable is
//! being composed (the IME owns those keys then; mine's `isComposing` checks).

use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, Element, ElementId, ElementInputHandler, Entity, Font,
    EntityInputHandler, EventEmitter, FocusHandle, GlobalElementId, Hsla, InspectorElementId, KeyDownEvent, LayoutId,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, ShapedLine, SharedString, Style, Subscription,
    TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, div, fill, point, prelude::*, px, relative, rgb, size,
};
use crate::theme::c;


pub enum InputEvent {
    /// The text changed: typed, pasted, deleted, or a syllable being composed.
    Changed,
    /// Enter (Shift+Enter: `shift`), not while composing.
    Submit { shift: bool },
    /// Esc, not while composing.
    Cancel,
    /// The keyboard focus went elsewhere.
    Blur,
}

impl EventEmitter<InputEvent> for TextInput {}

pub struct TextInput {
    focus: FocusHandle,
    text: String,
    placeholder: SharedString,
    /// Byte offsets into `text`; the caret is `sel.end` (`sel.start` when `reversed`).
    sel: Range<usize>,
    reversed: bool,
    /// The syllable being composed (byte range in `text`).
    marked: Option<Range<usize>>,
    layout: Option<ShapedLine>,
    /// `layout` is the placeholder (the box was empty when drawn).
    layout_placeholder: bool,
    /// The font and size the text was drawn with (to shape it again between frames for the IME).
    font: Option<(Font, Pixels)>,
    bounds: Option<Bounds<Pixels>>,
    /// How far the line is moved left so the caret stays in sight.
    scroll: Pixels,
    selecting: bool,
    _blur: Subscription,
}

impl TextInput {
    pub fn new(text: &str, placeholder: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        let blur = cx.on_blur(&focus, window, |this, _window, cx| {
            // Leaving mid-syllable keeps what is composed (a browser commits it too).
            this.end_composition(cx);
            this.selecting = false;
            cx.emit(InputEvent::Blur);
            cx.notify();
        });
        TextInput {
            focus,
            text: clean(text),
            placeholder: SharedString::from(placeholder.to_string()),
            sel: 0..0,
            reversed: false,
            marked: None,
            layout: None,
            layout_placeholder: false,
            font: None,
            bounds: None,
            scroll: px(0.),
            selecting: false,
            _blur: blur,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    pub fn is_composing(&self) -> bool {
        self.marked.is_some()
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
        cx.notify();
    }

    /// Takes the keyboard focus with everything selected (typing replaces it).
    pub fn focus_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sel = 0..self.text.len();
        self.reversed = false;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn caret(&self) -> usize {
        if self.reversed { self.sel.start } else { self.sel.end }
    }

    fn move_to(&mut self, at: usize, cx: &mut Context<Self>) {
        self.sel = at..at;
        self.reversed = false;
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
        cx.notify();
    }

    fn replace(&mut self, range: Range<usize>, new: &str, cx: &mut Context<Self>) {
        let new = clean(new);
        self.text.replace_range(range.clone(), &new);
        let at = range.start + new.len();
        self.sel = at..at;
        self.reversed = false;
        self.marked = None;
        cx.emit(InputEvent::Changed);
        cx.notify();
    }

    fn copy(&self, cx: &mut Context<Self>) {
        if !self.sel.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.text[self.sel.clone()].to_string()));
        }
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
            // One line: line breaks become spaces.
            let t = t.replace("\r\n", " ").replace(['\r', '\n'], " ");
            self.replace(self.sel.clone(), &t, cx);
        }
    }

    fn key(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        // A syllable is being composed: Enter, Esc, arrows and Backspace are the IME's. (Not gpui's
        // `is_ime_in_progress`: a real Enter has no key_char on Windows, so it always looks "in progress".)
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
        let go = |this: &mut Self, at: usize, cx: &mut Context<Self>| if shift { this.select_to(at, cx) } else { this.move_to(at, cx) };
        match k.key.as_str() {
            "enter" if !m.control && !m.alt => cx.emit(InputEvent::Submit { shift }),
            "escape" => cx.emit(InputEvent::Cancel),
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
            "home" => go(self, 0, cx),
            "end" => go(self, len, cx),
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

    fn index_at(&self, x: Pixels) -> usize {
        match (&self.layout, self.bounds) {
            (Some(line), Some(b)) if line.text.as_str() == self.text => nearest(&self.text, line, x - b.left() + self.scroll),
            _ => self.text.len(),
        }
    }

    fn mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Not to the pane or tab under it (they would take the focus or start a drag).
        cx.stop_propagation();
        window.focus(&self.focus, cx);
        // A click mid-syllable: the syllable stays as typed, then the click places the caret.
        self.end_composition(cx);
        if ev.click_count >= 2 {
            self.sel = 0..self.text.len();
            self.reversed = false;
            return cx.notify();
        }
        self.selecting = true;
        let at = self.index_at(ev.position.x);
        if ev.modifiers.shift { self.select_to(at, cx) } else { self.move_to(at, cx) }
    }

    fn mouse_move(&mut self, ev: &MouseMoveEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.selecting && ev.pressed_button == Some(MouseButton::Left) {
            let at = self.index_at(ev.position.x);
            self.select_to(at, cx);
        }
    }

    fn mouse_up(&mut self, _ev: &MouseUpEvent, _window: &mut Window, _cx: &mut Context<Self>) {
        self.selecting = false;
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

/// Dropped mid-syllable (a palette, find bar or prompt closed before its blur could run): the IME drops its copy too.
impl Drop for TextInput {
    fn drop(&mut self) {
        if self.marked.is_some() {
            nook::ime::drop_composition();
        }
    }
}

/// The character boundary nearest to `x` on `line`, the end included (gpui's `closest_index_for_x` puts a click on
/// the left half of the last character after it). One pass over the glyphs.
fn nearest(text: &str, line: &ShapedLine, x: Pixels) -> usize {
    let glyphs = line.runs.iter().flat_map(|r| r.glyphs.iter()).map(|g| (g.index, g.position.x));
    let mut best = (text.len(), (line.width - x).abs());
    let mut last = None;
    for (i, gx) in glyphs.filter(|&(i, _)| text.is_char_boundary(i)) {
        // A character drawn with several glyphs is one place to put the caret: where its first glyph starts.
        if last == Some(i) {
            continue;
        }
        last = Some(i);
        let d = (gx - x).abs();
        if d < best.1 {
            best = (i, d);
        }
    }
    best.0
}

/// The text's scroll so the caret stays in sight in `width`: from `old`, moved only as far as needed, never past the
/// end of the text.
fn fit_scroll(old: Pixels, caret_x: Pixels, end: Pixels, width: Pixels) -> Pixels {
    let mut scroll = old;
    if caret_x - scroll > width {
        scroll = caret_x - width;
    }
    if caret_x < scroll {
        scroll = caret_x;
    }
    scroll.min((end - width).max(px(0.))).max(px(0.))
}

/// One line of plain text: control characters out (a pasted or IME-sent tab, escape, line break).
fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}

/// The character before `at` as the eye sees one (an emoji with its skin tone or joined family, a letter with its
/// accent): a step never lands inside one.
pub(crate) fn prev_char(text: &str, at: usize) -> usize {
    let mut c = unicode_segmentation::GraphemeCursor::new(at, text.len(), true);
    c.prev_boundary(text, 0).ok().flatten().unwrap_or(0)
}

pub(crate) fn next_char(text: &str, at: usize) -> usize {
    let mut c = unicode_segmentation::GraphemeCursor::new(at, text.len(), true);
    c.next_boundary(text, 0).ok().flatten().unwrap_or(text.len())
}

/// Ctrl+Left: back over spaces, then over the word before them.
pub(crate) fn prev_word(text: &str, at: usize) -> usize {
    let trimmed = text[..at].trim_end();
    trimmed.rfind(char::is_whitespace).map_or(0, |i| i + trimmed[i..].chars().next().map_or(1, char::len_utf8))
}

/// Ctrl+Right: over the word, then the spaces after it.
pub(crate) fn next_word(text: &str, at: usize) -> usize {
    let after = &text[at..];
    let word = after.find(char::is_whitespace).unwrap_or(after.len());
    let rest = &after[word..];
    at + word + (rest.len() - rest.trim_start().len())
}

impl EntityInputHandler for TextInput {
    fn text_for_range(&mut self, r: Range<usize>, actual: &mut Option<Range<usize>>, _w: &mut Window, _cx: &mut Context<Self>) -> Option<String> {
        let range = self.range_from_utf16(&r);
        actual.replace(self.range_to_utf16(&range));
        Some(self.text[range].to_string())
    }

    fn selected_text_range(&mut self, _ignore_disabled: bool, _w: &mut Window, _cx: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.range_to_utf16(&self.sel), reversed: self.reversed })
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
        let range = r.as_ref().map(|r| self.range_from_utf16(r)).or(self.marked.clone()).unwrap_or(self.sel.clone());
        self.replace(range, text, cx);
    }

    fn replace_and_mark_text_in_range(&mut self, r: Option<Range<usize>>, text: &str, new_sel: Option<Range<usize>>, _w: &mut Window, cx: &mut Context<Self>) {
        if r.is_none() && text.is_empty() && self.marked.is_none() {
            return;
        }
        let range = r.as_ref().map(|r| self.range_from_utf16(r)).or(self.marked.clone()).unwrap_or(self.sel.clone());
        let text = clean(text);
        self.text.replace_range(range.clone(), &text);
        self.marked = (!text.is_empty()).then(|| range.start..range.start + text.len());
        let start16 = self.utf16_at(range.start);
        let len16 = text.encode_utf16().count();
        self.sel = new_sel
            .map(|s| self.range_from_utf16(&(start16 + s.start.min(len16)..start16 + s.end.min(len16))))
            .unwrap_or(range.start + text.len()..range.start + text.len());
        self.reversed = false;
        cx.emit(InputEvent::Changed);
        cx.notify();
    }

    fn bounds_for_range(&mut self, r: Range<usize>, bounds: Bounds<Pixels>, window: &mut Window, _cx: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let range = self.range_from_utf16(&r);
        // The IME may ask between an edit and the next frame: then the text as it is now is shaped here, and scrolled
        // the way the next frame will scroll it.
        let fresh;
        let line = match (&self.layout, &self.font) {
            (Some(l), _) if l.text.as_str() == self.text && !self.layout_placeholder => l,
            (_, Some((font, size))) => {
                let run = TextRun { len: self.text.len(), font: font.clone(), color: rgb(c().fg).into(), background_color: None, underline: None, strikethrough: None };
                fresh = window.text_system().shape_line(self.text.clone().into(), *size, &[run], None);
                &fresh
            }
            _ => return None,
        };
        // The caret may have moved with the same text (the IME re-marking a syllable): scrolled for it either way.
        let scroll = fit_scroll(self.scroll, line.x_for_index(self.caret()), line.width, bounds.size.width - px(2.));
        let x = |i: usize| bounds.left() - scroll + line.x_for_index(i);
        Some(Bounds::from_corners(point(x(range.start), bounds.top()), point(x(range.end), bounds.bottom())))
    }

    fn character_index_for_point(&mut self, p: gpui::Point<Pixels>, _w: &mut Window, _cx: &mut Context<Self>) -> Option<usize> {
        let b = self.bounds?;
        let line = self.layout.as_ref()?;
        if line.text.as_str() != self.text {
            return None;
        }
        Some(self.utf16_at(nearest(&self.text, line, p.x - b.left() + self.scroll)))
    }
}

impl Render for TextInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .overflow_hidden()
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .child(Line { input: cx.entity() })
    }
}

/// The text, selection and caret, shaped and painted each frame; the input handler is registered here so the IME
/// knows where the text box is.
struct Line {
    input: Entity<TextInput>,
}

struct Prepaint {
    line: ShapedLine,
    font: (Font, Pixels),
    scroll: Pixels,
    caret: Option<Bounds<Pixels>>,
    selection: Option<Bounds<Pixels>>,
}

impl Element for Line {
    type RequestLayoutState = ();
    type PrepaintState = Prepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _id: Option<&GlobalElementId>, _i: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(&mut self, _id: Option<&GlobalElementId>, _i: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _r: &mut (), window: &mut Window, cx: &mut App) -> Prepaint {
        let input = self.input.read(cx);
        let style = window.text_style();
        let empty = input.text.is_empty();
        let (shown, color): (SharedString, Hsla) =
            if empty { (input.placeholder.clone(), rgb(c().muted).into()) } else { (input.text.clone().into(), style.color) };
        let run = TextRun { len: shown.len(), font: style.font(), color, background_color: None, underline: None, strikethrough: None };
        let runs = match &input.marked {
            Some(m) if !empty => vec![
                TextRun { len: m.start, ..run.clone() },
                TextRun { len: m.end - m.start, underline: Some(UnderlineStyle { color: Some(color), thickness: px(1.), wavy: false }), ..run.clone() },
                TextRun { len: shown.len() - m.end, ..run },
            ]
            .into_iter()
            .filter(|r| r.len > 0)
            .collect(),
            _ => vec![run],
        };
        let font_size = style.font_size.to_pixels(window.rem_size());
        let font = style.font();
        let line = window.text_system().shape_line(shown, font_size, &runs, None);
        // Keep the caret in sight: scroll right when it is past the box, left when it comes back, never past the end.
        let caret_x = if empty { px(0.) } else { line.x_for_index(input.caret()) };
        let end = if empty { px(0.) } else { line.width };
        let scroll = fit_scroll(input.scroll, caret_x, end, bounds.size.width - px(2.));
        let left = bounds.left() - scroll;
        let (caret, selection) = if input.sel.is_empty() || empty {
            (Some(Bounds::new(point(left + caret_x, bounds.top()), size(px(1.5), bounds.size.height))), None)
        } else {
            let (a, b) = (line.x_for_index(input.sel.start), line.x_for_index(input.sel.end));
            (None, Some(Bounds::from_corners(point(left + a, bounds.top()), point(left + b, bounds.bottom()))))
        };
        Prepaint { line, font: (font, font_size), scroll, caret, selection }
    }

    fn paint(&mut self, _id: Option<&GlobalElementId>, _i: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _r: &mut (), p: &mut Prepaint, window: &mut Window, cx: &mut App) {
        let focus = self.input.read(cx).focus.clone();
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.input.clone()), cx);
        let focused = focus.is_focused(window);
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if let Some(s) = p.selection {
                window.paint_quad(fill(s, Hsla::from(rgb(c().accent)).opacity(0.3)));
            }
            let _ = p.line.paint(point(bounds.left() - p.scroll, bounds.top()), window.line_height(), TextAlign::Left, None, window, cx);
            if focused && let Some(c) = p.caret {
                window.paint_quad(fill(c, rgb(crate::theme::c().fg)));
            }
        });
        let (line, scroll, font) = (p.line.clone(), p.scroll, p.font.clone());
        self.input.update(cx, |input, _| {
            input.layout_placeholder = input.text.is_empty();
            input.layout = Some(line);
            input.font = Some(font);
            input.bounds = Some(bounds);
            input.scroll = scroll;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_line_of_plain_text() {
        assert_eq!(clean("a\tb\x1bc\r\nd"), "abcd");
        assert_eq!(clean("작업 1"), "작업 1");
    }

    #[test]
    fn scroll_keeps_the_caret_in_sight() {
        let (w, end) = (px(100.), px(300.));
        // Typing past the right edge scrolls right; back inside, it stays.
        assert_eq!(fit_scroll(px(0.), px(150.), end, w), px(50.));
        assert_eq!(fit_scroll(px(50.), px(120.), end, w), px(50.));
        // Home scrolls back; a text that now fits is not left scrolled (Astra 12/14: Ctrl+A then a syllable).
        assert_eq!(fit_scroll(px(200.), px(0.), end, w), px(0.));
        assert_eq!(fit_scroll(px(200.), px(20.), px(20.), w), px(0.));
    }

    #[test]
    fn caret_steps_by_character_and_word() {
        let t = "작업 공간  abc";
        // Korean is three bytes a character: steps land on character starts.
        assert_eq!(next_char(t, 0), 3);
        assert_eq!(prev_char(t, 6), 3);
        assert_eq!(prev_char(t, 0), 0);
        assert_eq!(next_char(t, t.len()), t.len());
        // An emoji with a skin tone, a joined family, a heart with its colour selector: one step each.
        for e in ["👍🏽", "👨\u{200d}👩\u{200d}👧", "❤\u{fe0f}"] {
            let s = format!("a{e}b");
            assert_eq!(next_char(&s, 1), 1 + e.len(), "{e}");
            assert_eq!(prev_char(&s, 1 + e.len()), 1, "{e}");
        }
        // Words: over the spaces, then the word.
        let abc = t.find("abc").unwrap();
        assert_eq!(prev_word(t, t.len()), abc);
        assert_eq!(prev_word(t, abc), 7);
        assert_eq!(prev_word(t, 6), 0);
        assert_eq!(next_word(t, 0), 7);
        assert_eq!(next_word(t, 7), abc);
        assert_eq!(next_word(t, abc), t.len());
    }
}
