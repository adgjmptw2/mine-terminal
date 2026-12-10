//! The window and taskbar icon, drawn at run time (no resource compiler on this toolchain): a rounded square
//! in the accent colour with a dark prompt chevron.

/// Straight (not premultiplied) RGBA, `size`×`size`.
pub fn rgba(size: u32) -> Vec<u8> {
    let s = size as f32;
    let accent = [0x9f, 0xca, 0xfc];
    let dark = [0x10, 0x14, 0x18];
    let radius = s * 0.22;
    let stroke = (s * 0.11).max(1.5);
    // Chevron ">" from (0.30, 0.30) to (0.52, 0.50) to (0.30, 0.70), and an underscore at the right.
    let pts = [(0.30 * s, 0.30 * s), (0.52 * s, 0.50 * s), (0.30 * s, 0.70 * s)];
    let bar = (0.56 * s, 0.64 * s, 0.74 * s, 0.64 * s + stroke);
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let a = rounded_rect_cover(px, py, s, radius);
            let d = seg_dist(px, py, pts[0], pts[1]).min(seg_dist(px, py, pts[1], pts[2]));
            let on_chevron = (stroke / 2.0 + 0.5 - d).clamp(0.0, 1.0);
            let on_bar = if px >= bar.0 && px <= bar.2 && py >= bar.1 && py <= bar.3 { 1.0 } else { 0.0 };
            let ink = on_chevron.max(on_bar);
            let c: Vec<u8> = (0..3).map(|i| (accent[i] as f32 * (1.0 - ink) + dark[i] as f32 * ink) as u8).collect();
            out.extend_from_slice(&[c[0], c[1], c[2], (a * 255.0) as u8]);
        }
    }
    out
}

fn rounded_rect_cover(px: f32, py: f32, s: f32, r: f32) -> f32 {
    let cx = px.clamp(r, s - r);
    let cy = py.clamp(r, s - r);
    let d = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
    (r + 0.5 - d).clamp(0.0, 1.0)
}

fn seg_dist(px: f32, py: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = (((px - a.0) * dx + (py - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    ((px - a.0 - t * dx).powi(2) + (py - a.1 - t * dy).powi(2)).sqrt()
}

#[cfg(test)]
mod tests {
    #[test]
    fn icon_has_the_right_size_and_transparent_corners() {
        let px = super::rgba(32);
        assert_eq!(px.len(), 32 * 32 * 4);
        assert_eq!(px[3], 0, "top-left corner is outside the rounded square");
        let centre = ((16 * 32 + 16) * 4 + 3) as usize;
        assert_eq!(px[centre], 255);
    }
}
