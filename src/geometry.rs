//! Window position and size kept between runs, in physical pixels.

use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Placement {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
}

/// A monitor's work area: (left, top, right, bottom).
pub type Area = (i32, i32, i32, i32);

pub fn load(path: &Path) -> Option<Placement> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

pub fn save(path: &Path, p: &Placement) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, serde_json::to_vec_pretty(p).unwrap_or_default()).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

/// Keeps a saved placement only if its title strip is reachable on some monitor (monitors change between
/// runs), and clamps a size larger than that monitor.
pub fn usable(p: Placement, areas: &[Area], min: (u32, u32)) -> Option<Placement> {
    if p.width < min.0 || p.height < min.1 {
        return None;
    }
    // The top 32 px (title strip) must overlap a work area by at least 80 px horizontally.
    let strip = (p.x, p.y, p.x + p.width as i32, p.y + 32);
    let area = areas.iter().find(|a| {
        let w = strip.2.min(a.2) - strip.0.max(a.0);
        let h = strip.3.min(a.3) - strip.1.max(a.1);
        w >= 80 && h >= 16
    })?;
    let (aw, ah) = ((area.2 - area.0) as u32, (area.3 - area.1) as u32);
    Some(Placement { width: p.width.min(aw), height: p.height.min(ah), ..p })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Area = (0, 0, 1920, 1040);

    fn p(x: i32, y: i32, w: u32, h: u32) -> Placement {
        Placement { x, y, width: w, height: h, maximized: false }
    }

    #[test]
    fn on_screen_placement_is_kept() {
        assert_eq!(usable(p(100, 100, 1000, 700), &[SCREEN], (480, 300)), Some(p(100, 100, 1000, 700)));
    }

    #[test]
    fn placement_on_a_missing_monitor_is_dropped() {
        assert_eq!(usable(p(2500, 100, 1000, 700), &[SCREEN], (480, 300)), None);
        assert_eq!(usable(p(100, -500, 1000, 700), &[SCREEN], (480, 300)), None);
    }

    #[test]
    fn oversized_placement_is_clamped() {
        assert_eq!(usable(p(0, 0, 4000, 3000), &[SCREEN], (480, 300)), Some(p(0, 0, 1920, 1040)));
    }

    #[test]
    fn tiny_placement_is_dropped() {
        assert_eq!(usable(p(0, 0, 100, 100), &[SCREEN], (480, 300)), None);
    }

    #[test]
    fn round_trips_through_a_file() {
        let dir = std::env::temp_dir().join(format!("nook-geom-{}", std::process::id()));
        let f = dir.join("window.json");
        let v = Placement { x: -5, y: 7, width: 900, height: 600, maximized: true };
        save(&f, &v);
        assert_eq!(load(&f), Some(v));
        let _ = std::fs::remove_dir_all(dir);
    }
}
