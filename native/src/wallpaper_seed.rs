//! The background picture's colour (mine's theme-panel.js pictureColor: Material's QuantizerCelebi + Score, as Aynx
//! does it): the picture at 128 px at most, its opaque pixels quantised to 128 colours (Wu, then weighted k-means in
//! L*a*b*), and the colour that scores best on hue share and chroma (CAM16). Material's k-means starts from random
//! assignments, so mine's answer can differ a little between runs; this one starts each pixel at its nearest Wu
//! colour, the same every time. No gpui here (unit tests).

const FALLBACK: u32 = 0x4285f4;

fn linearized(c: u8) -> f64 {
    let n = c as f64 / 255.;
    if n <= 0.040449936 { n / 12.92 * 100. } else { ((n + 0.055) / 1.055).powf(2.4) * 100. }
}

fn delinearized(c: f64) -> u8 {
    let n = c / 100.;
    let d = if n <= 0.0031308 { n * 12.92 } else { 1.055 * n.powf(1. / 2.4) - 0.055 };
    (d * 255.).round().clamp(0., 255.) as u8
}

const WHITE: [f64; 3] = [95.047, 100., 108.883];
const E: f64 = 216. / 24389.;
const KAPPA: f64 = 24389. / 27.;

fn lab_f(t: f64) -> f64 {
    if t > E { t.cbrt() } else { (KAPPA * t + 16.) / 116. }
}

fn lab_invf(ft: f64) -> f64 {
    let ft3 = ft * ft * ft;
    if ft3 > E { ft3 } else { (116. * ft - 16.) / KAPPA }
}

fn xyz(rgb: [u8; 3]) -> [f64; 3] {
    let [r, g, b] = rgb.map(linearized);
    [
        0.41233895 * r + 0.35762064 * g + 0.18051042 * b,
        0.2126 * r + 0.7152 * g + 0.0722 * b,
        0.01932141 * r + 0.11916382 * g + 0.95034478 * b,
    ]
}

fn lab(rgb: [u8; 3]) -> [f64; 3] {
    let [x, y, z] = xyz(rgb);
    let (fx, fy, fz) = (lab_f(x / WHITE[0]), lab_f(y / WHITE[1]), lab_f(z / WHITE[2]));
    [116. * fy - 16., 500. * (fx - fy), 200. * (fy - fz)]
}

fn from_lab(l: [f64; 3]) -> [u8; 3] {
    let fy = (l[0] + 16.) / 116.;
    let fx = l[1] / 500. + fy;
    let fz = fy - l[2] / 200.;
    let (x, y, z) = (lab_invf(fx) * WHITE[0], lab_invf(fy) * WHITE[1], lab_invf(fz) * WHITE[2]);
    [
        delinearized(3.2413774792388685 * x - 1.5376652402851851 * y - 0.49885366846268053 * z),
        delinearized(-0.9692436362808796 * x + 1.8759675015077202 * y + 0.04155505740717559 * z),
        delinearized(0.05562093689691305 * x - 0.20395524564742123 * y + 1.0571799111220335 * z),
    ]
}

fn dist(a: &[f64; 3], b: &[f64; 3]) -> f64 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)
}

// ---- Wu ---------------------------------------------------------------------------------------------------------

const BITS: u32 = 5;
const SIDE: usize = 33;
const TOTAL: usize = SIDE * SIDE * SIDE;

fn idx(r: usize, g: usize, b: usize) -> usize {
    (r << (BITS * 2)) + (r << (BITS + 1)) + r + (g << BITS) + g + b
}

#[derive(Clone, Copy, Default)]
struct Cube {
    r0: usize,
    r1: usize,
    g0: usize,
    g1: usize,
    b0: usize,
    b1: usize,
    vol: usize,
}

#[derive(Clone, Copy)]
enum Dir {
    R,
    G,
    B,
}

struct Wu {
    w: Vec<f64>,
    mr: Vec<f64>,
    mg: Vec<f64>,
    mb: Vec<f64>,
    m2: Vec<f64>,
}

impl Wu {
    fn new(counts: &[([u8; 3], u32)]) -> Wu {
        let mut wu = Wu { w: vec![0.; TOTAL], mr: vec![0.; TOTAL], mg: vec![0.; TOTAL], mb: vec![0.; TOTAL], m2: vec![0.; TOTAL] };
        for &([r, g, b], n) in counts {
            let i = idx((r >> (8 - BITS)) as usize + 1, (g >> (8 - BITS)) as usize + 1, (b >> (8 - BITS)) as usize + 1);
            let (n, rf, gf, bf) = (n as f64, r as f64, g as f64, b as f64);
            wu.w[i] += n;
            wu.mr[i] += n * rf;
            wu.mg[i] += n * gf;
            wu.mb[i] += n * bf;
            wu.m2[i] += n * (rf * rf + gf * gf + bf * bf);
        }
        // Cumulative moments.
        for r in 1..SIDE {
            let mut area = [[0f64; SIDE]; 5];
            for g in 1..SIDE {
                let mut line = [0f64; 5];
                #[allow(clippy::needless_range_loop)] // b is a grid coordinate (idx), not only an index into area
                for b in 1..SIDE {
                    let i = idx(r, g, b);
                    let prev = idx(r - 1, g, b);
                    let tables: [&mut Vec<f64>; 5] = [&mut wu.w, &mut wu.mr, &mut wu.mg, &mut wu.mb, &mut wu.m2];
                    for (k, t) in tables.into_iter().enumerate() {
                        line[k] += t[i];
                        area[k][b] += line[k];
                        t[i] = t[prev] + area[k][b];
                    }
                }
            }
        }
        wu
    }

    fn vol(c: &Cube, m: &[f64]) -> f64 {
        m[idx(c.r1, c.g1, c.b1)] - m[idx(c.r1, c.g1, c.b0)] - m[idx(c.r1, c.g0, c.b1)] + m[idx(c.r1, c.g0, c.b0)] - m[idx(c.r0, c.g1, c.b1)]
            + m[idx(c.r0, c.g1, c.b0)]
            + m[idx(c.r0, c.g0, c.b1)]
            - m[idx(c.r0, c.g0, c.b0)]
    }

    fn bottom(c: &Cube, d: Dir, m: &[f64]) -> f64 {
        match d {
            Dir::R => -m[idx(c.r0, c.g1, c.b1)] + m[idx(c.r0, c.g1, c.b0)] + m[idx(c.r0, c.g0, c.b1)] - m[idx(c.r0, c.g0, c.b0)],
            Dir::G => -m[idx(c.r1, c.g0, c.b1)] + m[idx(c.r1, c.g0, c.b0)] + m[idx(c.r0, c.g0, c.b1)] - m[idx(c.r0, c.g0, c.b0)],
            Dir::B => -m[idx(c.r1, c.g1, c.b0)] + m[idx(c.r1, c.g0, c.b0)] + m[idx(c.r0, c.g1, c.b0)] - m[idx(c.r0, c.g0, c.b0)],
        }
    }

    fn top(c: &Cube, d: Dir, p: usize, m: &[f64]) -> f64 {
        match d {
            Dir::R => m[idx(p, c.g1, c.b1)] - m[idx(p, c.g1, c.b0)] - m[idx(p, c.g0, c.b1)] + m[idx(p, c.g0, c.b0)],
            Dir::G => m[idx(c.r1, p, c.b1)] - m[idx(c.r1, p, c.b0)] - m[idx(c.r0, p, c.b1)] + m[idx(c.r0, p, c.b0)],
            Dir::B => m[idx(c.r1, c.g1, p)] - m[idx(c.r1, c.g0, p)] - m[idx(c.r0, c.g1, p)] + m[idx(c.r0, c.g0, p)],
        }
    }

    fn variance(&self, c: &Cube) -> f64 {
        let (dr, dg, db) = (Self::vol(c, &self.mr), Self::vol(c, &self.mg), Self::vol(c, &self.mb));
        let xx = Self::vol(c, &self.m2);
        xx - (dr * dr + dg * dg + db * db) / Self::vol(c, &self.w)
    }

    /// (cut place or None, the best split's score) along `d`.
    fn maximize(&self, c: &Cube, d: Dir, first: usize, last: usize, whole: [f64; 4]) -> (Option<usize>, f64) {
        let bottom = [Self::bottom(c, d, &self.mr), Self::bottom(c, d, &self.mg), Self::bottom(c, d, &self.mb), Self::bottom(c, d, &self.w)];
        let (mut max, mut cut) = (0., None);
        for i in first..last {
            let half = [
                bottom[0] + Self::top(c, d, i, &self.mr),
                bottom[1] + Self::top(c, d, i, &self.mg),
                bottom[2] + Self::top(c, d, i, &self.mb),
                bottom[3] + Self::top(c, d, i, &self.w),
            ];
            if half[3] == 0. {
                continue;
            }
            let mut temp = (half[0] * half[0] + half[1] * half[1] + half[2] * half[2]) / half[3];
            let other = [whole[0] - half[0], whole[1] - half[1], whole[2] - half[2], whole[3] - half[3]];
            if other[3] == 0. {
                continue;
            }
            temp += (other[0] * other[0] + other[1] * other[1] + other[2] * other[2]) / other[3];
            if temp > max {
                max = temp;
                cut = Some(i);
            }
        }
        (cut, max)
    }

    fn cut(&self, one: &mut Cube, two: &mut Cube) -> bool {
        let whole = [Self::vol(one, &self.mr), Self::vol(one, &self.mg), Self::vol(one, &self.mb), Self::vol(one, &self.w)];
        let (cr, mr) = self.maximize(one, Dir::R, one.r0 + 1, one.r1, whole);
        let (cg, mg) = self.maximize(one, Dir::G, one.g0 + 1, one.g1, whole);
        let (cb, mb) = self.maximize(one, Dir::B, one.b0 + 1, one.b1, whole);
        let dir = if mr >= mg && mr >= mb {
            if cr.is_none() {
                return false;
            }
            Dir::R
        } else if mg >= mr && mg >= mb {
            Dir::G
        } else {
            Dir::B
        };
        two.r1 = one.r1;
        two.g1 = one.g1;
        two.b1 = one.b1;
        match dir {
            Dir::R => {
                one.r1 = cr.unwrap_or(one.r1);
                (two.r0, two.g0, two.b0) = (one.r1, one.g0, one.b0);
            }
            Dir::G => {
                one.g1 = cg.unwrap_or(one.g1);
                (two.r0, two.g0, two.b0) = (one.r0, one.g1, one.b0);
            }
            Dir::B => {
                one.b1 = cb.unwrap_or(one.b1);
                (two.r0, two.g0, two.b0) = (one.r0, one.g0, one.b1);
            }
        }
        one.vol = (one.r1 - one.r0) * (one.g1 - one.g0) * (one.b1 - one.b0);
        two.vol = (two.r1 - two.r0) * (two.g1 - two.g0) * (two.b1 - two.b0);
        true
    }

    fn colors(&self, max: usize) -> Vec<[u8; 3]> {
        let mut cubes = vec![Cube::default(); max];
        cubes[0] = Cube { r0: 0, r1: SIDE - 1, g0: 0, g1: SIDE - 1, b0: 0, b1: SIDE - 1, vol: 0 };
        let mut variance = vec![0f64; max];
        let mut count = max;
        let mut next = 0;
        let mut i = 1;
        while i < max {
            let (head, tail) = cubes.split_at_mut(i);
            if self.cut(&mut head[next], &mut tail[0]) {
                variance[next] = if head[next].vol > 1 { self.variance(&head[next]) } else { 0. };
                variance[i] = if tail[0].vol > 1 { self.variance(&tail[0]) } else { 0. };
            } else {
                variance[next] = 0.;
                i -= 1;
            }
            next = 0;
            let mut temp = variance[0];
            for (j, v) in variance.iter().enumerate().take(i + 1).skip(1) {
                if *v > temp {
                    temp = *v;
                    next = j;
                }
            }
            if temp <= 0. {
                count = i + 1;
                break;
            }
            i += 1;
        }
        cubes[..count]
            .iter()
            .filter_map(|c| {
                let w = Self::vol(c, &self.w);
                (w > 0.).then(|| [(Self::vol(c, &self.mr) / w).round() as u8, (Self::vol(c, &self.mg) / w).round() as u8, (Self::vol(c, &self.mb) / w).round() as u8])
            })
            .collect()
    }
}

// ---- weighted k-means in L*a*b* ------------------------------------------------------------------------------------

/// Colour → population, Material's QuantizerWsmeans from Wu's colours (each pixel starting at its nearest one).
fn wsmeans(counts: &[([u8; 3], u32)], start: &[[u8; 3]], max: usize) -> Vec<([u8; 3], u32)> {
    let points: Vec<[f64; 3]> = counts.iter().map(|c| lab(c.0)).collect();
    let mut clusters: Vec<[f64; 3]> = start.iter().map(|c| lab(*c)).collect();
    let k = max.min(points.len()).min(clusters.len().max(1));
    clusters.truncate(k);
    if clusters.is_empty() {
        return Vec::new();
    }
    let nearest = |p: &[f64; 3], cl: &[[f64; 3]]| (0..cl.len()).min_by(|&a, &b| dist(p, &cl[a]).total_cmp(&dist(p, &cl[b]))).unwrap_or(0);
    let mut assign: Vec<usize> = points.iter().map(|p| nearest(p, &clusters)).collect();
    let mut sums = vec![0u32; k];
    for iteration in 0..10 {
        // Distances between clusters, to skip ones too far to win (Material's 4× rule).
        let between: Vec<Vec<f64>> = (0..k).map(|i| (0..k).map(|j| dist(&clusters[i], &clusters[j])).collect()).collect();
        let mut moved = 0;
        for (i, p) in points.iter().enumerate() {
            let prev = assign[i];
            let prev_d = dist(p, &clusters[prev]);
            let (mut best_d, mut best) = (prev_d, None);
            for j in 0..k {
                if between[prev][j] >= 4. * prev_d {
                    continue;
                }
                let d = dist(p, &clusters[j]);
                if d < best_d {
                    best_d = d;
                    best = Some(j);
                }
            }
            if let Some(j) = best
                && (best_d.sqrt() - prev_d.sqrt()).abs() > 3.
            {
                moved += 1;
                assign[i] = j;
            }
        }
        if moved == 0 && iteration != 0 {
            break;
        }
        let mut acc = vec![[0f64; 3]; k];
        sums = vec![0; k];
        for (i, p) in points.iter().enumerate() {
            let (c, n) = (assign[i], counts[i].1);
            sums[c] += n;
            for d in 0..3 {
                acc[c][d] += p[d] * n as f64;
            }
        }
        for c in 0..k {
            clusters[c] = if sums[c] == 0 { [0.; 3] } else { [acc[c][0] / sums[c] as f64, acc[c][1] / sums[c] as f64, acc[c][2] / sums[c] as f64] };
        }
    }
    let mut out: Vec<([u8; 3], u32)> = Vec::new();
    for c in 0..k {
        if sums[c] == 0 {
            continue;
        }
        let rgb = from_lab(clusters[c]);
        if !out.iter().any(|o| o.0 == rgb) {
            out.push((rgb, sums[c]));
        }
    }
    out
}

// ---- CAM16 hue and chroma (Material's default viewing conditions) -------------------------------------------------

struct View {
    rgb_d: [f64; 3],
    fl: f64,
    nbb: f64,
    aw: f64,
    c: f64,
    z: f64,
    nc: f64,
    n: f64,
}

fn view() -> View {
    let y_from_lstar = |l: f64| 100. * lab_invf((l + 16.) / 116.);
    let adapting = 200. / std::f64::consts::PI * y_from_lstar(50.) / 100.;
    let [x, y, z] = WHITE;
    let rw = x * 0.401288 + y * 0.650173 + z * -0.051461;
    let gw = x * -0.250268 + y * 1.204414 + z * 0.045854;
    let bw = x * -0.002079 + y * 0.048952 + z * 0.953127;
    let f = 0.8 + 2. / 10.;
    let c = 0.59 + (0.69 - 0.59) * ((f - 0.9) * 10.);
    let d = (f * (1. - (1. / 3.6) * ((-adapting - 42.) / 92.).exp())).clamp(0., 1.);
    let rgb_d = [d * (100. / rw) + 1. - d, d * (100. / gw) + 1. - d, d * (100. / bw) + 1. - d];
    let k = 1. / (5. * adapting + 1.);
    let k4 = k.powi(4);
    let k4f = 1. - k4;
    let fl = k4 * adapting + 0.1 * k4f * k4f * (5. * adapting).cbrt();
    let n = y_from_lstar(50.) / WHITE[1];
    let zz = 1.48 + n.sqrt();
    let nbb = 0.725 / n.powf(0.2);
    let factor = |v: f64, w: f64| (fl * v * w / 100.).powf(0.42);
    let ra = [factor(rgb_d[0], rw), factor(rgb_d[1], gw), factor(rgb_d[2], bw)].map(|a| 400. * a / (a + 27.13));
    let aw = (2. * ra[0] + ra[1] + 0.05 * ra[2]) * nbb;
    View { rgb_d, fl, nbb, aw, c, z: zz, nc: f, n }
}

/// (hue in degrees, chroma) of a colour, as Material's Hct.
fn hue_chroma(rgb: [u8; 3], v: &View) -> (f64, f64) {
    let [x, y, z] = xyz(rgb);
    let rc = 0.401288 * x + 0.650173 * y - 0.051461 * z;
    let gc = -0.250268 * x + 1.204414 * y + 0.045854 * z;
    let bc = -0.002079 * x + 0.048952 * y + 0.953127 * z;
    let adapt = |c: f64, d: f64| {
        let cd = d * c;
        let af = (v.fl * cd.abs() / 100.).powf(0.42);
        cd.signum() * 400. * af / (af + 27.13)
    };
    let (ra, ga, ba) = (adapt(rc, v.rgb_d[0]), adapt(gc, v.rgb_d[1]), adapt(bc, v.rgb_d[2]));
    let a = (11. * ra - 12. * ga + ba) / 11.;
    let b = (ra + ga - 2. * ba) / 9.;
    let u = (20. * ra + 20. * ga + 21. * ba) / 20.;
    let p2 = (40. * ra + 20. * ga + ba) / 20.;
    let mut hue = b.atan2(a).to_degrees();
    if hue < 0. {
        hue += 360.;
    } else if hue >= 360. {
        hue -= 360.;
    }
    let ac = p2 * v.nbb;
    let j = 100. * (ac / v.aw).powf(v.c * v.z);
    let hue_prime = if hue < 20.14 { hue + 360. } else { hue };
    let e_hue = 0.25 * ((hue_prime.to_radians() + 2.).cos() + 3.8);
    let p1 = 50000. / 13. * e_hue * v.nc * v.nbb;
    let t = p1 * a.hypot(b) / (u + 0.305);
    let alpha = (1.64 - 0.29f64.powf(v.n)).powf(0.73) * t.powf(0.9);
    (hue, alpha * (j / 100.).sqrt())
}

/// The best scoring colour (Material's Score, its first pick): hue share around it and chroma near 48.
fn score(colors: &[([u8; 3], u32)]) -> u32 {
    let v = view();
    let hct: Vec<(f64, f64, [u8; 3])> = colors.iter().map(|(c, _)| {
        let (h, ch) = hue_chroma(*c, &v);
        (h, ch, *c)
    }).collect();
    let mut hue_pop = [0f64; 360];
    let total: f64 = colors.iter().map(|c| c.1 as f64).sum();
    for (i, (h, _, _)) in hct.iter().enumerate() {
        hue_pop[(h.floor() as usize) % 360] += colors[i].1 as f64;
    }
    let mut excited = [0f64; 360];
    for (h, pop) in hue_pop.iter().enumerate() {
        let share = pop / total.max(1.);
        for i in (h as i32 - 14)..(h as i32 + 16) {
            excited[i.rem_euclid(360) as usize] += share;
        }
    }
    let mut best: Option<(f64, [u8; 3])> = None;
    for (h, ch, c) in &hct {
        let share = excited[(h.round() as i32).rem_euclid(360) as usize];
        if *ch < 5. || share <= 0.01 {
            continue;
        }
        let s = share * 100. * 0.7 + (ch - 48.) * if *ch < 48. { 0.1 } else { 0.3 };
        if best.is_none_or(|b| s > b.0) {
            best = Some((s, *c));
        }
    }
    best.map_or(FALLBACK, |(_, [r, g, b])| ((r as u32) << 16) | ((g as u32) << 8) | b as u32)
}

/// The picture's colour as "#rrggbb" from its pixels (RGBA, any size: it is sampled to 128 px), or None without any
/// opaque pixel.
pub fn seed(rgba: &[u8], w: u32, h: u32) -> Option<String> {
    let scale = (128. / w.max(h) as f64).min(1.);
    let (sw, sh) = (((w as f64 * scale).round() as u32).max(1), ((h as f64 * scale).round() as u32).max(1));
    let mut counts: std::collections::HashMap<[u8; 3], u32> = Default::default();
    // Box-average each sample cell (a canvas drawImage downscale averages too).
    for y in 0..sh {
        let (y0, y1) = ((y * h / sh) as usize, (((y + 1) * h / sh) as usize).max((y * h / sh) as usize + 1));
        for x in 0..sw {
            let (x0, x1) = ((x * w / sw) as usize, (((x + 1) * w / sw) as usize).max((x * w / sw) as usize + 1));
            let (mut acc, mut n, mut opaque) = ([0u64; 3], 0u64, true);
            for yy in y0..y1.min(h as usize) {
                for xx in x0..x1.min(w as usize) {
                    let i = (yy * w as usize + xx) * 4;
                    let Some(px) = rgba.get(i..i + 4) else { continue };
                    opaque &= px[3] == 255;
                    for d in 0..3 {
                        acc[d] += px[d] as u64;
                    }
                    n += 1;
                }
            }
            if n == 0 || !opaque {
                continue;
            }
            let c = [(acc[0] / n) as u8, (acc[1] / n) as u8, (acc[2] / n) as u8];
            *counts.entry(c).or_default() += 1;
        }
    }
    if counts.is_empty() {
        return None;
    }
    let mut list: Vec<([u8; 3], u32)> = counts.into_iter().collect();
    list.sort_unstable_by_key(|c| (c.0[0], c.0[1], c.0[2]));
    let start = Wu::new(&list).colors(128);
    let pops = wsmeans(&list, &start, 128);
    Some(format!("#{:06x}", score(&pops)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 3]) -> Vec<u8> {
        let mut v = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let [r, g, b] = f(x, y);
                v.extend([r, g, b, 255]);
            }
        }
        v
    }

    fn hue_of(hex: &str) -> f64 {
        crate::color::hex_to_oklch(hex)[2]
    }

    #[test]
    fn lab_round_trip() {
        for c in [[0, 0, 0], [255, 255, 255], [200, 30, 40], [12, 200, 90], [40, 60, 220]] {
            assert_eq!(from_lab(lab(c)), c);
        }
    }

    #[test]
    fn the_big_colourful_part_wins_and_grey_falls_back() {
        // Mostly orange with a little blue: orange.
        let p = picture(200, 100, |x, _| if x < 170 { [230, 120, 40] } else { [40, 80, 220] });
        let s = seed(&p, 200, 100).unwrap();
        let h = hue_of(&s);
        assert!((30.0..90.0).contains(&h), "{s} hue {h}");
        // Grey only: Material's fallback blue.
        let g = picture(64, 64, |x, y| { let v = ((x + y) * 2) as u8; [v, v, v] });
        assert_eq!(seed(&g, 64, 64).unwrap(), "#4285f4");
        // Nothing opaque: no colour.
        assert_eq!(seed(&[0, 0, 0, 0], 1, 1), None);
        // The same picture, the same answer.
        assert_eq!(seed(&p, 200, 100), seed(&p, 200, 100));
    }

    #[test]
    fn cam16_hue_matches_material_for_primaries() {
        let v = view();
        // Material's Hct: red 27.4°, green 142.1°, blue 282.8° (chroma 113, 108, 87).
        let (h, c) = hue_chroma([255, 0, 0], &v);
        assert!((h - 27.4).abs() < 0.5 && (c - 113.4).abs() < 1.5, "red {h} {c}");
        let (h, c) = hue_chroma([0, 255, 0], &v);
        assert!((h - 142.1).abs() < 0.5 && (c - 108.4).abs() < 1.5, "green {h} {c}");
        let (h, c) = hue_chroma([0, 0, 255], &v);
        assert!((h - 282.8).abs() < 0.5 && (c - 87.2).abs() < 1.5, "blue {h} {c}");
    }
}
