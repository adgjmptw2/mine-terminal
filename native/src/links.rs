//! Links in a pane (mine's xterm setup): ones a program marks itself (OSC 8, as Claude Code prints them) and plain
//! http(s) addresses (xterm's web-links pattern), a wrapped address across its rows. Ctrl+click opens one in the
//! browser, http and https only (`nook::ipc::safe_url`); a plain click selects as usual.

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Boundary, Column, Direction, Line, Point};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::Term;
use alacritty_terminal::term::search::{Match, RegexIter, RegexSearch};

/// xterm's web-links pattern (an address does not end in punctuation that usually follows it in prose), with a pair
/// of brackets allowed inside it (Wikipedia's ".../Rust_(programming_language)", ".../v1(beta)/index").
pub const URL: &str = r#"(https?|HTTPS?)://(?:[^\s"'!*(){}|\\^<>`]|\([^\s"'!*(){}|\\^<>`]*\))*(?:[^\s"':,.!?{}|\\^~\[\]`()<>]|\([^\s"'!*(){}|\\^<>`]*\))"#;

/// Characters no address holds (the first class of URL, brackets aside: a pair may sit inside one): a link candidate
/// needs one between it and a cut.
const STOPS: &str = "\"'!*{}|\\^<>`";

/// The wrapped line around `at`, at most MAX_LINK_CELLS of it each way, walked row by row (a line of a million
/// characters is not measured whole): its first and last cell, and whether it goes on past either. `evicted`: rows
/// have dropped off the top, so the oldest row may continue one that is gone (counted as cut).
fn around<T>(term: &Term<T>, at: Point, evicted: bool) -> (Point, Point, bool, bool) {
    let grid = term.grid();
    let last = term.last_column();
    let rows = MAX_LINK_CELLS / term.columns().max(1) + 1;
    let wraps = |line: Line| grid[line][last].flags.contains(Flags::WRAPLINE);
    let (mut top, mut bottom) = (at.line, at.line);
    for _ in 0..rows {
        if top <= term.topmost_line() || !wraps(top - 1) {
            break;
        }
        top -= 1;
    }
    for _ in 0..rows {
        if bottom >= term.bottommost_line() || !wraps(bottom) {
            break;
        }
        bottom += 1;
    }
    let cut_start = if top > term.topmost_line() { wraps(top - 1) } else { evicted };
    let cut_end = bottom < term.bottommost_line() && wraps(bottom);
    (Point::new(top, Column(0)), Point::new(bottom, last), cut_start, cut_end)
}

/// How far a link is followed from the cell under the pointer, each way (xterm's web-links looks about 2048
/// characters around): a line of a million characters is not searched whole on every Ctrl+mouse move.
const MAX_LINK_CELLS: usize = 2048;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub range: Match,
    pub uri: String,
}

pub fn url_regex() -> RegexSearch {
    RegexSearch::new(URL).expect("the URL pattern is valid")
}

/// The link under cell `at`: a marked one first, else a plain address. `evicted`: rows have dropped off the top, so
/// the oldest row kept may be the rest of a line whose start is gone (the engine notices it happen).
pub fn link_at<T>(term: &Term<T>, urls: &mut RegexSearch, at: Point, evicted: bool) -> Option<Link> {
    if at.line < term.topmost_line() || at.line > term.bottommost_line() || at.column > term.last_column() {
        return None;
    }
    if let Some(h) = term.grid()[at].hyperlink() {
        // The run of cells carrying the same link (ids tell two links to one address apart).
        let same = |p: Point| term.grid()[p].hyperlink().as_ref() == Some(&h);
        let (mut start, mut end) = (at, at);
        for _ in 0..MAX_LINK_CELLS {
            let before = start.sub(term, Boundary::Grid, 1);
            if before == start || !same(before) {
                break;
            }
            start = before;
        }
        for _ in 0..MAX_LINK_CELLS {
            let after = end.add(term, Boundary::Grid, 1);
            if after == end || !same(after) {
                break;
            }
            end = after;
        }
        return Some(Link { range: start..=end, uri: h.uri().to_string() });
    }
    // A plain address on the (wrapped) line under the pointer, looked for within MAX_LINK_CELLS of it.
    let (start, end, cut_start, cut_end) = around(term, at, evicted);
    let m = RegexIter::new(start, end, Direction::Right, term, urls).find(|m| m.contains(&at))?;
    // Where the window cut the line, the address may go on past it (or this may be the tail of a longer one): only
    // one with something no address holds (a space, a quote ...) between it and the cut is taken.
    let stop = |s: String| s.chars().any(|c| c.is_whitespace() || STOPS.contains(c));
    if cut_start && (*m.start() == start || !stop(term.bounds_to_string(start, m.start().sub(term, Boundary::Grid, 1)))) {
        return None;
    }
    if cut_end && (*m.end() == end || !stop(term.bounds_to_string(m.end().add(term, Boundary::Grid, 1), end))) {
        return None;
    }
    let uri = term.bounds_to_string(*m.start(), *m.end());
    Some(Link { range: m, uri })
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::term::Config;
    use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};

    use crate::term_engine::Size;

    fn term_with(text: &str, cols: usize) -> Term<VoidListener> {
        let mut term = Term::new(Config::default(), &Size { cols, rows: 6 }, VoidListener);
        let mut p: Processor<StdSyncHandler> = Processor::new();
        p.advance(&mut term, text.as_bytes());
        term
    }

    fn at(line: i32, col: usize) -> Point {
        Point::new(Line(line), Column(col))
    }

    #[test]
    fn plain_addresses_without_trailing_punctuation() {
        let term = term_with("see https://example.com/a?b=1. ok", 40);
        let mut re = url_regex();
        let link = link_at(&term, &mut re, at(0, 10), false).unwrap();
        assert_eq!(link.uri, "https://example.com/a?b=1");
        assert_eq!(link.range, at(0, 4)..=at(0, 28));
        assert_eq!(link_at(&term, &mut re, at(0, 1), false), None);
        assert_eq!(link_at(&term, &mut re, at(0, 31), false), None);
    }

    #[test]
    fn a_wrapped_address_is_one_link() {
        // 20 columns: the address runs from row 0 into row 1.
        let term = term_with("go http://a.example/long/path/x here", 20);
        let mut re = url_regex();
        let link = link_at(&term, &mut re, at(1, 2), false).unwrap();
        assert_eq!(link.uri, "http://a.example/long/path/x");
        assert_eq!(link_at(&term, &mut re, at(0, 5), false).unwrap().uri, link.uri);
    }

    #[test]
    fn a_very_long_line_is_searched_near_the_pointer_only() {
        // 100 columns, 5000 x then an address then 5000 x: one wrapped line of 101 rows.
        let mut text = "x".repeat(5000);
        text.push_str(" https://far.example/y ");
        text.push_str(&"x".repeat(5000));
        let mut term = Term::new(Config { scrolling_history: 1000, ..Config::default() }, &Size { cols: 100, rows: 6 }, VoidListener);
        let mut p: Processor<StdSyncHandler> = Processor::new();
        p.advance(&mut term, text.as_bytes());
        let mut re = url_regex();
        // The address is 5001 cells into the line: rows 50 below its first.
        let first = term.topmost_line();
        let link = link_at(&term, &mut re, Point::new(first + 50, Column(10)), false).unwrap();
        assert_eq!(link.uri, "https://far.example/y");
        // The end of an address longer than the window (cut with no space before it): not a link, nor a part of it.
        let mut long = "https://outer.example/".to_string();
        long.push_str(&"a".repeat(5000));
        long.push_str("https://inner.example/x");
        let mut term = Term::new(Config { scrolling_history: 1000, ..Config::default() }, &Size { cols: 100, rows: 6 }, VoidListener);
        p.advance(&mut term, long.as_bytes());
        let last = term.bottommost_line();
        let inner_col = (long.len() - "https://inner.example/x".len()) % 100;
        assert_eq!(link_at(&term, &mut re, Point::new(last, Column(inner_col + 3)), false), None);
        // Within the window of a shorter one, the whole address (outer to inner) is the link.
        let mut short = "https://outer.example/".to_string();
        short.push_str(&"a".repeat(1000));
        short.push_str("https://inner.example/x");
        let mut term = Term::new(Config { scrolling_history: 1000, ..Config::default() }, &Size { cols: 100, rows: 6 }, VoidListener);
        p.advance(&mut term, short.as_bytes());
        let col = (short.len() - 3) % 100;
        assert_eq!(link_at(&term, &mut re, Point::new(term.bottommost_line(), Column(col)), false).unwrap().uri, short);
    }

    #[test]
    fn a_line_whose_start_dropped_off_is_cut() {
        // No scrollback, 21 rows: the first row of a 22-row line is gone; what is left starts with another scheme.
        let mut text = "https://outer.example/".to_string();
        text.push_str(&"a".repeat(78));
        text.push_str("https://inner.example/");
        text.push_str(&"b".repeat(2050));
        let mut term = Term::new(Config { scrolling_history: 0, ..Config::default() }, &Size { cols: 100, rows: 21 }, VoidListener);
        let mut p: Processor<StdSyncHandler> = Processor::new();
        p.advance(&mut term, text.as_bytes());
        let mut re = url_regex();
        assert_eq!(link_at(&term, &mut re, at(20, 71), true), None);
        // A whole address on the first row of a terminal that never dropped a row is a link (no scrollback too).
        let mut term = Term::new(Config { scrolling_history: 0, ..Config::default() }, &Size { cols: 100, rows: 21 }, VoidListener);
        p.advance(&mut term, b"https://example.com");
        assert_eq!(link_at(&term, &mut re, at(0, 8), false).unwrap().uri, "https://example.com");
    }

    #[test]
    fn marked_links_carry_their_own_address() {
        let term = term_with("\x1b]8;;https://docs.example/x\x1b\\the docs\x1b]8;;\x1b\\ after", 40);
        let mut re = url_regex();
        let link = link_at(&term, &mut re, at(0, 4), false).unwrap();
        assert_eq!(link.uri, "https://docs.example/x");
        assert_eq!(link.range, at(0, 0)..=at(0, 7));
        assert_eq!(link_at(&term, &mut re, at(0, 10), false), None);
    }

    #[test]
    fn brackets_inside_an_address_are_part_of_it() {
        let term = term_with("see https://example.com/docs/v1(beta)/index ok", 60);
        let mut re = url_regex();
        assert_eq!(link_at(&term, &mut re, at(0, 30), false).unwrap().uri, "https://example.com/docs/v1(beta)/index");
        let term = term_with("(https://a.example/x) after", 40);
        assert_eq!(link_at(&term, &mut re, at(0, 5), false).unwrap().uri, "https://a.example/x");
    }
}
