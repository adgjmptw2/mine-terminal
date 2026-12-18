//! Colour themes (mine's ui/theme.js): the window's colours and the terminal's from a mode (dark/light, or Windows'
//! own), a colour (a colour theme, a preset, "#rrggbb" or the wallpaper's colour) and the terminal's tone.
//!
//! Colours are made in OKLCH (color.rs): neutrals take the seed's hue at very low chroma, the accent keeps the
//! seed's hue at a fixed lightness per mode, and text is nudged until it reads (4.5:1, 7:1 for the main text). The
//! default (blue, dark) is mine's palette as it was. The colour themes are mine's precomputed ones
//! (ui/color-themes.js, from Aynx's, MIT), read as they are.
//!
//! What the chrome draws with is `Pal` (`c()`): the resolved colours as numbers, kept for the UI thread; the
//! terminal's colours go to colors.rs (the parser thread answers colour questions with them).

use crate::color::{hex_to_oklch, hex_u32, oklch, readable};
#[cfg(test)]
use crate::color::contrast;
use gpui::Hsla;
use nook::config::Theme;
use serde_json::Value;
use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::LazyLock;

/// CSS-variable-like names ("--bg" …) to "#rrggbb", as mine's tokens.
pub type Vars = BTreeMap<String, String>;

pub const PRESETS: [(&str, &str, &str); 6] = [
    ("blue", "파랑", "#9fcafc"),
    ("violet", "보라", "#b8a5fc"),
    ("emerald", "초록", "#7cd69c"),
    ("amber", "호박", "#f0bc68"),
    ("rose", "장미", "#f4a2b6"),
    ("slate", "회색", "#a6b0bc"),
];

pub fn is_hex(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())
}

/// mine's ui/color-themes.js, read from its JSON.
static THEMES: LazyLock<Value> = LazyLock::new(|| {
    let src = include_str!("../../ui/color-themes.js");
    let (a, b) = (src.find('{').unwrap_or(0), src.rfind('}').map_or(0, |i| i + 1));
    serde_json::from_str(&src[a..b]).unwrap_or(Value::Null)
});

pub fn color_theme(id: &str) -> Option<&'static Value> {
    THEMES.get("themes")?.get(id)
}

#[allow(dead_code)] // the theme panel (step 3)
pub fn is_color_theme(c: &str) -> bool {
    color_theme(c).is_some()
}

/// The families (선명, 클래식, 흑백): (id, name, theme ids).
#[allow(dead_code)] // the theme panel (step 3)
pub fn families() -> Vec<(String, String, Vec<String>)> {
    let list = THEMES.get("families").and_then(Value::as_array).cloned().unwrap_or_default();
    list.iter()
        .map(|f| {
            let s = |k: &str| f.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
            let v = f.get("variants").and_then(Value::as_array).map(|v| v.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
            (s("id"), s("name"), v)
        })
        .collect()
}

fn vars(pairs: &[(&str, &str)]) -> Vars {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn json_vars(v: Option<&Value>) -> Vars {
    v.and_then(Value::as_object).map(|o| o.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect()).unwrap_or_default()
}

pub fn seed_of(color: &str) -> String {
    if let Some(t) = color_theme(color) {
        return t.get("swatch").and_then(Value::as_str).unwrap_or(PRESETS[0].2).to_string();
    }
    if let Some(p) = PRESETS.iter().find(|p| p.0 == color) {
        return p.2.to_string();
    }
    if is_hex(color) { color.to_lowercase() } else { PRESETS[0].2.to_string() }
}

/// mine's palette, exactly as it looked before themes.
pub const DEFAULT_DARK: [(&str, &str); 25] = [
    ("--bg", "#101418"),
    ("--panel", "#1d2024"),
    ("--surface-low", "#171b20"),
    ("--surface-card", "#1e2228"),
    ("--line-card", "#2a3038"),
    ("--surface-sel", "#2a3140"),
    ("--high", "#282a2f"),
    ("--highest", "#33353a"),
    ("--fg", "#e1e2e8"),
    ("--fg-2", "#c4c6d0"),
    ("--muted", "#8e9099"),
    ("--accent", "#9fcafc"),
    ("--on-accent", "#0b305f"),
    ("--accent-soft", "#3e4759"),
    ("--tertiary", "#d6bee4"),
    ("--border", "#42474e"),
    ("--line", "#2c3036"),
    ("--err", "#ffb4ab"),
    ("--ok", "#8bd09c"),
    ("--warn", "#e1bd5c"),
    ("--term-bg", "#0c141e"),
    ("--field", "#0c141e"),
    ("--chip-folder", "#feb868"),
    ("--chip-branch", "#c1c1ff"),
    ("--chip-stat", "#a9abb4"),
];

const DARK_FIXED: [(&str, &str); 6] =
    [("--err", "#ffb4ab"), ("--ok", "#8bd09c"), ("--warn", "#e1bd5c"), ("--chip-folder", "#feb868"), ("--chip-branch", "#c1c1ff"), ("--chip-stat", "#a9abb4")];

const LIGHT_FIXED: [(&str, &str); 6] =
    [("--err", "#ba1a1a"), ("--ok", "#1f6b35"), ("--warn", "#7d5700"), ("--chip-folder", "#8a4b00"), ("--chip-branch", "#4444ac"), ("--chip-stat", "#575a62")];

/// Colour tokens for dark or light from a colour (mine's tokens).
pub fn tokens(color: &str, dark: bool) -> Vars {
    if let Some(t) = color_theme(color) {
        return json_vars(t.get(if dark { "dark" } else { "light" }).and_then(|m| m.get("vars")));
    }
    let seed = seed_of(color);
    if dark && seed == PRESETS[0].2 {
        return vars(&DEFAULT_DARK);
    }
    let [_, sc, h] = hex_to_oklch(&seed);
    // A grey seed keeps its neutrals grey.
    let grey = sc < 0.04;
    let n = |l: f64, c: f64| oklch(l, if grey { c * 0.4 } else { c }, h);
    let mut t = Vars::new();
    let mut put = |k: &str, v: String| {
        t.insert(k.to_string(), v);
    };
    if dark {
        put("--bg", n(0.185, 0.009));
        put("--panel", n(0.235, 0.008));
        put("--surface-low", n(0.215, 0.01));
        put("--surface-card", n(0.245, 0.012));
        put("--line-card", n(0.29, 0.014));
        put("--surface-sel", oklch(0.3, if grey { 0.012 } else { 0.03 }, h));
        put("--high", n(0.285, 0.008));
        put("--highest", n(0.325, 0.008));
        put("--border", n(0.41, 0.012));
        put("--line", n(0.3, 0.01));
        put("--term-bg", n(0.17, 0.02));
        put("--accent-soft", oklch(0.4, if grey { 0.012 } else { 0.035 }, h));
    } else {
        put("--bg", n(0.975, 0.006));
        put("--panel", n(0.94, 0.008));
        put("--surface-low", n(0.955, 0.008));
        put("--surface-card", n(0.985, 0.005));
        put("--line-card", n(0.9, 0.012));
        put("--surface-sel", oklch(0.9, if grey { 0.012 } else { 0.045 }, h));
        put("--high", n(0.91, 0.008));
        put("--highest", n(0.875, 0.01));
        put("--border", n(0.78, 0.012));
        put("--line", n(0.91, 0.01));
        put("--term-bg", n(0.99, 0.004));
        put("--field", n(0.995, 0.003));
        put("--accent-soft", oklch(0.9, if grey { 0.012 } else { 0.045 }, h));
    }
    let g = |t: &Vars, k: &str| t.get(k).cloned().unwrap_or_default();
    if dark {
        let term = g(&t, "--term-bg");
        t.insert("--field".into(), term);
        let (bg, panel, highest, card) = (g(&t, "--bg"), g(&t, "--panel"), g(&t, "--highest"), g(&t, "--surface-card"));
        t.insert("--fg".into(), readable(0.915, 0.008, h, &[&bg, &panel, &highest], 7.));
        t.insert("--fg-2".into(), readable(0.83, 0.015, h, &[&bg, &panel], 4.5));
        t.insert("--muted".into(), readable(0.665, 0.012, h, &[&bg, &panel, &card], 4.5));
        let accent = readable(0.82, sc.clamp(if grey { 0.02 } else { 0.06 }, 0.12), h, &[&bg, &panel, &card], 4.5);
        t.insert("--on-accent".into(), readable(0.32, if grey { 0.02 } else { 0.08 }, h, &[&accent], 4.5));
        t.insert("--accent".into(), accent);
        t.insert("--tertiary".into(), oklch(0.8, 0.07, (h + 60.) % 360.));
        t.extend(vars(&DARK_FIXED));
    } else {
        let (bg, panel, highest, card, sel) = (g(&t, "--bg"), g(&t, "--panel"), g(&t, "--highest"), g(&t, "--surface-card"), g(&t, "--surface-sel"));
        t.insert("--fg".into(), readable(0.24, 0.012, h, &[&bg, &panel, &highest], 7.));
        t.insert("--fg-2".into(), readable(0.42, 0.015, h, &[&bg, &panel, &sel], 4.5));
        t.insert("--muted".into(), readable(0.53, 0.012, h, &[&bg, &panel, &card], 4.5));
        let accent = readable(0.5, sc.clamp(if grey { 0.02 } else { 0.08 }, 0.17), h, &[&bg, &panel, &card], 4.5);
        t.insert("--on-accent".into(), readable(0.99, 0.01, h, &[&accent], 4.5));
        t.insert("--accent".into(), accent);
        t.insert("--tertiary".into(), oklch(0.52, 0.1, (h + 60.) % 360.));
        t.extend(vars(&LIGHT_FIXED));
    }
    t
}

/// The terminal palette before themes (dark, blue).
pub const DEFAULT_TERM: [(&str, &str); 21] = [
    ("background", "#0c141e"),
    ("foreground", "#e1e2e8"),
    ("cursor", "#9fcafc"),
    ("cursorAccent", "#0c141e"),
    ("selectionBackground", "#34618e66"),
    ("black", "#1d2024"),
    ("red", "#ed919e"),
    ("green", "#76ba87"),
    ("yellow", "#b8ad4f"),
    ("blue", "#82aee8"),
    ("magenta", "#bb9fe6"),
    ("cyan", "#59b8cd"),
    ("white", "#d2d4da"),
    ("brightBlack", "#5c5e64"),
    ("brightRed", "#fcb4bd"),
    ("brightGreen", "#90d6a1"),
    ("brightYellow", "#d4c867"),
    ("brightBlue", "#a2c9fe"),
    ("brightMagenta", "#d5baff"),
    ("brightCyan", "#76d4e9"),
    ("brightWhite", "#eff0f7"),
];

/// Light terminal: every colour PowerShell and PSReadLine use stays at 4.5:1 or more on the light background.
const LIGHT_ANSI: [(&str, &str); 16] = [
    ("black", "#2b3038"),
    ("red", "#b3261e"),
    ("green", "#22692c"),
    ("yellow", "#7a5500"),
    ("blue", "#1d58b8"),
    ("magenta", "#8a3aa8"),
    ("cyan", "#0c6a82"),
    ("white", "#4b515c"),
    ("brightBlack", "#5a606b"),
    ("brightRed", "#a4221b"),
    ("brightGreen", "#1d5c26"),
    ("brightYellow", "#664700"),
    ("brightBlue", "#174a9c"),
    ("brightMagenta", "#74308e"),
    ("brightCyan", "#0a5a6e"),
    ("brightWhite", "#2b3038"),
];

/// The 16 ANSI names in xterm's order.
pub const ANSI_NAMES: [&str; 16] = [
    "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white", "brightBlack", "brightRed", "brightGreen", "brightYellow", "brightBlue", "brightMagenta", "brightCyan", "brightWhite",
];

/// The terminal's colours for a colour and tone (mine's termTheme, xterm's names).
pub fn term_theme(color: &str, dark: bool) -> Vars {
    if let Some(t) = color_theme(color) {
        return json_vars(t.get(if dark { "dark" } else { "light" }).and_then(|m| m.get("term")));
    }
    let t = tokens(color, dark);
    let g = |k: &str| t.get(k).cloned().unwrap_or_default();
    if dark {
        let mut x = vars(&DEFAULT_TERM);
        if seed_of(color) == PRESETS[0].2 {
            return x;
        }
        x.insert("background".into(), g("--term-bg"));
        x.insert("foreground".into(), g("--fg"));
        x.insert("cursor".into(), g("--accent"));
        x.insert("cursorAccent".into(), g("--term-bg"));
        x.insert("selectionBackground".into(), format!("{}aa", g("--accent-soft")));
        x.insert("black".into(), g("--panel"));
        return x;
    }
    let mut x = vars(&LIGHT_ANSI);
    x.insert("background".into(), g("--term-bg"));
    x.insert("foreground".into(), g("--fg"));
    x.insert("cursor".into(), g("--accent"));
    x.insert("cursorAccent".into(), g("--term-bg"));
    x.insert("selectionBackground".into(), format!("{}cc", g("--accent-soft")));
    x
}

/// The find bar's match and current-match backgrounds, then their outlines, by terminal tone (mine's findColors:
/// matchBackground, activeMatchBackground, matchBorder, activeMatchBorder).
pub fn find_colors(dark: bool) -> [u32; 4] {
    if dark { [0x34618e, 0x8a6d1d, 0x34618e, 0xe1bd5c] } else { [0xb9d3f5, 0xf3d58a, 0x7aa3d8, 0x7a5500] }
}

/// A dark terminal over a light window (or the reverse) mixes into grey neither text colour reads on: then it stays
/// at least 90 % opaque.
pub fn term_opacity(t: &Theme, mode_dark: bool, tone_dark: bool) -> f32 {
    if mode_dark == tone_dark { t.terminal_opacity } else { t.terminal_opacity.max(0.9) }
}

/// Everything a theme comes to (mine's resolve).
pub struct Resolved {
    pub mode_dark: bool,
    pub tone_dark: bool,
    /// The chrome's tokens, the terminal-tone ones under --tile-* and --term-bg.
    pub vars: Vars,
    pub xterm: Vars,
    /// Terminals draw a see-through background (the wallpaper layer, step 2).
    #[allow(dead_code)]
    pub transparent: bool,
    pub term_opacity: f32,
    pub glass: bool,
    pub chrome_opacity: f32,
    pub characters: bool,
    pub find: [u32; 4],
}

pub fn resolve(t: &Theme, system_dark: bool) -> Resolved {
    let mode_dark = match t.mode.as_str() {
        "system" => system_dark,
        m => m != "light",
    };
    let tone_dark = match t.term_tone.as_str() {
        "dark" => true,
        "light" => false,
        _ => mode_dark,
    };
    // "wallpaper": the colour taken from the background picture, made into a theme like a picked colour.
    let color = if t.color == "wallpaper" {
        if t.wallpaper_seed.is_empty() { "blue".to_string() } else { t.wallpaper_seed.to_lowercase() }
    } else if t.color == "aynx" {
        "azure".to_string()
    } else {
        t.color.clone()
    };
    let chrome = tokens(&color, mode_dark);
    let tile = if tone_dark == mode_dark { chrome.clone() } else { tokens(&color, tone_dark) };
    let mut v = chrome;
    let g = |k: &str| tile.get(k).cloned().unwrap_or_default();
    for (k, from) in [
        ("--term-bg", "--term-bg"),
        ("--tile-fg", "--fg"),
        ("--tile-fg-2", "--fg-2"),
        ("--tile-muted", "--muted"),
        ("--tile-accent", "--accent"),
        ("--tile-chip-folder", "--chip-folder"),
        ("--tile-chip-branch", "--chip-branch"),
        ("--tile-chip-stat", "--chip-stat"),
    ] {
        v.insert(k.to_string(), g(from));
    }
    let opacity = term_opacity(t, mode_dark, tone_dark);
    let transparent = opacity < 1.;
    let mut xterm = term_theme(&color, tone_dark);
    if transparent && let Some(bg) = xterm.get_mut("background") {
        *bg = format!("{}00", &bg[..7.min(bg.len())]);
    }
    Resolved {
        mode_dark,
        tone_dark,
        vars: v,
        xterm,
        transparent,
        term_opacity: opacity,
        glass: t.material == "glass",
        chrome_opacity: t.chrome_opacity,
        characters: t.icons != "logo",
        find: find_colors(tone_dark),
    }
}

/// The colours the chrome is drawn with (numbers, 0xrrggbb), for the UI thread.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Pal {
    pub dark: bool,
    pub tile_dark: bool,
    pub characters: bool,
    pub glass: bool,
    pub chrome_opacity: f32,
    pub term_opacity: f32,
    pub bg: u32,
    pub panel: u32,
    pub surface_low: u32,
    pub surface_card: u32,
    pub line_card: u32,
    pub surface_sel: u32,
    pub high: u32,
    pub highest: u32,
    pub fg: u32,
    pub fg2: u32,
    pub muted: u32,
    pub accent: u32,
    pub on_accent: u32,
    pub accent_soft: u32,
    pub tertiary: u32,
    pub border: u32,
    pub line: u32,
    pub err: u32,
    pub ok: u32,
    pub warn: u32,
    pub term_bg: u32,
    pub field: u32,
    pub chip_folder: u32,
    pub chip_branch: u32,
    pub chip_stat: u32,
    pub tile_fg: u32,
    pub tile_fg2: u32,
    pub tile_muted: u32,
    pub tile_accent: u32,
    pub tile_chip_folder: u32,
    pub tile_chip_branch: u32,
    pub tile_chip_stat: u32,
}

impl Pal {
    pub fn of(r: &Resolved) -> Pal {
        let v = |k: &str| r.vars.get(k).map_or(0, |h| hex_u32(h));
        Pal {
            dark: r.mode_dark,
            tile_dark: r.tone_dark,
            characters: r.characters,
            glass: r.glass,
            chrome_opacity: r.chrome_opacity,
            term_opacity: r.term_opacity,
            bg: v("--bg"),
            panel: v("--panel"),
            surface_low: v("--surface-low"),
            surface_card: v("--surface-card"),
            line_card: v("--line-card"),
            surface_sel: v("--surface-sel"),
            high: v("--high"),
            highest: v("--highest"),
            fg: v("--fg"),
            fg2: v("--fg-2"),
            muted: v("--muted"),
            accent: v("--accent"),
            on_accent: v("--on-accent"),
            accent_soft: v("--accent-soft"),
            tertiary: v("--tertiary"),
            border: v("--border"),
            line: v("--line"),
            err: v("--err"),
            ok: v("--ok"),
            warn: v("--warn"),
            term_bg: v("--term-bg"),
            field: v("--field"),
            chip_folder: v("--chip-folder"),
            chip_branch: v("--chip-branch"),
            chip_stat: v("--chip-stat"),
            tile_fg: v("--tile-fg"),
            tile_fg2: v("--tile-fg-2"),
            tile_muted: v("--tile-muted"),
            tile_accent: v("--tile-accent"),
            tile_chip_folder: v("--tile-chip-folder"),
            tile_chip_branch: v("--tile-chip-branch"),
            tile_chip_stat: v("--tile-chip-stat"),
        }
    }

    /// A hover/press ink at mine's dark strength `a` (white over dark, black at mine's light strengths over light).
    pub fn ink(&self, a: f32) -> Hsla {
        if self.dark {
            return gpui::white().opacity(a);
        }
        let light = match (a * 1000.).round() as i32 {
            40 => 0.035,
            80 => 0.06,
            120 => 0.09,
            140 => 0.12,
            _ => a * 0.75,
        };
        gpui::black().opacity(light)
    }

    /// The tile ink (pane heads are drawn in the terminal's tone).
    pub fn tile_ink(&self, a: f32) -> Hsla {
        Pal { dark: self.tile_dark, ..*self }.ink(a)
    }

    /// `base` as glass: at the chrome's opacity over the backdrop (mine's --glass), opaque when solid.
    pub fn glass(&self, base: u32) -> Hsla {
        let c: Hsla = gpui::rgb(base).into();
        if self.glass { c.opacity(self.chrome_opacity) } else { c }
    }

    /// What floats (menus, questions, notices, cards, the find bar, the palette): mine's --glass-float is 88 % with a
    /// 24 px blur behind it; with no blur here the 12 % left showed the terminal's text sharp through a palette or the
    /// theme panel, so never thinner than 96 %.
    pub fn float(&self) -> Hsla {
        let c: Hsla = gpui::rgb(self.panel).into();
        if self.glass { c.opacity(self.chrome_opacity.max(0.96)) } else { c }
    }

    /// Glass's light rim, an inner hairline (mine's --glass-rim), or None when solid.
    pub fn rim(&self) -> Option<gpui::BoxShadow> {
        self.glass.then(|| gpui::BoxShadow {
            color: gpui::white().opacity(if self.dark { 0.14 } else { 0.6 }),
            offset: gpui::point(gpui::px(0.), gpui::px(0.)),
            blur_radius: gpui::px(0.),
            spread_radius: gpui::px(1.),
            inset: true,
        })
    }

    /// The dark layer under a question box (mine's --scrim).
    pub fn scrim(&self) -> Hsla {
        gpui::black().opacity(if self.dark { 0.4 } else { 0.25 })
    }

    /// Shadow strengths: a menu or question box, and a pane card's two (mine's --shadow-modal, --shadow-tile).
    pub fn shadow_modal(&self) -> Hsla {
        gpui::black().opacity(if self.dark { 0.55 } else { 0.18 })
    }

    pub fn shadow_tile(&self) -> (Hsla, Hsla) {
        if self.dark { (gpui::black().opacity(0.3), gpui::black().opacity(0.18)) } else { (gpui::black().opacity(0.1), gpui::black().opacity(0.07)) }
    }
}

static DEFAULT_PAL: LazyLock<Pal> = LazyLock::new(|| Pal::of(&resolve(&Theme::default(), true)));

thread_local! {
    static PAL: Cell<Pal> = Cell::new(*DEFAULT_PAL);
}

/// The chrome's colours now.
pub fn c() -> Pal {
    PAL.with(Cell::get)
}

/// Sets the chrome's colours (on the UI thread); whether they changed.
pub fn set(p: Pal) -> bool {
    PAL.with(|cell| {
        let changed = cell.get() != p;
        cell.set(p);
        changed
    })
}

/// For the tests below: whether two colours read at `min`.
#[cfg(test)]
fn reads(a: &str, b: &str, min: f64) -> bool {
    contrast(a, b) >= min
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seeds() -> Vec<String> {
        let mut s: Vec<String> = PRESETS.iter().map(|p| p.0.to_string()).collect();
        s.extend(THEMES["themes"].as_object().unwrap().keys().cloned());
        s.extend(["#000000", "#ffffff", "#ff0000", "#00ff00", "#0000ff", "#808080", "#ffff00"].map(String::from));
        s
    }

    fn theme(f: impl FnOnce(&mut Theme)) -> Theme {
        let mut t = Theme::default();
        f(&mut t);
        t
    }

    #[test]
    fn aynx_ocean_is_mines_old_default_to_the_digit() {
        let mut both = tokens("blue", true);
        both.extend(tokens("ocean", true));
        assert_eq!(tokens("ocean", true), both);
        assert_eq!(tokens("ocean", true)["--bg"], "#101418");
        assert_eq!(tokens("ocean", true)["--accent"], "#9fcafc");
        assert_eq!(term_theme("ocean", true)["background"], "#0c141e");
        assert_eq!(families().iter().map(|f| f.2.len().to_string()).collect::<Vec<_>>().join(","), "6,7,3");
        assert_eq!(families().iter().map(|f| f.1.clone()).collect::<Vec<_>>(), ["선명", "클래식", "흑백"]);
    }

    #[test]
    fn the_wallpapers_colour_is_a_theme_like_a_picked_one() {
        let r = resolve(&theme(|t| {
            t.color = "wallpaper".into();
            t.wallpaper_seed = "#C05030".into();
        }), true);
        assert_eq!(r.xterm, term_theme("#c05030", true));
        let none = resolve(&theme(|t| t.color = "wallpaper".into()), true);
        assert_eq!(none.vars["--bg"], "#101418", "no colour yet: the default");
    }

    #[test]
    fn the_default_is_mines_palette_before_themes() {
        assert_eq!(tokens("blue", true), vars(&DEFAULT_DARK));
        assert_eq!(term_theme("blue", true), vars(&DEFAULT_TERM));
        let r = resolve(&Theme::default(), true);
        assert!(r.mode_dark && !r.transparent);
        assert_eq!(r.xterm["background"], "#0c141e");
        assert_eq!(r.vars["--term-bg"], "#0c141e");
        assert_eq!(c().accent, 0x9fcafc);
    }

    #[test]
    fn readable_text_for_every_theme_and_odd_custom_colours() {
        for dark in [true, false] {
            for seed in seeds() {
                let t = tokens(&seed, dark);
                let at_least = |a: &str, b: &str, min: f64| assert!(reads(&t[a], &t[b], min), "{seed} dark={dark}: {a} {} on {b} {} = {:.2}", t[a], t[b], contrast(&t[a], &t[b]));
                for bg in ["--bg", "--panel"] {
                    at_least("--fg", bg, 7.);
                    for k in ["--fg-2", "--muted", "--accent", "--err", "--ok", "--warn", "--chip-folder", "--chip-branch", "--chip-stat"] {
                        at_least(k, bg, 4.5);
                    }
                }
                at_least("--muted", "--surface-card", 4.5);
                at_least("--fg", "--surface-sel", 4.5);
                at_least("--on-accent", "--accent", 4.5);
                at_least("--fg", "--term-bg", 7.);
            }
        }
    }

    #[test]
    fn light_terminal_every_ansi_colour_powershell_uses_reads() {
        for seed in seeds() {
            let th = term_theme(&seed, false);
            for k in ["foreground"].into_iter().chain(ANSI_NAMES) {
                assert!(reads(&th[k], &th["background"], 4.5), "{seed}: {k} {} on {}", th[k], th["background"]);
            }
        }
    }

    #[test]
    fn system_mode_follows_windows_and_the_terminal_tone_can_differ() {
        assert!(!resolve(&theme(|t| t.mode = "system".into()), false).mode_dark);
        assert!(resolve(&theme(|t| t.mode = "system".into()), true).mode_dark);
        let r = resolve(&theme(|t| {
            t.mode = "light".into();
            t.term_tone = "dark".into();
        }), true);
        assert!(r.tone_dark);
        assert_eq!(r.vars["--term-bg"], "#0c141e");
        assert_eq!(r.vars["--tile-fg"], "#e1e2e8");
        assert_ne!(r.vars["--fg"], "#e1e2e8");
        let see = resolve(&theme(|t| t.terminal_opacity = 0.8), true);
        assert!(see.transparent);
        assert_eq!(see.xterm["background"], "#0c141e00", "clear, but still the terminal's own colour");
        let other = resolve(&theme(|t| {
            t.mode = "light".into();
            t.term_tone = "dark".into();
            t.terminal_opacity = 0.5;
        }), true);
        assert_eq!(other.term_opacity, 0.9, "another tone than the window: never below 90 %");
        assert_eq!(resolve(&theme(|t| t.terminal_opacity = 0.5), true).term_opacity, 0.5);
        assert_eq!(resolve(&theme(|t| t.color = "aynx".into()), true).vars, resolve(&theme(|t| t.color = "azure".into()), true).vars);
    }

    #[test]
    fn inks_follow_the_mode() {
        let light = Pal::of(&resolve(&theme(|t| t.mode = "light".into()), true));
        assert!(!light.dark);
        assert_eq!(light.ink(0.08), gpui::black().opacity(0.06));
        assert_eq!(c().ink(0.08), gpui::white().opacity(0.08));
    }
}
