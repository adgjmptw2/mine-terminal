//! Colour maths (mine's ui/color.js): OKLCH <-> sRGB, WCAG contrast, and moving a colour's lightness until it reads
//! on its backgrounds. Colours are "#rrggbb" strings, as in mine.

fn to_lin(c: f64) -> f64 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn to_gam(c: f64) -> f64 {
    if c <= 0.0031308 { 12.92 * c } else { 1.055 * c.powf(1. / 2.4) - 0.055 }
}

/// [r, g, b] in 0..1 from "#rrggbb" (anything after the six digits, an alpha, is ignored).
pub fn hex_to_rgb(hex: &str) -> [f64; 3] {
    let h = hex.trim_start_matches('#');
    let part = |i: usize| h.get(i..i + 2).and_then(|p| u8::from_str_radix(p, 16).ok()).unwrap_or(0) as f64 / 255.;
    [part(0), part(2), part(4)]
}

pub fn rgb_to_hex(rgb: [f64; 3]) -> String {
    let b = |c: f64| (c.clamp(0., 1.) * 255.).round() as u8;
    format!("#{:02x}{:02x}{:02x}", b(rgb[0]), b(rgb[1]), b(rgb[2]))
}

/// "#rrggbb" (or "#rrggbbaa", the alpha ignored) as 0xrrggbb.
pub fn hex_u32(hex: &str) -> u32 {
    let h = hex.trim_start_matches('#');
    h.get(0..6).and_then(|p| u32::from_str_radix(p, 16).ok()).unwrap_or(0)
}

/// The alpha of "#rrggbbaa" (0..1), 1 without one.
pub fn hex_alpha(hex: &str) -> f32 {
    let h = hex.trim_start_matches('#');
    h.get(6..8).and_then(|p| u8::from_str_radix(p, 16).ok()).map_or(1., |a| a as f32 / 255.)
}

pub fn hex_to_oklch(hex: &str) -> [f64; 3] {
    let [r, g, b] = hex_to_rgb(hex).map(to_lin);
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    let ll = 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s;
    let a = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s;
    let bb = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s;
    let c = a.hypot(bb);
    let h = (bb.atan2(a).to_degrees() + 360.) % 360.;
    [ll, c, h]
}

fn oklch_to_linear(l: f64, c: f64, h: f64) -> [f64; 3] {
    let a = c * h.to_radians().cos();
    let b = c * h.to_radians().sin();
    let l_ = (l + 0.3963377774 * a + 0.2158037573 * b).powi(3);
    let m = (l - 0.1055613458 * a - 0.0638541728 * b).powi(3);
    let s = (l - 0.0894841775 * a - 1.291485548 * b).powi(3);
    [
        4.0767416621 * l_ - 3.3077115913 * m + 0.2309699292 * s,
        -1.2684380046 * l_ + 2.6097574011 * m - 0.3413193965 * s,
        -0.0041960863 * l_ - 0.7034186147 * m + 1.707614701 * s,
    ]
}

fn in_gamut(rgb: [f64; 3]) -> bool {
    rgb.iter().all(|c| *c >= -1e-4 && *c <= 1. + 1e-4)
}

/// OKLCH to hex; chroma is reduced (same lightness and hue) until the colour fits in sRGB.
pub fn oklch(l: f64, c: f64, h: f64) -> String {
    let l = l.clamp(0., 1.);
    let mut lin = oklch_to_linear(l, c, h);
    if !in_gamut(lin) {
        let (mut lo, mut hi) = (0., c);
        for _ in 0..24 {
            let mid = (lo + hi) / 2.;
            if in_gamut(oklch_to_linear(l, mid, h)) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        lin = oklch_to_linear(l, lo, h);
    }
    rgb_to_hex(lin.map(to_gam))
}

pub fn luminance(hex: &str) -> f64 {
    let [r, g, b] = hex_to_rgb(hex).map(to_lin);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

pub fn contrast(a: &str, b: &str) -> f64 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// Moves lightness away from `bgs[0]` until `min` contrast is met on all of them (or lightness runs out).
pub fn readable(mut l: f64, c: f64, h: f64, bgs: &[&str], min: f64) -> String {
    let dark = luminance(bgs[0]) > 0.18;
    let step = if dark { -0.01 } else { 0.01 };
    let mut hex = oklch(l, c, h);
    let mut i = 0;
    while i < 100 && bgs.iter().any(|bg| contrast(&hex, bg) < min) {
        l += step;
        if l <= 0. || l >= 1. {
            break;
        }
        hex = oklch(l, c, h);
        i += 1;
    }
    hex
}

/// `hex` with its lightness moved (hue and chroma kept) until it reaches `min` contrast on every one of `bgs`.
#[allow(dead_code)] // the wallpaper colour (step 2) uses it
pub fn nudge(hex: &str, bgs: &[&str], min: f64) -> String {
    if bgs.iter().all(|bg| contrast(hex, bg) >= min) {
        return hex.to_string();
    }
    let [l, c, h] = hex_to_oklch(hex);
    readable(l, c, h, bgs, min)
}

/// `over` at `alpha` on `under` (both 0xrrggbb).
pub fn blend(over: u32, alpha: f32, under: u32) -> u32 {
    let ch = |v: u32, s: u32| ((v >> s) & 0xff) as f32;
    let mix = |s: u32| ((ch(over, s) * alpha + ch(under, s) * (1. - alpha)).round() as u32) << s;
    mix(16) | mix(8) | mix(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oklch_round_trip() {
        for hex in ["#9fcafc", "#101418", "#e1e2e8", "#feb868"] {
            let [l, c, h] = hex_to_oklch(hex);
            assert_eq!(oklch(l, c, h), hex);
        }
    }

    #[test]
    fn hex_parts_and_blend() {
        assert_eq!(hex_u32("#34618e66"), 0x34618e);
        assert!((hex_alpha("#34618e66") - 0.4).abs() < 0.001);
        assert_eq!(hex_alpha("#34618e"), 1.);
        // mine's selection #34618e66 over the terminal's #0c141e (colors.rs had it as 0x1d3550 before themes).
        assert_eq!(blend(0x34618e, hex_alpha("#34618e66"), 0x0c141e), 0x1c334b);
    }
}
