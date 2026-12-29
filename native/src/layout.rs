//! Split layout of one tab as a plain tree, ported from mine's ui/layout.js (same rules, same tests).
//!
//!   leaf:  Pane(id)
//!   split: Split { dir, ratio, a, b } — Row = side by side (a left, b right); Col = stacked (a top, b bottom);
//!          ratio = a's share, 0..1.
//!
//! Every function returns a new tree; inputs are never changed.

pub type PaneId = u32;

pub const MIN_RATIO: f32 = 0.08;
/// No pane narrower or shorter than this share of the whole (a divider drag stops there).
pub const MIN_LEAF: f32 = 0.05;
/// How much Alt+Shift+Arrow moves a divider (a share of the split it belongs to).
pub const RESIZE_STEP: f32 = 0.04;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Row,
    Col,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    A,
    B,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Pane(PaneId),
    Split { dir: Dir, ratio: f32, a: Box<Node>, b: Box<Node> },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub const UNIT: Rect = Rect { x: 0., y: 0., w: 1., h: 1. };

/// A line between two halves of a split, in the same units as `rects`; `bx` is the split's own box.
#[derive(Clone, Debug, PartialEq)]
pub struct Divider {
    pub path: Vec<Step>,
    pub dir: Dir,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub bx: Rect,
}

impl Node {
    pub fn pane_ids(&self) -> Vec<PaneId> {
        match self {
            Node::Pane(id) => vec![*id],
            Node::Split { a, b, .. } => {
                let mut v = a.pane_ids();
                v.extend(b.pane_ids());
                v
            }
        }
    }

    /// Replaces pane `id` with a split holding it and a new pane `new_id` (after it: right for Row, below for Col).
    pub fn split(&self, id: PaneId, dir: Dir, new_id: PaneId) -> Node {
        match self {
            Node::Pane(p) if *p == id => {
                Node::Split { dir, ratio: 0.5, a: Box::new(self.clone()), b: Box::new(Node::Pane(new_id)) }
            }
            Node::Pane(_) => self.clone(),
            Node::Split { dir: d, ratio, a, b } => Node::Split {
                dir: *d,
                ratio: *ratio,
                a: Box::new(a.split(id, dir, new_id)),
                b: Box::new(b.split(id, dir, new_id)),
            },
        }
    }

    /// Pane `id` swapped for pane `new_id` in the same place (sizes kept).
    pub fn replace(&self, id: PaneId, new_id: PaneId) -> Node {
        match self {
            Node::Pane(p) if *p == id => Node::Pane(new_id),
            Node::Pane(_) => self.clone(),
            Node::Split { dir, ratio, a, b } => {
                Node::Split { dir: *dir, ratio: *ratio, a: Box::new(a.replace(id, new_id)), b: Box::new(b.replace(id, new_id)) }
            }
        }
    }

    /// Removes pane `id`; its sibling takes the parent's place. None when the last pane goes.
    pub fn remove(&self, id: PaneId) -> Option<Node> {
        match self {
            Node::Pane(p) => (*p != id).then(|| self.clone()),
            Node::Split { dir, ratio, a, b } => match (a.remove(id), b.remove(id)) {
                (None, rest) | (rest, None) => rest,
                (Some(a), Some(b)) => Some(Node::Split { dir: *dir, ratio: *ratio, a: Box::new(a), b: Box::new(b) }),
            },
        }
    }

    /// Rectangles for every pane inside `bx`, in tree order.
    pub fn rects(&self, bx: Rect) -> Vec<(PaneId, Rect)> {
        let mut out = Vec::new();
        self.rects_into(bx, &mut out);
        out
    }

    fn rects_into(&self, bx: Rect, out: &mut Vec<(PaneId, Rect)>) {
        match self {
            Node::Pane(id) => out.push((*id, bx)),
            Node::Split { dir, ratio, a, b } => {
                let (ra, rb) = halves(bx, *dir, *ratio);
                a.rects_into(ra, out);
                b.rects_into(rb, out);
            }
        }
    }

    /// Where pane `id` is, in words: "왼쪽", "오른쪽 위"; "" when it is alone. Panes the words do not tell apart are
    /// numbered, in tree order.
    pub fn place(&self, id: PaneId) -> String {
        let word = |r: &Rect| {
            let one = |a: f32, len: f32, first: &'static str, last: &'static str| match (a < 0.01, a + len > 0.99) {
                (true, true) => "",
                (true, false) => first,
                (false, true) => last,
                _ => "가운데",
            };
            let mut w = vec![one(r.x, r.w, "왼쪽", "오른쪽"), one(r.y, r.h, "위", "아래")];
            w.retain(|x| !x.is_empty());
            w.dedup();
            w.join(" ")
        };
        let all: Vec<(PaneId, String)> = self.rects(UNIT).iter().map(|(p, r)| (*p, word(r))).collect();
        let Some((_, mine)) = all.iter().find(|(p, _)| *p == id) else { return String::new() };
        let same: Vec<PaneId> = all.iter().filter(|(_, w)| w == mine).map(|(p, _)| *p).collect();
        match same.iter().position(|p| *p == id) {
            Some(i) if same.len() > 1 => format!("{mine} {}", i + 1),
            _ => mine.clone(),
        }
    }

    /// Divider lines between split halves, outermost first.
    pub fn dividers(&self, bx: Rect) -> Vec<Divider> {
        let mut out = Vec::new();
        self.dividers_into(bx, Vec::new(), &mut out);
        out
    }

    fn dividers_into(&self, bx: Rect, path: Vec<Step>, out: &mut Vec<Divider>) {
        let Node::Split { dir, ratio, a, b } = self else { return };
        let (ra, rb) = halves(bx, *dir, *ratio);
        match dir {
            Dir::Row => out.push(Divider { path: path.clone(), dir: *dir, x: bx.x + ra.w, y: bx.y, w: 0., h: bx.h, bx }),
            Dir::Col => out.push(Divider { path: path.clone(), dir: *dir, x: bx.x, y: bx.y + ra.h, w: bx.w, h: 0., bx }),
        }
        let mut pa = path.clone();
        pa.push(Step::A);
        a.dividers_into(ra, pa, out);
        let mut pb = path;
        pb.push(Step::B);
        b.dividers_into(rb, pb, out);
    }

    /// Sets the ratio of the split at `path` (steps from the root), kept within MIN_RATIO of either end; refused when
    /// it would leave a pane narrower or shorter than MIN_LEAF of the whole (splits inside splits, each at its
    /// minimum, would leave one with no room at all) and the tree was not like that already.
    #[cfg(test)]
    pub fn set_ratio(&self, path: &[Step], ratio: f32) -> Node {
        self.set_ratio_within(path, ratio, (MIN_LEAF, MIN_LEAF))
    }

    /// `set_ratio` with the least width and height a pane keeps, as shares of the whole (the workspace's come from
    /// pixels: a card's head and a couple of rows).
    pub fn set_ratio_within(&self, path: &[Step], ratio: f32, (min_w, min_h): (f32, f32)) -> Node {
        let n = self.set_ratio_any(path, ratio);
        // How far the tightest pane is below the least (0 when none is).
        let short = |t: &Node| t.rects(UNIT).iter().map(|(_, r)| (min_w - r.w).max(min_h - r.h)).fold(0f32, f32::max);
        let after = short(&n);
        if after <= 1e-6 || after <= short(self) + 1e-6 { n } else { self.clone() }
    }

    fn set_ratio_any(&self, path: &[Step], ratio: f32) -> Node {
        match self {
            Node::Pane(_) => self.clone(),
            Node::Split { dir, ratio: r, a, b } => match path.split_first() {
                None => Node::Split { dir: *dir, ratio: clamp_ratio(ratio), a: a.clone(), b: b.clone() },
                Some((Step::A, rest)) => Node::Split { dir: *dir, ratio: *r, a: Box::new(a.set_ratio_any(rest, ratio)), b: b.clone() },
                Some((Step::B, rest)) => Node::Split { dir: *dir, ratio: *r, a: a.clone(), b: Box::new(b.set_ratio_any(rest, ratio)) },
            },
        }
    }

    /// The split at `path`, if there is one.
    pub fn at(&self, path: &[Step]) -> Option<&Node> {
        match (self, path.split_first()) {
            (_, None) => Some(self),
            (Node::Split { a, .. }, Some((Step::A, rest))) => a.at(rest),
            (Node::Split { b, .. }, Some((Step::B, rest))) => b.at(rest),
            _ => None,
        }
    }

    pub fn ratio(&self) -> Option<f32> {
        match self {
            Node::Split { ratio, .. } => Some(*ratio),
            Node::Pane(_) => None,
        }
    }

    pub fn path_to(&self, id: PaneId) -> Option<Vec<Step>> {
        match self {
            Node::Pane(p) => (*p == id).then(Vec::new),
            Node::Split { a, b, .. } => {
                if let Some(mut p) = a.path_to(id) {
                    p.insert(0, Step::A);
                    Some(p)
                } else if let Some(mut p) = b.path_to(id) {
                    p.insert(0, Step::B);
                    Some(p)
                } else {
                    None
                }
            }
        }
    }

    /// Grows pane `id` toward `side` by `delta` (a share of the split it belongs to): moves the nearest enclosing
    /// divider on that side. Unchanged when the pane has no divider there.
    #[cfg(test)]
    pub fn resize(&self, id: PaneId, side: Side, delta: f32) -> Node {
        self.resize_within(id, side, delta, (MIN_LEAF, MIN_LEAF))
    }

    pub fn resize_within(&self, id: PaneId, side: Side, delta: f32, min: (f32, f32)) -> Node {
        let dir = if matches!(side, Side::Left | Side::Right) { Dir::Row } else { Dir::Col };
        // The pane must be in `a` to move the divider right/down, in `b` to move it left/up.
        let want = if matches!(side, Side::Right | Side::Down) { Step::A } else { Step::B };
        let Some(path) = self.path_to(id) else { return self.clone() };
        for i in (0..path.len()).rev() {
            let parent_path = &path[..i];
            if let Some(Node::Split { dir: d, ratio, .. }) = self.at(parent_path)
                && *d == dir
                && path[i] == want
            {
                let sign = if want == Step::A { 1. } else { -1. };
                return self.set_ratio_within(parent_path, ratio + sign * delta, min);
            }
        }
        self.clone()
    }

    /// The pane next to `id` toward `side`, picked by overlap on the other axis, then by distance.
    pub fn neighbor(&self, id: PaneId, side: Side) -> Option<PaneId> {
        let all = self.rects(UNIT);
        let r = all.iter().find(|(p, _)| *p == id)?.1;
        let eps = 1e-6;
        let mut best = None;
        let mut best_score = f32::NEG_INFINITY;
        for (other, o) in &all {
            if *other == id {
                continue;
            }
            let (gap, overlap) = match side {
                Side::Left | Side::Right => (
                    if side == Side::Left { r.x - (o.x + o.w) } else { o.x - (r.x + r.w) },
                    (r.y + r.h).min(o.y + o.h) - r.y.max(o.y),
                ),
                Side::Up | Side::Down => (
                    if side == Side::Up { r.y - (o.y + o.h) } else { o.y - (r.y + r.h) },
                    (r.x + r.w).min(o.x + o.w) - r.x.max(o.x),
                ),
            };
            if gap < -eps || overlap <= eps {
                continue;
            }
            // The nearest first (a pane touching this one before one further on), then the most overlap.
            let score = overlap - gap.max(0.).div_euclid(eps.max(1e-4)).min(1e6) * 1e3;
            if score > best_score {
                best_score = score;
                best = Some(*other);
            }
        }
        best
    }
}

fn halves(bx: Rect, dir: Dir, ratio: f32) -> (Rect, Rect) {
    match dir {
        Dir::Row => {
            let wa = bx.w * ratio;
            (Rect { w: wa, ..bx }, Rect { x: bx.x + wa, w: bx.w - wa, ..bx })
        }
        Dir::Col => {
            let ha = bx.h * ratio;
            (Rect { h: ha, ..bx }, Rect { y: bx.y + ha, h: bx.h - ha, ..bx })
        }
    }
}

fn clamp_ratio(r: f32) -> f32 {
    r.clamp(MIN_RATIO, 1. - MIN_RATIO)
}

#[cfg(test)]
mod tests {
    //! ui/tests/layout.test.mjs, case for case.
    use super::*;

    fn three() -> Node {
        Node::Pane(1).split(1, Dir::Row, 2).split(2, Dir::Col, 3)
    }

    #[test]
    fn split_and_remove_keep_the_other_panes() {
        let t = three();
        assert_eq!(t.pane_ids(), [1, 2, 3]);
        let t = t.remove(2).unwrap();
        assert_eq!(t.pane_ids(), [1, 3]);
        assert!(matches!(t, Node::Split { dir: Dir::Row, .. }), "the sibling took the parent's place");
        let t = t.remove(1).unwrap();
        assert_eq!(t, Node::Pane(3));
        assert_eq!(t.remove(3), None);
    }

    #[test]
    fn a_place_in_words() {
        let words = |t: &Node| t.pane_ids().into_iter().map(|id| t.place(id)).collect::<Vec<_>>();
        assert_eq!(words(&Node::Pane(1)), [""]);
        assert_eq!(words(&Node::Pane(1).split(1, Dir::Row, 2)), ["왼쪽", "오른쪽"]);
        assert_eq!(words(&Node::Pane(1).split(1, Dir::Col, 2).set_ratio(&[], 0.3)), ["위", "아래"]);
        assert_eq!(words(&three()), ["왼쪽", "오른쪽 위", "오른쪽 아래"]);
        assert_eq!(words(&three().split(1, Dir::Row, 4)), ["왼쪽", "가운데", "오른쪽 위", "오른쪽 아래"]);
        // Four beside each other: two in the middle.
        assert_eq!(words(&Node::Pane(1).split(1, Dir::Row, 2).split(1, Dir::Row, 3).split(2, Dir::Row, 4)), ["왼쪽", "가운데 1", "가운데 2", "오른쪽"]);
        assert_eq!(three().place(9), "");
    }

    #[test]
    fn replace_keeps_the_place_and_sizes() {
        let t = three().set_ratio(&[], 0.3);
        let r = t.replace(2, 9);
        assert_eq!(r.pane_ids(), [1, 9, 3]);
        let bx = Rect { x: 0., y: 0., w: 100., h: 50. };
        let (before, after) = (t.rects(bx), r.rects(bx));
        assert_eq!(before[1].1, after[1].1);
        assert_eq!(t.replace(7, 8), t, "an unknown pane changes nothing");
    }

    #[test]
    fn rects_cover_the_box_without_gaps() {
        let r = three().rects(Rect { x: 0., y: 0., w: 100., h: 50. });
        assert_eq!(r[0], (1, Rect { x: 0., y: 0., w: 50., h: 50. }));
        assert_eq!(r[1], (2, Rect { x: 50., y: 0., w: 50., h: 25. }));
        assert_eq!(r[2], (3, Rect { x: 50., y: 25., w: 50., h: 25. }));
        assert_eq!(three().dividers(UNIT).len(), 2);
    }

    #[test]
    fn neighbor_follows_the_layout() {
        let t = three();
        assert_eq!(t.neighbor(1, Side::Right), Some(2));
        assert_eq!(t.neighbor(3, Side::Left), Some(1));
        assert_eq!(t.neighbor(2, Side::Down), Some(3));
        assert_eq!(t.neighbor(3, Side::Up), Some(2));
        assert_eq!(t.neighbor(1, Side::Left), None);
    }

    #[test]
    fn resize_moves_the_nearest_divider_on_that_side_and_clamps() {
        let t = Node::Pane(1).split(1, Dir::Row, 2);
        let t = t.resize(1, Side::Right, 0.1);
        assert!((t.ratio().unwrap() - 0.6).abs() < 1e-6);
        let t = t.resize(2, Side::Left, 0.2);
        assert!((t.ratio().unwrap() - 0.4).abs() < 1e-6);
        let same = t.resize(1, Side::Left, 0.5);
        assert_eq!(same, t, "pane 1 has no divider on its left: unchanged");
        let t = t.set_ratio(&[], 5.);
        assert_eq!(t.ratio(), Some(1. - MIN_RATIO));
    }

    #[test]
    fn inputs_are_not_modified() {
        let t = Node::Pane(1).split(1, Dir::Row, 2);
        let copy = t.clone();
        let _ = t.split(2, Dir::Col, 3);
        let _ = t.remove(1);
        let _ = t.resize(1, Side::Right, 0.2);
        assert_eq!(t, copy);
    }

    #[test]
    fn dividers_carry_their_path_and_box() {
        let d = three().dividers(UNIT);
        assert_eq!(d[0].path, Vec::<Step>::new());
        assert_eq!((d[0].dir, d[0].x), (Dir::Row, 0.5));
        assert_eq!(d[1].path, vec![Step::B]);
        assert_eq!((d[1].dir, d[1].y, d[1].bx.x), (Dir::Col, 0.5, 0.5));
    }

    #[test]
    fn no_pane_is_squeezed_to_nothing_and_the_nearest_neighbor_comes_first() {
        // Left split again inside; both dividers dragged to their ends: the leftmost keeps MIN_LEAF of the width.
        let t = Node::Pane(1).split(1, Dir::Row, 2).split(1, Dir::Row, 3);
        let t = t.set_ratio(&[Step::A], 0.).set_ratio(&[], 0.);
        let least = t.rects(UNIT).iter().map(|(_, r)| r.w).fold(f32::INFINITY, f32::min);
        assert!(least >= MIN_LEAF - 1e-6, "{least}");
        // A thin column between: Alt+Right from the left goes to it, not past it.
        let t = Node::Pane(1).split(1, Dir::Row, 4).set_ratio(&[], 0.6);
        let t = t.split(4, Dir::Row, 9).set_ratio(&[Step::B], 0.1).split(4, Dir::Col, 5);
        let n = t.neighbor(1, Side::Right);
        assert!(matches!(n, Some(4) | Some(5)), "{n:?}");
    }
}
