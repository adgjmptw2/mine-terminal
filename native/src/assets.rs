//! mine's own pictures for gpui (`svg().path(..)`): the agents' logos, the same files mine's page uses (ui/icons/),
//! embedded here one by one; not through `nook::assets::get`, which would bring all of mine's page into the exe.

use std::borrow::Cow;

use gpui::{AnyElement, AssetSource, IntoElement, SharedString, Styled, img, px, rgb, svg};
use nook::agents::Kind;

pub struct Assets;

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        &[$(($name, include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../ui/", $name)) as &[u8])),*]
    };
}

/// Every picture this window draws (`logo_in`).
const FILES: &[(&str, &[u8])] = icons![
    "icons/claude.svg",
    "icons/codex.svg",
    "icons/agy.svg",
    "icons/opencode.svg",
    "icons/avatars/claude.png",
    "icons/avatars/codex.png",
    "icons/avatars/agy.png",
];

/// The user's own OpenCode picture next to the exe (none ships).
const OPENCODE_AVATAR: &str = "assets/avatars/opencode.png";

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if path == OPENCODE_AVATAR {
            let dir = std::env::current_exe().ok().and_then(|p| p.parent().map(std::path::Path::to_path_buf));
            return Ok(dir.and_then(|d| std::fs::read(d.join(path)).ok()).map(Cow::Owned));
        }
        let Some((_, embedded)) = FILES.iter().find(|(n, _)| *n == path) else { return Ok(None) };
        // NOOK_UI_DIR (mine's page from a folder while working on it): its copy of the same picture.
        if let Some(b) = nook::paths::env("NOOK_UI_DIR").and_then(|d| std::fs::read(std::path::Path::new(&d).join(path)).ok()) {
            return Ok(Some(Cow::Owned(b)));
        }
        Ok(Some(Cow::Borrowed(*embedded)))
    }

    fn list(&self, _path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

/// An agent's picture `size` px: its character (mine's [theme] icons = "character": Claude, Codex, agy; OpenCode only
/// with the user's own picture next to the exe, assets\\avatars\\opencode.png) with corners rounded 28 %, or its logo in
/// its colour (gpui draws an SVG in one colour; Codex's and OpenCode's follow the text colour, mine's light rule).
pub fn logo(kind: Kind, size: f32) -> AnyElement {
    logo_round(kind, size, 0.28)
}

/// `logo` with corners rounded `round` of its size (0.5: a circle, in rings and notices).
pub fn logo_round(kind: Kind, size: f32, round: f32) -> AnyElement {
    let p = crate::theme::c();
    logo_in(kind, size, round, p.fg, p.fg2, p.muted)
}

/// `logo` in a pane's head: drawn in the terminal's tone (a dark terminal in a light window keeps a light logo).
pub fn logo_tile(kind: Kind, size: f32) -> AnyElement {
    let p = crate::theme::c();
    logo_in(kind, size, 0.28, p.tile_fg, p.tile_fg2, p.tile_muted)
}

/// The picture with the text colours it sits on: `fg` for Codex's logo, `fg2` for OpenCode's, `muted` for a shell's
/// terminal mark (mine's ICON.terminal).
fn logo_in(kind: Kind, size: f32, round: f32, fg: u32, fg2: u32, muted: u32) -> AnyElement {
    let p = crate::theme::c();
    if kind == Kind::Shell {
        return terminal_mark(size, muted);
    }
    if p.characters {
        let picture = match kind {
            Kind::Claude => Some("icons/avatars/claude.png"),
            Kind::Codex => Some("icons/avatars/codex.png"),
            Kind::Agy => Some("icons/avatars/agy.png"),
            Kind::Opencode if opencode_avatar() => Some(OPENCODE_AVATAR),
            _ => None,
        };
        if let Some(path) = picture {
            return img(path).flex_none().size(px(size)).rounded(px(size * round)).into_any_element();
        }
    }
    let (path, color) = match kind {
        Kind::Claude => ("icons/claude.svg", 0xd97757),
        Kind::Codex => ("icons/codex.svg", fg),
        Kind::Agy => ("icons/agy.svg", 0x8ab4f8),
        _ => ("icons/opencode.svg", fg2),
    };
    svg().path(path).flex_none().size(px(size)).text_color(rgb(color)).into_any_element()
}

/// mine's terminal icon (">_", a 16-unit stroke drawing) at `size` px.
fn terminal_mark(size: f32, color: u32) -> AnyElement {
    use gpui::{PathBuilder, canvas, point};
    canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let k = size / 16.;
            let at = |x: f32, y: f32| point(b.origin.x + px(x * k), b.origin.y + px(y * k));
            let mut path = PathBuilder::stroke(px(1.4 * k)).with_style(gpui::PathStyle::Stroke(gpui::StrokeOptions {
                line_width: 1.4 * k,
                line_cap: gpui::LineCap::Round,
                line_join: gpui::LineJoin::Round,
                ..Default::default()
            }));
            path.move_to(at(3., 4.5));
            path.line_to(at(6.5, 8.));
            path.line_to(at(3., 11.5));
            path.move_to(at(8.5, 12.));
            path.line_to(at(13., 12.));
            if let Ok(path) = path.build() {
                window.paint_path(path, rgb(color));
            }
        },
    )
    .flex_none()
    .size(px(size))
    .into_any_element()
}

/// mine's chat button icon (a speech bubble, a 16-unit stroke drawing) at `size` px.
pub fn chat_mark(size: f32, color: u32) -> AnyElement {
    use gpui::{PathBuilder, canvas, point};
    canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let k = size / 16.;
            let at = |x: f32, y: f32| point(b.origin.x + px(x * k), b.origin.y + px(y * k));
            let mut path = PathBuilder::stroke(px(1.4 * k)).with_style(gpui::PathStyle::Stroke(gpui::StrokeOptions {
                line_width: 1.4 * k,
                line_join: gpui::LineJoin::Round,
                ..Default::default()
            }));
            path.move_to(at(2.5, 3.5));
            for (x, y) in [(13.5, 3.5), (13.5, 10.5), (7.5, 10.5), (4.5, 13.), (4.5, 10.5), (2.5, 10.5)] {
                path.line_to(at(x, y));
            }
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, rgb(color));
            }
        },
    )
    .flex_none()
    .size(px(size))
    .into_any_element()
}

/// mine's photo button icon (a framed picture, an 18-unit stroke drawing) at `size` px.
pub fn photo_mark(size: f32, color: u32) -> AnyElement {
    use gpui::{PathBuilder, canvas, point};
    canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let k = size / 18.;
            let at = |x: f32, y: f32| point(b.origin.x + px(x * k), b.origin.y + px(y * k));
            let mut path = PathBuilder::stroke(px(1.4 * k)).with_style(gpui::PathStyle::Stroke(gpui::StrokeOptions {
                line_width: 1.4 * k,
                line_join: gpui::LineJoin::Round,
                ..Default::default()
            }));
            // The frame: a rectangle 2,3 – 16,15 with corners of 3.
            path.move_to(at(5., 3.));
            path.line_to(at(13., 3.));
            path.curve_to(at(16., 6.), at(16., 3.));
            path.line_to(at(16., 12.));
            path.curve_to(at(13., 15.), at(16., 15.));
            path.line_to(at(5., 15.));
            path.curve_to(at(2., 12.), at(2., 15.));
            path.line_to(at(2., 6.));
            path.curve_to(at(5., 3.), at(2., 3.));
            path.close();
            // The sun: a circle of 1.4 at 6.5,7.5.
            let r = 1.4;
            path.move_to(at(6.5 + r, 7.5));
            for i in 1..=12 {
                let a = std::f32::consts::TAU * i as f32 / 12.;
                path.line_to(at(6.5 + r * a.cos(), 7.5 + r * a.sin()));
            }
            // The hills.
            path.move_to(at(2.5, 13.));
            for (x, y) in [(6.5, 9.), (9.5, 12.), (11.5, 10.), (15.5, 14.)] {
                path.line_to(at(x, y));
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, rgb(color));
            }
        },
    )
    .flex_none()
    .size(px(size))
    .into_any_element()
}

/// The orchestration tracks' button icon: three lanes with their bars (a 16-unit drawing) at `size` px.
pub fn tracks_mark(size: f32, color: u32) -> AnyElement {
    use gpui::{Bounds, canvas, fill, point};
    canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let k = size / 16.;
            for (x, y, w) in [(1.5, 3., 6.), (5.5, 7.2, 9.), (1.5, 11.4, 3.5), (8., 11.4, 5.)] {
                window.paint_quad(fill(Bounds::new(point(b.origin.x + px(x * k), b.origin.y + px(y * k)), gpui::size(px(w * k), px(1.8 * k))), rgb(color)));
            }
        },
    )
    .flex_none()
    .size(px(size))
    .into_any_element()
}

/// mine's pipeline button icon (three joined circles, a 16-unit stroke drawing) at `size` px.
pub fn pipe_mark(size: f32, color: u32) -> AnyElement {
    use gpui::{PathBuilder, canvas, point};
    canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let k = size / 16.;
            let at = |x: f32, y: f32| point(b.origin.x + px(x * k), b.origin.y + px(y * k));
            let mut path = PathBuilder::stroke(px(1.4 * k)).with_style(gpui::PathStyle::Stroke(gpui::StrokeOptions { line_width: 1.4 * k, ..Default::default() }));
            for (cx_, cy) in [(3.5, 4.), (12.5, 4.), (8., 12.5)] {
                let r = 1.8;
                path.move_to(at(cx_ + r, cy));
                for i in 1..=14 {
                    let a = std::f32::consts::TAU * i as f32 / 14.;
                    path.line_to(at(cx_ + r * a.cos(), cy + r * a.sin()));
                }
            }
            for ((x1, y1), (x2, y2)) in [((5.3, 4.), (10.7, 4.)), ((4.5, 5.6), (7.1, 10.8)), ((11.5, 5.6), (8.9, 10.8))] {
                path.move_to(at(x1, y1));
                path.line_to(at(x2, y2));
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, rgb(color));
            }
        },
    )
    .flex_none()
    .size(px(size))
    .into_any_element()
}

/// Whether the user's own OpenCode picture is there (looked up once: it is drawn every frame).
fn opencode_avatar() -> bool {
    static HAS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *HAS.get_or_init(nook::assets::has_opencode_avatar)
}

/// The chrome's font: Pretendard (mine's UI font) when assets\\PretendardVariable.ttf sits next to the exe (as
/// get-assets.ps1 puts it next to mine.exe), else Segoe UI. Never the terminal's font.
static UI_FONT: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

pub fn ui_font() -> &'static str {
    UI_FONT.get().copied().unwrap_or("Segoe UI")
}

/// Loads Pretendard once at start (a missing or unreadable file: Segoe UI, nothing said).
pub fn load_ui_font(cx: &gpui::App) {
    let Some(path) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("assets").join("PretendardVariable.ttf"))) else { return };
    let Ok(bytes) = std::fs::read(&path) else { return };
    match cx.text_system().add_fonts(vec![Cow::Owned(bytes)]) {
        Ok(()) => {
            let _ = UI_FONT.set("Pretendard Variable");
        }
        Err(e) => crate::log(&format!("ui font {}: {e}", path.display())),
    }
}
