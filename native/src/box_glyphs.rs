//! Box drawing (U+2500–257F) and block elements (U+2580–259F) drawn as shapes that fill their cell, as xterm.js's
//! customGlyphs (mine), Windows Terminal and alacritty do: lines join across cells and rows and blocks leave no seams,
//! whatever the font (a font's │ stops short of a tall line, its █ leaves a gap). Characters left out (single and
//! double lines mixed in one cell) stay with the font.

use gpui::{Bounds, Hsla, PathBuilder, Pixels, Window, fill, point, px, size};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Glyph {
    /// Line weights toward up, right, down and left: 0 none, 1 light, 2 heavy, 3 double.
    Lines([u8; 4]),
    /// `n` dashes along a line, across the cell or down it.
    Dashes { vertical: bool, heavy: bool, n: u8 },
    /// A rounded corner joining the middle of two sides: ╭ (right, down), ╮ (left, down), ╯ (left, up), ╰ (right, up).
    Arc { right: bool, down: bool },
    /// ╱, ╲ or both (╳).
    Diagonal { rising: bool, falling: bool },
    /// Parts of the cell in eighths (x0, y0, x1, y1), at an opacity (the shades ░▒▓).
    Block(&'static [[u8; 4]], f32),
}

/// Light and heavy lines, U+2500..=254B (the dashes 2504..250B are `Dashes`).
const LINES: [[u8; 4]; 0x4C] = [
    [0, 1, 0, 1], [0, 2, 0, 2], [1, 0, 1, 0], [2, 0, 2, 0], // ─ ━ │ ┃
    [0; 4], [0; 4], [0; 4], [0; 4], [0; 4], [0; 4], [0; 4], [0; 4], // ┄ ┅ ┆ ┇ ┈ ┉ ┊ ┋
    [0, 1, 1, 0], [0, 2, 1, 0], [0, 1, 2, 0], [0, 2, 2, 0], // ┌ ┍ ┎ ┏
    [0, 0, 1, 1], [0, 0, 1, 2], [0, 0, 2, 1], [0, 0, 2, 2], // ┐ ┑ ┒ ┓
    [1, 1, 0, 0], [1, 2, 0, 0], [2, 1, 0, 0], [2, 2, 0, 0], // └ ┕ ┖ ┗
    [1, 0, 0, 1], [1, 0, 0, 2], [2, 0, 0, 1], [2, 0, 0, 2], // ┘ ┙ ┚ ┛
    [1, 1, 1, 0], [1, 2, 1, 0], [2, 1, 1, 0], [1, 1, 2, 0], [2, 1, 2, 0], [2, 2, 1, 0], [1, 2, 2, 0], [2, 2, 2, 0], // ├ ┝ ┞ ┟ ┠ ┡ ┢ ┣
    [1, 0, 1, 1], [1, 0, 1, 2], [2, 0, 1, 1], [1, 0, 2, 1], [2, 0, 2, 1], [2, 0, 1, 2], [1, 0, 2, 2], [2, 0, 2, 2], // ┤ ┥ ┦ ┧ ┨ ┩ ┪ ┫
    [0, 1, 1, 1], [0, 1, 1, 2], [0, 2, 1, 1], [0, 2, 1, 2], [0, 1, 2, 1], [0, 1, 2, 2], [0, 2, 2, 1], [0, 2, 2, 2], // ┬ ┭ ┮ ┯ ┰ ┱ ┲ ┳
    [1, 1, 0, 1], [1, 1, 0, 2], [1, 2, 0, 1], [1, 2, 0, 2], [2, 1, 0, 1], [2, 1, 0, 2], [2, 2, 0, 1], [2, 2, 0, 2], // ┴ ┵ ┶ ┷ ┸ ┹ ┺ ┻
    [1, 1, 1, 1], [1, 1, 1, 2], [1, 2, 1, 1], [1, 2, 1, 2], [2, 1, 1, 1], [1, 1, 2, 1], [2, 1, 2, 1], [2, 1, 1, 2], // ┼ ┽ ┾ ┿ ╀ ╁ ╂ ╃
    [2, 2, 1, 1], [1, 1, 2, 2], [1, 2, 2, 1], [2, 2, 1, 2], [1, 2, 2, 2], [2, 1, 2, 2], [2, 2, 2, 1], [2, 2, 2, 2], // ╄ ╅ ╆ ╇ ╈ ╉ ╊ ╋
];

/// Half lines and light-heavy lines, U+2574..=257F.
const HALVES: [[u8; 4]; 12] = [
    [0, 0, 0, 1], [1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], // ╴ ╵ ╶ ╷
    [0, 0, 0, 2], [2, 0, 0, 0], [0, 2, 0, 0], [0, 0, 2, 0], // ╸ ╹ ╺ ╻
    [0, 2, 0, 1], [1, 0, 2, 0], [0, 1, 0, 2], [2, 0, 1, 0], // ╼ ╽ ╾ ╿
];

const FULL: &[[u8; 4]] = &[[0, 0, 8, 8]];

/// The block elements, U+2580..=259F (eighths of the cell).
const BLOCKS: [&[[u8; 4]]; 32] = [
    &[[0, 0, 8, 4]], &[[0, 7, 8, 8]], &[[0, 6, 8, 8]], &[[0, 5, 8, 8]], // ▀ ▁ ▂ ▃
    &[[0, 4, 8, 8]], &[[0, 3, 8, 8]], &[[0, 2, 8, 8]], &[[0, 1, 8, 8]], // ▄ ▅ ▆ ▇
    FULL, &[[0, 0, 7, 8]], &[[0, 0, 6, 8]], &[[0, 0, 5, 8]], // █ ▉ ▊ ▋
    &[[0, 0, 4, 8]], &[[0, 0, 3, 8]], &[[0, 0, 2, 8]], &[[0, 0, 1, 8]], // ▌ ▍ ▎ ▏
    &[[4, 0, 8, 8]], FULL, FULL, FULL, // ▐ ░ ▒ ▓ (the shades: FULL at an opacity)
    &[[0, 0, 8, 1]], &[[7, 0, 8, 8]], &[[0, 4, 4, 8]], &[[4, 4, 8, 8]], // ▔ ▕ ▖ ▗
    &[[0, 0, 4, 4]], &[[0, 0, 4, 8], [4, 4, 8, 8]], &[[0, 0, 4, 4], [4, 4, 8, 8]], &[[0, 0, 8, 4], [0, 4, 4, 8]], // ▘ ▙ ▚ ▛
    &[[0, 0, 8, 4], [4, 4, 8, 8]], &[[4, 0, 8, 4]], &[[4, 0, 8, 4], [0, 4, 4, 8]], &[[4, 0, 8, 4], [0, 4, 8, 8]], // ▜ ▝ ▞ ▟
];

/// The shape `c` is drawn as, or None to leave it to the font.
pub fn glyph(c: char) -> Option<Glyph> {
    let u = c as u32;
    Some(match u {
        0x2504..=0x250B => {
            let i = u - 0x2504;
            Glyph::Dashes { vertical: i % 4 >= 2, heavy: i % 2 == 1, n: if i < 4 { 3 } else { 4 } }
        }
        0x2500..=0x254B => Glyph::Lines(LINES[(u - 0x2500) as usize]),
        0x254C..=0x254F => {
            let i = u - 0x254C;
            Glyph::Dashes { vertical: i >= 2, heavy: i % 2 == 1, n: 2 }
        }
        // Doubles alone; single and double mixed in one cell (╒ ╓ ╞ ╤ …) stay with the font.
        0x2550 => Glyph::Lines([0, 3, 0, 3]),
        0x2551 => Glyph::Lines([3, 0, 3, 0]),
        0x2554 => Glyph::Lines([0, 3, 3, 0]),
        0x2557 => Glyph::Lines([0, 0, 3, 3]),
        0x255A => Glyph::Lines([3, 3, 0, 0]),
        0x255D => Glyph::Lines([3, 0, 0, 3]),
        0x2560 => Glyph::Lines([3, 3, 3, 0]),
        0x2563 => Glyph::Lines([3, 0, 3, 3]),
        0x2566 => Glyph::Lines([0, 3, 3, 3]),
        0x2569 => Glyph::Lines([3, 3, 0, 3]),
        0x256C => Glyph::Lines([3, 3, 3, 3]),
        0x256D => Glyph::Arc { right: true, down: true },
        0x256E => Glyph::Arc { right: false, down: true },
        0x256F => Glyph::Arc { right: false, down: false },
        0x2570 => Glyph::Arc { right: true, down: false },
        0x2571 => Glyph::Diagonal { rising: true, falling: false },
        0x2572 => Glyph::Diagonal { rising: false, falling: true },
        0x2573 => Glyph::Diagonal { rising: true, falling: true },
        0x2574..=0x257F => Glyph::Lines(HALVES[(u - 0x2574) as usize]),
        0x2580..=0x259F => {
            let i = (u - 0x2580) as usize;
            let alpha = match u {
                0x2591 => 0.25,
                0x2592 => 0.5,
                0x2593 => 0.75,
                _ => 1.,
            };
            Glyph::Block(BLOCKS[i], alpha)
        }
        _ => return None,
    })
}

/// A cell in device pixels, its edges on whole pixels (a cell's right edge is the next one's left: no seams).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    pub l: f32,
    pub t: f32,
    pub r: f32,
    pub b: f32,
}

impl Cell {
    pub fn of(bounds: Bounds<Pixels>, scale: f32) -> Cell {
        let (x, y) = (f32::from(bounds.origin.x) * scale, f32::from(bounds.origin.y) * scale);
        let (w, h) = (f32::from(bounds.size.width) * scale, f32::from(bounds.size.height) * scale);
        Cell { l: x.round(), t: y.round(), r: (x + w).round(), b: (y + h).round() }
    }

    /// A light line's thickness: an eighth of the cell's width, at least a pixel.
    pub fn light(&self) -> f32 {
        ((self.r - self.l) / 8.).round().max(1.)
    }

    /// The start of a line `th` thick through the middle, across (x) and down (y).
    fn mid_x(&self, th: f32) -> f32 {
        ((self.l + self.r) / 2. - th / 2.).round()
    }

    fn mid_y(&self, th: f32) -> f32 {
        ((self.t + self.b) / 2. - th / 2.).round()
    }
}

/// Rectangles (l, t, r, b in device pixels) and their opacity for a glyph made of them; arcs and diagonals are paths
/// (empty here).
pub fn rects(g: Glyph, c: Cell) -> Vec<([f32; 4], f32)> {
    let lt = c.light();
    let th = |w: u8| if w == 2 { lt * 2. } else { lt };
    let mut out = Vec::new();
    match g {
        Glyph::Block(parts, alpha) => {
            let at = |a: f32, b: f32, k: u8| (a + (b - a) * k as f32 / 8.).round();
            for p in parts {
                out.push(([at(c.l, c.r, p[0]), at(c.t, c.b, p[1]), at(c.l, c.r, p[2]), at(c.t, c.b, p[3])], alpha));
            }
        }
        Glyph::Dashes { vertical, heavy, n } => {
            let t = if heavy { lt * 2. } else { lt };
            let (a, b) = if vertical { (c.t, c.b) } else { (c.l, c.r) };
            let step = (b - a) / n as f32;
            let gap = (step * 0.4).round().max(1.);
            for i in 0..n {
                let s = (a + step * i as f32 + gap / 2.).round();
                let e = (a + step * (i + 1) as f32 - gap / 2.).round().max(s + 1.);
                out.push((if vertical { [c.mid_x(t), s, c.mid_x(t) + t, e] } else { [s, c.mid_y(t), e, c.mid_y(t) + t] }, 1.));
            }
        }
        Glyph::Lines(w) if w.contains(&3) => {
            // Doubles: two light lines a light line apart; each stops where it meets the other side's lines.
            let [up, right, down, left] = w.map(|x| x == 3);
            let (cx, cy) = (c.mid_x(lt), c.mid_y(lt));
            // The two lines down (x ranges) and across (y ranges).
            let (va, vb) = ((cx - lt, cx), (cx + lt, cx + 2. * lt));
            let (ha, hb) = ((cy - lt, cy), (cy + lt, cy + 2. * lt));
            if right {
                for (y, side) in [(ha, up), (hb, down)] {
                    let from = if side { vb.0 } else if left { cx - lt } else { va.0 };
                    out.push(([from, y.0, c.r, y.1], 1.));
                }
            }
            if left {
                for (y, side) in [(ha, up), (hb, down)] {
                    let to = if side { va.1 } else if right { cx + 2. * lt } else { vb.1 };
                    out.push(([c.l, y.0, to, y.1], 1.));
                }
            }
            if up {
                for (x, side) in [(va, left), (vb, right)] {
                    let to = if side { ha.1 } else if down { cy + 2. * lt } else { hb.1 };
                    out.push(([x.0, c.t, x.1, to], 1.));
                }
            }
            if down {
                for (x, side) in [(va, left), (vb, right)] {
                    let from = if side { hb.0 } else if up { cy - lt } else { ha.0 };
                    out.push(([x.0, from, x.1, c.b], 1.));
                }
            }
        }
        Glyph::Lines([up, right, down, left]) => {
            // Each arm runs from its edge to the middle and on across the widest line it meets there.
            let vert = up.max(down);
            let horiz = right.max(left);
            let (vx0, vx1) = (c.mid_x(th(vert)), c.mid_x(th(vert)) + th(vert));
            let (hy0, hy1) = (c.mid_y(th(horiz)), c.mid_y(th(horiz)) + th(horiz));
            let mx = (c.l + c.r) / 2.;
            let my = (c.t + c.b) / 2.;
            if right > 0 {
                let y = c.mid_y(th(right));
                let from = if vert > 0 { vx0 } else { mx.round() };
                out.push(([from, y, c.r, y + th(right)], 1.));
            }
            if left > 0 {
                let y = c.mid_y(th(left));
                let to = if vert > 0 { vx1 } else { mx.round() };
                out.push(([c.l, y, to, y + th(left)], 1.));
            }
            if up > 0 {
                let x = c.mid_x(th(up));
                let to = if horiz > 0 { hy1 } else { my.round() };
                out.push(([x, c.t, x + th(up), to], 1.));
            }
            if down > 0 {
                let x = c.mid_x(th(down));
                let from = if horiz > 0 { hy0 } else { my.round() };
                out.push(([x, from, x + th(down), c.b], 1.));
            }
        }
        Glyph::Arc { .. } | Glyph::Diagonal { .. } => {}
    }
    out
}

/// Draws `g` in the cell `bounds` (logical pixels) in `color`.
pub fn paint(g: Glyph, bounds: Bounds<Pixels>, color: Hsla, window: &mut Window) {
    let scale = window.scale_factor();
    let c = Cell::of(bounds, scale);
    let lp = |v: f32| px(v / scale);
    for ([l, t, r, b], alpha) in rects(g, c) {
        if r > l && b > t {
            // opacity() multiplies the colour's own (a dim cell's 0.7 stays 0.7 for a whole block).
            window.paint_quad(fill(Bounds::new(point(lp(l), lp(t)), size(lp(r - l), lp(b - t))), color.opacity(alpha)));
        }
    }
    let lt = c.light();
    let stroke = |points: &[(f32, f32)]| {
        let mut p = PathBuilder::stroke(lp(lt));
        p.move_to(point(lp(points[0].0), lp(points[0].1)));
        for &(x, y) in &points[1..] {
            p.line_to(point(lp(x), lp(y)));
        }
        p.build().ok()
    };
    match g {
        Glyph::Arc { right, down } => {
            // From the middle of the side it leaves by, straight, then a quarter circle into the other side's middle.
            let (cx, cy) = (c.mid_x(lt) + lt / 2., c.mid_y(lt) + lt / 2.);
            let rad = ((c.r - c.l) / 2.).min((c.b - c.t) / 2.);
            let (sx, sy) = (if right { 1. } else { -1. }, if down { 1. } else { -1. });
            let (ex, ey) = (if right { c.r } else { c.l }, if down { c.b } else { c.t });
            // The circle's centre, inside the corner.
            let (ox, oy) = (cx + sx * rad, cy + sy * rad);
            let mut pts = vec![(cx, ey), (cx, oy)];
            for i in 1..=8 {
                let a = std::f32::consts::FRAC_PI_2 * i as f32 / 8.;
                pts.push((ox - sx * rad * a.cos(), oy - sy * rad * a.sin()));
            }
            pts.push((ex, cy));
            if let Some(p) = stroke(&pts) {
                window.paint_path(p, color);
            }
        }
        Glyph::Diagonal { rising, falling } => {
            if rising && let Some(p) = stroke(&[(c.l, c.b), (c.r, c.t)]) {
                window.paint_path(p, color);
            }
            if falling && let Some(p) = stroke(&[(c.l, c.t), (c.r, c.b)]) {
                window.paint_path(p, color);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CELL: Cell = Cell { l: 0., t: 0., r: 8., b: 17. };

    fn covered(r: &[([f32; 4], f32)], x: f32, y: f32) -> bool {
        r.iter().any(|([l, t, rr, b], _)| x >= *l && x < *rr && y >= *t && y < *b)
    }

    #[test]
    fn every_char_in_the_two_blocks_is_known() {
        for u in 0x2500..=0x259F {
            let c = char::from_u32(u).unwrap();
            let mixed_double = matches!(u, 0x2552 | 0x2553 | 0x2555 | 0x2556 | 0x2558 | 0x2559 | 0x255B | 0x255C | 0x255E | 0x255F | 0x2561 | 0x2562 | 0x2564 | 0x2565 | 0x2567 | 0x2568 | 0x256A | 0x256B);
            assert_eq!(glyph(c).is_none(), mixed_double, "U+{u:04X}");
        }
        assert_eq!(glyph('a'), None);
        assert_eq!(glyph('─'), Some(Glyph::Lines([0, 1, 0, 1])));
        assert_eq!(glyph('┢'), Some(Glyph::Lines([1, 2, 2, 0])));
        assert_eq!(glyph('╋'), Some(Glyph::Lines([2, 2, 2, 2])));
        assert_eq!(glyph('┅'), Some(Glyph::Dashes { vertical: false, heavy: true, n: 3 }));
        assert_eq!(glyph('┊'), Some(Glyph::Dashes { vertical: true, heavy: false, n: 4 }));
        assert_eq!(glyph('╏'), Some(Glyph::Dashes { vertical: true, heavy: true, n: 2 }));
        assert_eq!(glyph('╿'), Some(Glyph::Lines([2, 0, 1, 0])));
        assert_eq!(glyph('▒'), Some(Glyph::Block(FULL, 0.5)));
    }

    #[test]
    fn lines_reach_the_edges_and_join_in_the_middle() {
        // ─ spans the cell; │ spans it down; a row of them meets the next cell's at a whole pixel.
        let h = rects(glyph('─').unwrap(), CELL);
        assert!(covered(&h, 0., 8.) && covered(&h, 7.5, 8.) && !covered(&h, 4., 2.), "{h:?}");
        let v = rects(glyph('│').unwrap(), CELL);
        assert!(covered(&v, 4., 0.) && covered(&v, 4., 16.5), "{v:?}");
        // ┌: right and down arms, the corner filled, nothing up or left.
        let c = rects(glyph('┌').unwrap(), CELL);
        assert!(covered(&c, 7.5, 8.) && covered(&c, 4., 16.5) && covered(&c, 4., 8.), "{c:?}");
        assert!(!covered(&c, 0.5, 8.) && !covered(&c, 4., 0.5), "{c:?}");
        // ┃ is twice as thick as │.
        let w = |r: &[([f32; 4], f32)]| r[0].0[2] - r[0].0[0];
        assert_eq!(w(&rects(glyph('┃').unwrap(), CELL)), 2. * w(&v));
        // ╴ is half a line, from the left edge to the middle.
        let half = rects(glyph('╴').unwrap(), CELL);
        assert!(covered(&half, 0., 8.) && !covered(&half, 7., 8.), "{half:?}");
    }

    #[test]
    fn double_lines_close_their_corners_and_leave_the_channel_open() {
        let c = Cell { l: 0., t: 0., r: 16., b: 32. };
        let lt = c.light();
        let (cx, cy) = (c.mid_x(lt), c.mid_y(lt));
        // ╔: the outer corner is closed, the inner one too, the gap between the two lines is empty.
        let r = rects(glyph('╔').unwrap(), c);
        assert!(covered(&r, cx - lt, cy - lt), "outer corner {r:?}");
        assert!(covered(&r, cx + lt, cy + lt), "inner corner {r:?}");
        assert!(!covered(&r, cx, cy + 4. * lt), "channel down {r:?}");
        assert!(!covered(&r, cx + 4. * lt, cy), "channel across {r:?}");
        assert!(!covered(&r, cx - 2. * lt, cy + 4. * lt), "nothing outside {r:?}");
        // ═ runs through; ╬ leaves the middle open.
        let h = rects(glyph('═').unwrap(), c);
        assert!(covered(&h, 0., cy - lt) && covered(&h, 15., cy - lt) && covered(&h, cx, cy + lt) && !covered(&h, cx, cy), "{h:?}");
        let x = rects(glyph('╬').unwrap(), c);
        assert!(!covered(&x, cx, cy) && !covered(&x, cx, cy - 4. * lt) && covered(&x, cx - lt, 0.), "{x:?}");
    }

    #[test]
    fn blocks_fill_their_part_exactly() {
        let full = rects(glyph('█').unwrap(), CELL);
        assert_eq!(full, vec![([0., 0., 8., 17.], 1.)]);
        let upper = rects(glyph('▀').unwrap(), CELL);
        assert_eq!(upper[0].0, [0., 0., 8., 9.]);
        assert_eq!(rects(glyph('▐').unwrap(), CELL)[0].0, [4., 0., 8., 17.]);
        assert_eq!(rects(glyph('▚').unwrap(), CELL).len(), 2);
        assert_eq!(rects(glyph('░').unwrap(), CELL)[0].1, 0.25);
        // Cells at fractional positions share their edges: no seam between two █.
        let a = Cell::of(Bounds::new(point(px(0.), px(0.)), size(px(8.4), px(16.8))), 1.);
        let b = Cell::of(Bounds::new(point(px(8.4), px(16.8)), size(px(8.4), px(16.8))), 1.);
        assert_eq!((a.r, a.b), (b.l, b.t));
    }

    #[test]
    fn dashes_leave_gaps() {
        let d = rects(glyph('┄').unwrap(), Cell { l: 0., t: 0., r: 12., b: 24. });
        assert_eq!(d.len(), 3);
        assert!(d.windows(2).all(|p| p[0].0[2] < p[1].0[0]), "{d:?}");
    }
}
