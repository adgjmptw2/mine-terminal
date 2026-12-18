//! Find in a pane (mine's find bar on xterm's search addon): the text as typed, or a regular expression; case ignored
//! unless asked. Going to the next / previous match searches the whole scrollback from the current one (around the
//! ends); matches are counted up to MAX_MATCHES ("1000+" past it); the matches on screen are drawn highlighted by the
//! terminal view.

use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Boundary, Column, Direction, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::Term;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::search::{Match, RegexIter, RegexSearch};

/// Counting stops here (xterm's search addon highlights up to 1000 too); going from match to match does not.
pub const MAX_MATCHES: usize = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The text changed: stay on the match that is selected if it still matches, else the next one.
    Stay,
    Next,
    Prev,
}

/// The pattern given to alacritty's search: escaped unless `regex`, its case rule pinned (alacritty's own rule is
/// "smart case", sensitive only when the text has a capital).
pub fn pattern(q: &str, case: bool, regex: bool) -> String {
    let body = if regex { q.to_string() } else { escape(q) };
    format!("(?{}){body}", if case { "-i" } else { "i" })
}

fn escape(q: &str) -> String {
    let mut out = String::with_capacity(q.len());
    for c in q.chars() {
        if "\\.+*?()|[]{}^$#&-~".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// None: not a valid regular expression ("식 오류").
pub fn build(q: &str, case: bool, regex: bool) -> Option<RegexSearch> {
    RegexSearch::new(&pattern(q, case, regex)).ok()
}

/// The matches from the oldest line to the newest, at most `cap`.
pub fn all<T>(term: &Term<T>, regex: &mut RegexSearch, cap: usize) -> Vec<Match> {
    let start = Point::new(term.topmost_line(), Column(0));
    let end = Point::new(term.bottommost_line(), term.last_column());
    RegexIter::new(start, end, Direction::Right, term, regex).take(cap).collect()
}

/// How far past the screen's edges a match cut by them is looked for.
const EDGE_ROWS: i32 = 4;

/// The start of the wrapped line `p` is on, EDGE_ROWS rows up at most: line_search_left without walking the whole of
/// a line wrapped over thousands of rows (every frame while the find bar is open).
fn line_start_within<T>(term: &Term<T>, p: Point) -> Point {
    let first = term.topmost_line().0.max(p.line.0 - EDGE_ROWS);
    let mut line = p.line.0;
    while line > first && term.grid()[Line(line - 1)][term.last_column()].flags.contains(Flags::WRAPLINE) {
        line -= 1;
    }
    Point::new(Line(line), Column(0))
}

/// The end of the wrapped line `p` is on, EDGE_ROWS rows down at most (line_search_right, bounded likewise).
fn line_end_within<T>(term: &Term<T>, p: Point) -> Point {
    let last = term.bottommost_line().0.min(p.line.0 + EDGE_ROWS);
    let mut line = p.line.0;
    while line < last && term.grid()[Line(line)][term.last_column()].flags.contains(Flags::WRAPLINE) {
        line += 1;
    }
    Point::new(Line(line), term.last_column())
}

/// The matches on screen (for drawing): searched from the start of the wrapped line the screen's top row belongs to
/// and to the end of the one its bottom row belongs to (a match cut by the screen's edge is still one).
pub fn visible<T>(term: &Term<T>, regex: &mut RegexSearch) -> Vec<Match> {
    let (top, bottom) = view(term);
    // At most a few rows beyond each edge (a long wrapped line is not searched whole), and the matches wholly off
    // screen do not count toward the limit.
    let (start, end) = (line_start_within(term, top), line_end_within(term, bottom));
    RegexIter::new(start, end, Direction::Right, term, regex).filter(|m| *m.end() >= top && *m.start() <= bottom).take(MAX_MATCHES).collect()
}

/// Whether `start..=end` is one of the matches that follow `after` (the end of the last one `visible` listed): the
/// current match when more than MAX_MATCHES are on screen. Found by going on from there as the list does, so a part
/// of a longer match (an alternation's shorter branch) is not one.
pub fn is_match_after<T>(term: &Term<T>, regex: &mut RegexSearch, after: Point, start: Point, end: Point) -> bool {
    // Searched no further than `visible` looks (the screen's last line and a few rows past it): a selection ending
    // beyond is no match shown, and a far end is not searched up to on every frame.
    let (_, bottom) = view(term);
    let stop = line_end_within(term, bottom);
    if start <= after || end > stop {
        return false;
    }
    // To that end, not the selection's own: a longer match running past it must be found as such.
    let from = after.add(term, Boundary::Grid, 1);
    RegexIter::new(from, stop, Direction::Right, term, regex).take_while(|m| *m.start() <= start).any(|m| *m.start() == start && *m.end() == end)
}

/// The match to select: from the one selected now (`current`, its start), else from the top of the screen (going
/// down) or its bottom (going up); around the ends of the scrollback.
pub fn step<T>(term: &Term<T>, regex: &mut RegexSearch, current: Option<Point>, step: Step) -> Option<Match> {
    let (top, bottom) = view(term);
    let (origin, dir) = match (step, current) {
        (Step::Stay, Some(c)) => (c, Direction::Right),
        (Step::Next, Some(c)) => (c.add(term, Boundary::None, 1), Direction::Right),
        (Step::Prev, Some(c)) => (c.sub(term, Boundary::None, 1), Direction::Left),
        (Step::Stay | Step::Next, None) => (top, Direction::Right),
        (Step::Prev, None) => (bottom, Direction::Left),
    };
    term.search_next(regex, origin, dir, Side::Left, None)
}

/// "i/N" for the selected range `sel` among `all` (counted up to MAX_MATCHES): "0/N" when it is not one of them (a
/// hand-made selection, even one starting where a match does), "1000+" past the count.
pub fn count_text(all: &[Match], sel: Option<&Match>) -> String {
    let i = sel.and_then(|s| all.iter().position(|m| m == s)).map_or(0, |i| i + 1);
    match (all.len() >= MAX_MATCHES, i) {
        (true, 0) => format!("{MAX_MATCHES}+"),
        (true, i) => format!("{i}/{MAX_MATCHES}+"),
        (false, i) => format!("{i}/{}", all.len()),
    }
}

/// Selects match `m` (copying then copies it) and scrolls it into sight.
pub fn select<T: EventListener>(term: &mut Term<T>, m: &Match) {
    let mut s = Selection::new(SelectionType::Simple, *m.start(), Side::Left);
    s.update(*m.end(), Side::Right);
    term.selection = Some(s);
    term.scroll_to_point(*m.start());
}

/// The start of the selection (the match selected last), if any.
pub fn current<T>(term: &Term<T>) -> Option<Point> {
    current_range(term).map(|r| *r.start())
}

/// The selected cells, first to last.
pub fn current_range<T>(term: &Term<T>) -> Option<Match> {
    term.selection.as_ref().and_then(|s| s.to_range(term)).map(|r| r.start..=r.end)
}

/// The first and last cell on screen.
pub fn view<T>(term: &Term<T>) -> (Point, Point) {
    let offset = term.grid().display_offset() as i32;
    (Point::new(Line(-offset), Column(0)), Point::new(Line(term.screen_lines() as i32 - 1 - offset), term.last_column()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::term::Config;
    use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};

    use crate::term_engine::Size;

    #[test]
    fn typed_text_is_literal_and_case_is_pinned() {
        assert_eq!(pattern("a.b", false, false), "(?i)a\\.b");
        assert_eq!(pattern("a.b", true, true), "(?-i)a.b");
        assert_eq!(pattern("[x](y)", false, false), "(?i)\\[x\\]\\(y\\)");
        assert!(build("findme123", false, false).is_some());
        assert!(build("한글", true, false).is_some());
        // An unfinished regular expression is "식 오류"; the same text typed plainly is fine.
        assert!(build("(", false, true).is_none());
        assert!(build("(", false, false).is_some());
        assert!(build("a-b#c&d~ $1 ^x", false, false).is_some());
    }

    /// A 20×4 terminal that printed `lines` (the older ones in the scrollback).
    fn term_with(lines: &[&str]) -> Term<VoidListener> {
        let mut term = Term::new(Config::default(), &Size { cols: 20, rows: 4 }, VoidListener);
        let mut p: Processor<StdSyncHandler> = Processor::new();
        p.advance(&mut term, lines.join("\r\n").as_bytes());
        term
    }

    #[test]
    fn a_match_past_the_listed_ones() {
        // "x abcd bc": with x listed last, abcd and the lone bc follow; the bc inside abcd is not a match.
        let term = term_with(&["x abcd bc"]);
        let mut re = build("abcd|bc", false, true).unwrap();
        let at = |c: usize| Point::new(Line(0), Column(c));
        assert!(is_match_after(&term, &mut re, at(0), at(2), at(5)));
        assert!(is_match_after(&term, &mut re, at(0), at(7), at(8)));
        assert!(!is_match_after(&term, &mut re, at(0), at(3), at(4)), "part of abcd");
        assert!(!is_match_after(&term, &mut re, at(5), at(2), at(5)), "before the last listed");
    }

    #[test]
    fn wrapped_lines_are_followed_a_few_rows_only() {
        // 20 columns, 4 rows: "a", then 200 y's wrapped over 10 rows (the last 4 on screen), then the prompt line.
        let term = term_with(&["a", &"y".repeat(200), "end"]);
        let (top, bottom) = view(&term);
        let start = line_start_within(&term, top);
        assert_eq!(start.line.0, top.line.0 - EDGE_ROWS, "the wrapped line starts further up: cut at EDGE_ROWS");
        assert_eq!(line_end_within(&term, bottom), Point::new(bottom.line, term.last_column()), "the last row ends its line");
        // From a row inside the wrapped run: its end, a few rows down.
        let inside = Point::new(Line(top.line.0 - 6), Column(0));
        assert_eq!(line_end_within(&term, inside).line.0, top.line.0 - 6 + EDGE_ROWS);
    }

    #[test]
    fn a_selection_far_below_is_not_searched_for() {
        // 4 rows on screen; the selection ends 20 lines further down than the screen reaches.
        let term = term_with(&["x abcd bc"]);
        let mut re = build("bc", false, false).unwrap();
        let at = |l: i32, c: usize| Point::new(Line(l), Column(c));
        assert!(!is_match_after(&term, &mut re, at(0, 0), at(0, 7), at(20, 1)));
    }

    #[test]
    fn steps_through_the_scrollback_and_around() {
        // needle on lines 0, 2, 5, 7 of 8; the screen shows the last four (4..=7).
        let mut term = term_with(&["needle 0", "x", "Needle 2", "x", "x", "needle 5", "x", "needle 7"]);
        let mut re = build("needle", false, false).unwrap();
        let line = |m: &Match| m.start().line.0;
        let all = all(&term, &mut re, MAX_MATCHES);
        assert_eq!(all.iter().map(line).collect::<Vec<_>>(), [-4, -2, 1, 3]);
        // Nothing selected: the first on screen going down, the last on screen going up.
        assert_eq!(step(&term, &mut re, None, Step::Next).as_ref().map(line), Some(1));
        assert_eq!(step(&term, &mut re, None, Step::Prev).as_ref().map(line), Some(3));
        // From a match: the same one while typing, then on, back, and around both ends.
        let at = |l: i32| Some(Point::new(Line(l), Column(0)));
        assert_eq!(step(&term, &mut re, at(1), Step::Stay).as_ref().map(line), Some(1));
        assert_eq!(step(&term, &mut re, at(1), Step::Next).as_ref().map(line), Some(3));
        assert_eq!(step(&term, &mut re, at(3), Step::Next).as_ref().map(line), Some(-4));
        assert_eq!(step(&term, &mut re, at(-4), Step::Prev).as_ref().map(line), Some(3));
        assert_eq!(step(&term, &mut re, at(1), Step::Prev).as_ref().map(line), Some(-2));
        // Case matters when asked.
        let mut exact = build("needle", true, false).unwrap();
        assert_eq!(super::all(&term, &mut exact, MAX_MATCHES).len(), 3);
        // Counting stops at the cap; going on does not.
        let capped = super::all(&term, &mut re, 2);
        assert_eq!(capped.len(), 2);
        assert_eq!(step(&term, &mut re, at(-2), Step::Next).as_ref().map(line), Some(1));
        // Selecting scrolls the match into sight.
        let first = all[0].clone();
        select(&mut term, &first);
        assert_eq!(current(&term), Some(*first.start()));
        assert_eq!(current_range(&term), Some(first.clone()));
        assert!(term.grid().display_offset() > 0);
    }

    #[test]
    fn counts_read_like_mine() {
        let m = |l: i32| Point::new(Line(l), Column(0))..=Point::new(Line(l), Column(3));
        let all = [m(0), m(2), m(5)];
        assert_eq!(count_text(&all, Some(&m(2))), "2/3");
        assert_eq!(count_text(&all, None), "0/3");
        // Part of a match selected by hand is not that match.
        let part = Point::new(Line(2), Column(0))..=Point::new(Line(2), Column(1));
        assert_eq!(count_text(&all, Some(&part)), "0/3");
        let many: Vec<Match> = (0..MAX_MATCHES as i32).map(m).collect();
        assert_eq!(count_text(&many, Some(&m(4))), "5/1000+");
        assert_eq!(count_text(&many, Some(&m(-1))), "1000+");
    }

    #[test]
    fn a_match_cut_by_the_top_of_the_screen_is_still_drawn() {
        // "needle" starts on the row above the screen and runs onto its first row.
        let term = term_with(&["xxxxxxxxxxxxxxxxxneedle", "needle", "x", "y"]);
        let mut re = build("needle", false, false).unwrap();
        let v = visible(&term, &mut re);
        assert_eq!(v.len(), 2, "{v:?}");
        // A thousand matches in the wrapped line above the screen: the ones on screen are still drawn.
        let term = term_with(&[&format!("{}x x", "x ".repeat(1000)), "B", "C", "D"]);
        let mut re = build("x", false, false).unwrap();
        let v = visible(&term, &mut re);
        assert!(v.iter().any(|m| m.start().line.0 == 0), "{}", v.len());
    }
}
