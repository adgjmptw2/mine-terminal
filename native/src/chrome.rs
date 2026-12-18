//! The window's frame: no system title bar; the strip (workspace.rs) has an empty part that drags the window
//! (Windows snap layouts, double-click maximize) and three buttons that are the window's own minimize, maximize and
//! close areas (gpui reports them to Windows' hit test). Placement is kept between runs in the data folder.

use gpui::{App, Bounds, Window, WindowBounds, WindowControlArea, div, point, prelude::*, px, rgb, size};

pub const TITLE_H: f32 = 40.;
const MIN: (f32, f32) = (480., 300.);

pub fn control(glyph: &'static str, area: WindowControlArea, close: bool) -> impl IntoElement {
    div()
        // Never squeezed by the tabs (a tab being renamed is wider than the strip planned for).
        .flex_none()
        .w(px(46.))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(12.))
        .window_control_area(area)
        .hover(move |s| if close { s.bg(rgb(0xe81123)).text_color(rgb(0xffffff)) } else { s.bg(crate::theme::c().ink(0.08)) })
        .child(glyph)
}

/// `window-native.json` in the data folder, in logical pixels: mine.exe's window.json beside it is in physical pixels
/// (the two share mine's data folder; at 150 % each would open the other's window the wrong size).
fn placement_file() -> std::path::PathBuf {
    nook::paths::data_dir().join("window-native.json")
}

/// Whether a window at `b` can be grabbed: a good part of its title strip shows on one of `displays` (a window left
/// over the edge of a screen since unplugged, a sliver of it still on another, would open where it cannot be moved).
fn reachable(b: Bounds<gpui::Pixels>, displays: &[Bounds<gpui::Pixels>]) -> bool {
    let strip = Bounds::new(b.origin, size(b.size.width, px(TITLE_H)));
    displays.iter().any(|d| {
        let i = d.intersect(&strip);
        i.size.width >= px(120.) && i.size.height >= px(20.)
    })
}

/// Where the window opens: the saved place if it is big enough and can be grabbed on a display now, else 1100×700
/// centered.
pub fn initial_bounds(cx: &App) -> WindowBounds {
    let fallback = || WindowBounds::Windowed(Bounds::centered(None, size(px(1100.), px(700.)), cx));
    if crate::smoke::name().is_some() {
        return fallback();
    }
    let Some(p) = nook::geometry::load(&placement_file()) else { return fallback() };
    let b = Bounds::new(point(px(p.x as f32), px(p.y as f32)), size(px(p.width as f32), px(p.height as f32)));
    let displays: Vec<Bounds<gpui::Pixels>> = cx.displays().iter().map(|d| d.bounds()).collect();
    let seen = reachable(b, &displays);
    if !seen || (p.width as f32) < MIN.0 || (p.height as f32) < MIN.1 {
        return fallback();
    }
    if p.maximized { WindowBounds::Maximized(b) } else { WindowBounds::Windowed(b) }
}

/// Keeps where the window is (not in test runs).
pub fn save_placement(window: &Window) {
    if crate::smoke::name().is_some() {
        return;
    }
    let (b, maximized) = match window.window_bounds() {
        WindowBounds::Windowed(b) => (b, false),
        WindowBounds::Maximized(b) | WindowBounds::Fullscreen(b) => (b, true),
    };
    let p = nook::geometry::Placement {
        x: f32::from(b.origin.x).round() as i32,
        y: f32::from(b.origin.y).round() as i32,
        width: f32::from(b.size.width).round() as u32,
        height: f32::from(b.size.height).round() as u32,
        maximized,
    };
    nook::geometry::save(&placement_file(), &p);
}

pub fn min_size() -> gpui::Size<gpui::Pixels> {
    size(px(MIN.0), px(MIN.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_opens_where_saved_only_if_its_strip_can_be_grabbed() {
        let screen = Bounds::new(point(px(0.), px(0.)), size(px(1920.), px(1080.)));
        let at = |x: f32, y: f32| Bounds::new(point(px(x), px(y)), size(px(1100.), px(700.)));
        assert!(reachable(at(100., 100.), &[screen]));
        // A sliver on the screen (the rest on a monitor since unplugged): not grabbable.
        assert!(!reachable(at(1900., 100.), &[screen]));
        assert!(!reachable(at(100., 1070.), &[screen]), "only the bottom of the strip shows");
        assert!(!reachable(at(-1090., 100.), &[screen]));
        // On a second screen to the left, still there.
        let left = Bounds::new(point(px(-1920.), px(0.)), size(px(1920.), px(1080.)));
        assert!(reachable(at(-1090., 100.), &[screen, left]));
    }
}
