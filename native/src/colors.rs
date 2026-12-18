//! The terminal's palette (mine's ui/theme.js termTheme, set from the theme: theme.rs) and alacritty colors → gpui
//! colors. One palette for every pane, read by painting (a copy per frame) and by the parser threads (colour
//! questions).

use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};
use gpui::{Hsla, rgb};
use std::sync::RwLock;

/// Colours as 0xrrggbb; the selection is already laid over the background (xterm's selectionBackground has alpha).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TermPalette {
    pub background: u32,
    pub foreground: u32,
    pub cursor: u32,
    pub cursor_accent: u32,
    pub selection: u32,
    pub ansi: [u32; 16],
    /// The find bar's matches and the selected one (mine's findColors).
    pub find_match: u32,
    pub find_active: u32,
    /// Their outlines (mine's matchBorder, activeMatchBorder).
    pub find_match_border: u32,
    pub find_active_border: u32,
}

/// mine's default (dark, blue): until the theme is applied.
const DEFAULT: TermPalette = TermPalette {
    background: 0x0c141e,
    foreground: 0xe1e2e8,
    cursor: 0x9fcafc,
    cursor_accent: 0x0c141e,
    selection: 0x1c334b,
    ansi: [
        0x1d2024, 0xed919e, 0x76ba87, 0xb8ad4f, 0x82aee8, 0xbb9fe6, 0x59b8cd, 0xd2d4da, // normal
        0x5c5e64, 0xfcb4bd, 0x90d6a1, 0xd4c867, 0xa2c9fe, 0xd5baff, 0x76d4e9, 0xeff0f7, // bright
    ],
    find_match: 0x34618e,
    find_active: 0x8a6d1d,
    find_match_border: 0x34618e,
    find_active_border: 0xe1bd5c,
};

static TERM: RwLock<TermPalette> = RwLock::new(DEFAULT);

/// The palette now (a copy: painting takes one per frame).
pub fn term() -> TermPalette {
    *TERM.read().unwrap_or_else(|e| e.into_inner())
}

/// Sets the palette; whether it changed (then the panes are drawn again).
pub fn set_term(p: TermPalette) -> bool {
    let mut cur = TERM.write().unwrap_or_else(|e| e.into_inner());
    let changed = *cur != p;
    *cur = p;
    changed
}

impl TermPalette {
    /// From a resolved theme's xterm colours (theme.rs) and find colours.
    pub fn of(x: &crate::theme::Vars, find: [u32; 4]) -> TermPalette {
        use crate::color::{blend, hex_alpha, hex_u32};
        let get = |k: &str| x.get(k).map(String::as_str).unwrap_or("#000000");
        let background = hex_u32(get("background"));
        let sel = get("selectionBackground");
        let mut ansi = [0; 16];
        for (i, name) in crate::theme::ANSI_NAMES.iter().enumerate() {
            ansi[i] = hex_u32(get(name));
        }
        TermPalette {
            background,
            foreground: hex_u32(get("foreground")),
            cursor: hex_u32(get("cursor")),
            cursor_accent: hex_u32(get("cursorAccent")),
            selection: blend(hex_u32(sel), hex_alpha(sel), background),
            ansi,
            find_match: find[0],
            find_active: find[1],
            find_match_border: find[2],
            find_active_border: find[3],
        }
    }
}

fn hex(v: u32) -> Hsla {
    rgb(v).into()
}

fn from_rgb(c: Rgb) -> Hsla {
    hex(((c.r as u32) << 16) | ((c.g as u32) << 8) | c.b as u32)
}

/// xterm's 256 colors: 16 named, a 6×6×6 cube, 24 grays.
fn indexed(i: u8, p: &TermPalette) -> u32 {
    match i {
        0..=15 => p.ansi[i as usize],
        16..=231 => {
            let i = i - 16;
            let step = |v: u8| if v == 0 { 0 } else { 55 + 40 * v as u32 };
            (step(i / 36) << 16) | (step((i / 6) % 6) << 8) | step(i % 6)
        }
        _ => {
            let g = 8 + 10 * (i as u32 - 232);
            (g << 16) | (g << 8) | g
        }
    }
}

/// A cell color: what the program set (OSC 4 overrides first), else the palette `p`. Bold text keeps its colour
/// (mine: xterm's drawBoldTextInBrightColors off).
pub fn resolve(c: Color, overrides: &Colors, p: &TermPalette) -> Hsla {
    match c {
        Color::Spec(v) => from_rgb(v),
        Color::Indexed(i) => overrides[i as usize].map(from_rgb).unwrap_or_else(|| hex(indexed(i, p))),
        Color::Named(n) => {
            let i = n as usize;
            if i < 16 {
                return overrides[i].map(from_rgb).unwrap_or_else(|| hex(p.ansi[i]));
            }
            if let Some(v) = overrides[i] {
                return from_rgb(v);
            }
            match n {
                NamedColor::Background => hex(p.background),
                NamedColor::Cursor => hex(p.cursor),
                NamedColor::DimForeground => hex(p.foreground).opacity(0.7),
                n if (NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize).contains(&(n as usize)) => {
                    hex(p.ansi[n as usize - NamedColor::DimBlack as usize]).opacity(0.7)
                }
                _ => hex(p.foreground),
            }
        }
    }
}

/// The palette's entry as alacritty's Rgb, for answering color queries: 0-255 indexed, 256 foreground,
/// 257 background, 258 cursor (`p`: one copy for a whole batch of questions).
pub fn rgb_of(index: usize, p: &TermPalette) -> Rgb {
    let v = match index {
        0..=255 => indexed(index as u8, p),
        257 => p.background,
        258 => p.cursor,
        _ => p.foreground,
    };
    Rgb { r: (v >> 16) as u8, g: (v >> 8) as u8, b: v as u8 }
}

/// `fg` on `bg`, or black / white (whichever reads better) when `fg` would not read there (under 3:1): the text on a
/// block cursor whose colour a program set (OSC 12).
pub fn readable_on(bg: Hsla, fg: Hsla) -> Hsla {
    let lum = |c: Hsla| {
        let r = gpui::Rgba::from(c);
        let lin = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        0.2126 * lin(r.r) + 0.7152 * lin(r.g) + 0.0722 * lin(r.b)
    };
    let ratio = |a: f32, b: f32| (a.max(b) + 0.05) / (a.min(b) + 0.05);
    let (lb, lf) = (lum(bg), lum(fg));
    if ratio(lb, lf) >= 3. {
        return fg;
    }
    if ratio(lb, 0.) >= ratio(lb, 1.) { gpui::black() } else { gpui::white() }
}

pub fn is_default_bg(c: Color) -> bool {
    matches!(c, Color::Named(NamedColor::Background))
}
