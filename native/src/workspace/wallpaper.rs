//! What lies behind the chrome (mine's #backdrop / #wallpaper, ui/theme.js showWallpaper, src/app.rs's wallpaper
//! handlers): the background colour, glass's soft glow (mine's three radial gradients, drawn once into a small
//! picture), the background picture (cover / contain / tile / center, blurred and darkened per [theme]). Shown only
//! when something can show through: glass, a picture, or see-through terminals. The picture is decoded, scaled and
//! blurred once per change on a background thread; painting it costs one textured quad (a few for tile), never a
//! terminal redraw.
//!
//! Also here: making a file the background picture (picked, Windows' desktop picture, a random one), clearing it,
//! and taking its colour (wallpaper_seed.rs). Test runs take NOOK_SMOKE_WALLPAPER / NOOK_SMOKE_DESKTOP_WALLPAPER /
//! NOOK_SMOKE_RANDOM_WALLPAPER instead of the picker, the user's desktop and the network (mine's smokes).

use super::*;
use gpui::{AnyElement, RenderImage, fill, size};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// A random picture on its way (mine's RANDOM_DL).
const RANDOM_DL: &str = "wallpaper.dl";
/// The longest side kept: sharp (a 4K or 5K picture would hold 30-60 MB), and before a blur (it hides the detail).
const SHARP_MAX: u32 = 2560;
const BLUR_MAX: u32 = 960;

/// Which picture is loaded: the file as it is on disk (a new picture under the same name differs), its blur, and
/// with a blur the fit (the blur is sized for how big the picture shows).
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Key {
    path: PathBuf,
    len: u64,
    modified: Option<SystemTime>,
    blur: u32,
    fit: String,
}

/// A decoded picture: BGRA for gpui, its own size (what "center" and "tile" draw it at), and for a small picture a
/// bigger tile made of it (so "tile" does not take thousands of quads).
pub(super) struct Picture {
    key: Key,
    image: Arc<RenderImage>,
    size: (f32, f32),
    tile: Option<(Arc<RenderImage>, (f32, f32))>,
    /// Its colour, taken from its own pixels before any scaling or blur (the 배경 그림에서 button needs no decode).
    seed: Option<String>,
}

/// A picture ready to show (from a background thread), and its colour when asked for.
struct Prepared {
    image: Arc<RenderImage>,
    size: (f32, f32),
    tile: Option<(Arc<RenderImage>, (f32, f32))>,
    seed: Option<String>,
    /// What it was prepared for (a blur or fit changed meanwhile: not shown as it is).
    how: Showing,
}

#[derive(Default)]
pub(super) struct Backdrop {
    picture: Option<Picture>,
    loading: Option<Key>,
    /// The load running now (one at a time: a blur dragged across 20 steps is not 20 decodes at once).
    in_flight: Option<Key>,
    /// The window's last size seen (minimized, it reads 0×0: a blur would be worked out for no window).
    last_view: std::cell::Cell<(f32, f32)>,
    /// Pictures replaced: given back to gpui's atlas at the next frame (that needs the window).
    dropped: Vec<Arc<RenderImage>>,
    /// Glass's glow for (bg, accent, tertiary).
    glow: Option<((u32, u32, u32), Arc<RenderImage>)>,
    /// Where a random picture came from (its page; mine's 출처), "" otherwise.
    pub source: String,
    pub fetching: bool,
    /// The generation of a picture being checked and put in (use_wallpaper), if one is.
    installing: Option<u64>,
    /// Moves on with each picture put in or cleared: a random one, a picture being checked or a colour being taken
    /// that started before is dropped (mine's wallpaper_gen).
    generation: u64,
    /// How long the last picture took to load (decode, scale, blur), for smokes.
    pub load_ms: f64,
    /// Pictures put in so far (smokes count them).
    pub installed: u64,
    /// The colour was asked of a picture still loading: taken once it has (the generation and colour revision
    /// it was asked at).
    colour_wanted: Option<(u64, u64)>,
}

/// How the picture is shown: (fit, the window's size) at the time it is prepared.
#[derive(Clone)]
struct Showing {
    blur: u32,
    fit: String,
    window: (f32, f32),
}

/// Makes `rgba` (the picture at its own size) ready to show: at most SHARP_MAX (BLUR_MAX with a blur) on its longest
/// side, blurred by `blur` px as it shows in the window for its fit, a bigger tile for a small picture, BGRA; and its
/// colour from the same pixels.
fn prepare(mut rgba: image::RgbaImage, how: &Showing) -> Prepared {
    let size = (rgba.width() as f32, rgba.height() as f32);
    // Its colour from the picture as it is (a 128 px sample: a few ms beside the decode).
    let seed = crate::wallpaper_seed::seed(rgba.as_raw(), rgba.width(), rgba.height());
    // Premultiplied through scaling and blurring: a clear pixel's hidden colour must not bleed into its neighbours.
    let clear = rgba.pixels().any(|p| p.0[3] < 255);
    if clear {
        premultiply(&mut rgba);
    }
    let max = if how.blur > 0 { BLUR_MAX } else { SHARP_MAX };
    let long = rgba.width().max(rgba.height());
    let mut img = if long > max {
        let k = max as f64 / long as f64;
        let (w, h) = (((rgba.width() as f64 * k).round() as u32).max(1), ((rgba.height() as f64 * k).round() as u32).max(1));
        image::imageops::resize(&rgba, w, h, image::imageops::FilterType::Triangle)
    } else {
        rgba
    };
    if how.blur > 0 {
        // mine blurs by `blur` CSS px on screen: as many of this picture's pixels as cover that many on screen.
        let (vw, vh) = how.window;
        let k = match how.fit.as_str() {
            "contain" => (vw / size.0).min(vh / size.1),
            "center" | "tile" => 1.,
            _ => (vw / size.0).max(vh / size.1),
        };
        let sigma = how.blur as f32 * img.width() as f32 / (size.0 * k).max(1.);
        box_blur(&mut img, sigma);
    }
    if clear {
        unpremultiply(&mut img);
    }
    // A small picture repeats into a tile at least 512 px each way.
    let tile = (size.0 < 256. || size.1 < 256.).then(|| {
        let (nx, ny) = ((512. / size.0).ceil().max(1.) as u32, (512. / size.1).ceil().max(1.) as u32);
        let (w, h) = (img.width(), img.height());
        let mut big = image::RgbaImage::new(w * nx, h * ny);
        for ty in 0..ny {
            for tx in 0..nx {
                image::imageops::replace(&mut big, &img, (tx * w) as i64, (ty * h) as i64);
            }
        }
        (bgra(big), (size.0 * nx as f32, size.1 * ny as f32))
    });
    Prepared { image: bgra(img), size, tile, seed, how: how.clone() }
}

fn premultiply(img: &mut image::RgbaImage) {
    for px in img.pixels_mut() {
        let a = px.0[3] as u32;
        for v in px.0.iter_mut().take(3) {
            *v = ((*v as u32 * a + 127) / 255) as u8;
        }
    }
}

fn unpremultiply(img: &mut image::RgbaImage) {
    for px in img.pixels_mut() {
        let a = px.0[3] as u32;
        for v in px.0.iter_mut().take(3) {
            if let Some(x) = (*v as u32 * 255 + a / 2).checked_div(a) {
                *v = x.min(255) as u8;
            }
        }
    }
}

/// RGBA → gpui's BGRA image.
fn bgra(mut img: image::RgbaImage) -> Arc<RenderImage> {
    for px in img.pixels_mut() {
        px.0.swap(0, 2);
    }
    Arc::new(RenderImage::new(vec![image::Frame::new(img)]))
}

/// A picture file as RGBA, oriented, within mine's limits (nook::wallpaper: 10 MB, 5120×2880), read no further than
/// the limit; decoded through to its last pixel (a file whose header is fine but whose data is not fails here).
fn read_rgba(path: &Path) -> Result<image::RgbaImage, String> {
    decode_bytes(&read_bytes(path)?)
}

/// A picture file's bytes, read no further than mine's 10 MB.
fn read_bytes(path: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let too_big = || "그림이 너무 큽니다".to_string();
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    if file.metadata().map_err(|e| e.to_string())?.len() > nook::wallpaper::MAX_BYTES {
        return Err(too_big());
    }
    let mut bytes = Vec::new();
    file.take(nook::wallpaper::MAX_BYTES + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > nook::wallpaper::MAX_BYTES {
        return Err(too_big());
    }
    Ok(bytes)
}

/// Decodes a picture's bytes through to the last pixel (oriented, within 5120×2880).
fn decode_bytes(bytes: &[u8]) -> Result<image::RgbaImage, String> {
    let too_big = || "그림이 너무 큽니다".to_string();
    if let Some((w, h)) = nook::wallpaper::dims(bytes)
        && w as u64 * h as u64 > nook::wallpaper::MAX_PIXELS
    {
        return Err(too_big());
    }
    use image::ImageDecoder;
    let mut decoder = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().map_err(|e| e.to_string())?.into_decoder().map_err(|e| e.to_string())?;
    let (w, h) = decoder.dimensions();
    if w as u64 * h as u64 > nook::wallpaper::MAX_PIXELS {
        return Err(too_big());
    }
    let orientation = decoder.orientation().map_err(|e| e.to_string())?;
    let mut img = image::DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    img.apply_orientation(orientation);
    Ok(img.into_rgba8())
}

/// Three box blurs ≈ a Gaussian of `sigma` (pixels), in place.
fn box_blur(img: &mut image::RgbaImage, sigma: f32) {
    if sigma < 0.5 {
        return;
    }
    // Box sizes for three passes (Kovesi's boxes for a Gaussian).
    let n = 3.;
    let wi = ((12. * sigma * sigma / n) + 1.).sqrt().floor() as i32;
    let wl = if wi % 2 == 0 { wi - 1 } else { wi };
    let wu = wl + 2;
    let m = ((12. * sigma * sigma - n * (wl * wl) as f32 - 4. * n * wl as f32 - 3. * n) / (-4. * wl as f32 - 4.)).round() as i32;
    let (w, h) = (img.width() as usize, img.height() as usize);
    // (Pixels with clear parts come premultiplied: prepare.)
    let mut buf = img.as_raw().clone();
    let mut tmp = vec![0u8; buf.len()];
    for pass in 0..3 {
        let r = (if pass < m { wl } else { wu } - 1) / 2;
        if r <= 0 {
            continue;
        }
        blur_line(&buf, &mut tmp, w, h, r as usize, true);
        blur_line(&tmp, &mut buf, w, h, r as usize, false);
    }
    img.copy_from_slice(&buf);
}

/// One running-sum box pass of radius `r`, along rows (`rows`) or columns, edges clamped.
fn blur_line(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize, rows: bool) {
    let (lines, len) = if rows { (h, w) } else { (w, h) };
    let at = |line: usize, i: usize| if rows { (line * w + i) * 4 } else { (i * w + line) * 4 };
    let span = (2 * r + 1) as u32;
    for line in 0..lines {
        let mut acc = [0u32; 4];
        for k in 0..=2 * r {
            let i = k.saturating_sub(r).min(len - 1);
            let p = at(line, i);
            for c in 0..4 {
                acc[c] += src[p + c] as u32;
            }
        }
        for i in 0..len {
            let p = at(line, i);
            for c in 0..4 {
                dst[p + c] = (acc[c] / span) as u8;
            }
            let out = at(line, i.saturating_sub(r));
            let inn = at(line, (i + r + 1).min(len - 1));
            for c in 0..4 {
                acc[c] = acc[c] + src[inn + c] as u32 - src[out + c] as u32;
            }
        }
    }
}

/// mine's --glass-glow over the background: three soft ellipses (accent 38 % top left, tertiary 30 % bottom right,
/// accent 24 % bottom left), small (gpui has no radial gradient; the GPU scales it up smoothly).
fn glow(bg: u32, accent: u32, tertiary: u32) -> Arc<RenderImage> {
    let (w, h) = (128u32, 72u32);
    let ch = |v: u32, s: u32| ((v >> s) & 0xff) as f32;
    // (centre x, centre y, radius x, radius y, colour, strength); the first is on top.
    let layers = [(0.08, 0.04, 0.55, 0.55, accent, 0.38), (0.94, 0.98, 0.50, 0.50, tertiary, 0.30), (0.22, 0.96, 0.45, 0.45, accent, 0.24)];
    let mut img = image::RgbaImage::new(w, h);
    for (x, y, px) in img.enumerate_pixels_mut() {
        let (fx, fy) = ((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
        let mut c = [ch(bg, 16), ch(bg, 8), ch(bg, 0)];
        for &(cx, cy, rx, ry, color, strength) in layers.iter().rev() {
            // CSS: the colour at the centre fading to clear at 72 % of the radius.
            let d = (((fx - cx) / rx).powi(2) + ((fy - cy) / ry).powi(2)).sqrt();
            let a = strength * (1. - (d / 0.72).min(1.));
            for (k, s) in [16, 8, 0].into_iter().enumerate() {
                c[k] = ch(color, s) * a + c[k] * (1. - a);
            }
        }
        // BGRA, as gpui wants.
        *px = image::Rgba([c[2].round() as u8, c[1].round() as u8, c[0].round() as u8, 255]);
    }
    Arc::new(RenderImage::new(vec![image::Frame::new(img)]))
}

impl Workspace {
    /// The picture settings ask for (its file as it is now), or None.
    fn wanted_picture(&self) -> Option<Key> {
        let name = &self.config.theme.wallpaper;
        if name.is_empty() {
            return None;
        }
        let path = nook::paths::data_dir().join(name);
        let meta = std::fs::metadata(&path).ok()?;
        let blur = self.config.theme.wallpaper_blur.round().max(0.) as u32;
        let fit = if blur > 0 { self.config.theme.wallpaper_fit.clone() } else { String::new() };
        Some(Key { path, len: meta.len(), modified: meta.modified().ok(), blur, fit })
    }

    /// How a picture prepared now shows.
    fn showing(&self, window: &Window) -> Showing {
        let v = window.viewport_size();
        let (w, h) = (f32::from(v.width), f32::from(v.height));
        if w >= 1. && h >= 1. {
            self.backdrop.last_view.set((w, h));
        }
        let (w, h) = match self.backdrop.last_view.get() {
            (lw, lh) if lw >= 1. && lh >= 1. => (lw, lh),
            _ => (1280., 800.),
        };
        Showing { blur: self.config.theme.wallpaper_blur.round().max(0.) as u32, fit: self.config.theme.wallpaper_fit.clone(), window: (w, h) }
    }

    /// Shows `prepared` for `key` (the earlier picture goes back to the atlas at the next frame).
    fn show_picture(&mut self, key: Key, prepared: Prepared, cx: &mut Context<Self>) {
        let Prepared { image, size, tile, seed, .. } = prepared;
        if let Some(old) = self.backdrop.picture.replace(Picture { key, image, size, tile, seed }) {
            self.backdrop.dropped.push(old.image);
            self.backdrop.dropped.extend(old.tile.map(|t| t.0));
        }
        self.backdrop.loading = None;
        cx.notify();
    }

    /// Loads the picture settings name (once per new file or blur), or lets it go; also keeps glass's glow current.
    pub(super) fn sync_backdrop(&mut self, window: &Window, cx: &mut Context<Self>) {
        let p = c();
        let glow_key = (p.bg, p.accent, p.tertiary);
        if p.glass && self.backdrop.glow.as_ref().is_none_or(|g| g.0 != glow_key) {
            let old = self.backdrop.glow.replace((glow_key, glow(p.bg, p.accent, p.tertiary)));
            self.backdrop.dropped.extend(old.map(|g| g.1));
        } else if !p.glass && let Some(g) = self.backdrop.glow.take() {
            self.backdrop.dropped.push(g.1);
        }
        let want = self.wanted_picture();
        if want.as_ref() == self.backdrop.picture.as_ref().map(|p| &p.key) {
            self.backdrop.loading = None;
            // A colour asked of a load that is no longer needed: this picture is the one.
            self.answer_colour(window, cx);
            return;
        }
        let Some(key) = want else {
            if let Some(old) = self.backdrop.picture.take() {
                self.backdrop.dropped.push(old.image);
                self.backdrop.dropped.extend(old.tile.map(|t| t.0));
                cx.notify();
            }
            self.backdrop.loading = None;
            return;
        };
        if self.backdrop.loading.as_ref() == Some(&key) {
            return;
        }
        self.backdrop.loading = Some(key.clone());
        // A load is running: this one starts when it ends (only the latest asked for).
        if self.backdrop.in_flight.is_some() {
            return;
        }
        self.backdrop.in_flight = Some(key.clone());
        let how = self.showing(window);
        let task = cx.background_executor().spawn({
            let key = key.clone();
            async move {
                let t0 = std::time::Instant::now();
                let r = read_rgba(&key.path).map(|rgba| prepare(rgba, &how));
                (r, t0.elapsed().as_secs_f64() * 1000.)
            }
        });
        let handle = window.window_handle();
        cx.spawn(async move |ws: WeakEntity<Workspace>, cx: &mut AsyncApp| {
            let (r, ms) = task.await;
            let _ = handle.update(cx, |_, window, app| {
                ws.update(app, |ws, cx| {
                    ws.backdrop.in_flight = None;
                    // Another picture (or none) was asked for meanwhile: this one is not shown; the latest starts now.
                    if ws.backdrop.loading.as_ref() != Some(&key) {
                        if ws.backdrop.loading.take().is_some() {
                            ws.sync_backdrop(window, cx);
                        }
                        return;
                    }
                    ws.backdrop.loading = None;
                    match r {
                        Ok(prepared) => {
                            crate::log(&format!("wallpaper {} ({}x{}, blur {}) in {ms:.0} ms", key.path.display(), prepared.size.0, prepared.size.1, key.blur));
                            ws.backdrop.load_ms = ms;
                            ws.show_picture(key, prepared, cx);
                            // The colour asked for while it loaded: from these pixels, not another decode.
                            ws.answer_colour(window, cx);
                        }
                        Err(e) => {
                            crate::log(&format!("wallpaper {}: {e}", key.path.display()));
                            ws.backdrop.colour_wanted = None;
                        }
                    }
                    cx.notify();
                })
            });
        })
        .detach();
    }

    /// A background picture is showing.
    pub(super) fn has_picture(&self) -> bool {
        self.backdrop.picture.is_some()
    }

    /// Whether the backdrop shows (mine: glass, a picture, or see-through terminals).
    pub(super) fn backdrop_shown(&self) -> bool {
        let p = c();
        p.glass || self.backdrop.picture.is_some() || p.term_opacity < 1.
    }

    /// The backdrop as a layer under everything, or None (then the root's own background is enough).
    pub(super) fn render_backdrop(&mut self, window: &mut Window) -> Option<AnyElement> {
        for old in self.backdrop.dropped.drain(..) {
            let _ = window.drop_image(old);
        }
        if !self.backdrop_shown() {
            return None;
        }
        let p = c();
        let t = &self.config.theme;
        let picture = self.backdrop.picture.as_ref().map(|p| match (&p.tile, self.config.theme.wallpaper_fit.as_str()) {
            // A small picture tiles as its bigger tile (the same pattern, far fewer quads).
            (Some((tile, size)), "tile") => (Arc::clone(tile), *size),
            _ => (Arc::clone(&p.image), p.size),
        });
        let glow = if picture.is_none() { self.backdrop.glow.as_ref().map(|g| Arc::clone(&g.1)) } else { None };
        let (fit, dim, blurred) = (t.wallpaper_fit.clone(), t.wallpaper_dim / 100., t.wallpaper_blur > 0.);
        Some(
            canvas(
                |_, _, _| {},
                move |b, _, window, _| {
                    window.paint_quad(fill(b, hex(p.bg)));
                    if let Some(g) = glow {
                        let _ = window.paint_image(b, b, Default::default(), g, 0, false);
                    }
                    let Some((image, (iw, ih))) = picture else { return };
                    let (bw, bh) = (f32::from(b.size.width), f32::from(b.size.height));
                    // A blurred picture is drawn 4 % larger (its edges would show as a soft frame; mine).
                    let grow = if blurred { 1.04 } else { 1. };
                    let centre = b.center();
                    let around = |w: f32, h: f32, dx: f32, dy: f32| {
                        let (w, h) = (w * grow, h * grow);
                        let o = point(centre.x + px((dx - w / 2.) * 1.), centre.y + px(dy - h / 2.));
                        Bounds::new(o, size(px(w), px(h)))
                    };
                    match fit.as_str() {
                        "tile" => {
                            let (cols, rows) = ((bw / iw).ceil() as i32, (bh / ih).ceil() as i32);
                            // A tiny picture would take thousands of quads: then it is drawn as cover.
                            if cols * rows <= 1024 {
                                for r in 0..rows {
                                    for col in 0..cols {
                                        let (x, y) = (col as f32 * iw + iw / 2. - bw / 2., r as f32 * ih + ih / 2. - bh / 2.);
                                        let _ = window.paint_image(b, around(iw, ih, x * grow, y * grow), Default::default(), Arc::clone(&image), 0, false);
                                    }
                                }
                            } else {
                                let k = (bw / iw).max(bh / ih);
                                let _ = window.paint_image(b, around(iw * k, ih * k, 0., 0.), Default::default(), image, 0, false);
                            }
                        }
                        f => {
                            let k = match f {
                                "contain" => (bw / iw).min(bh / ih),
                                "center" => 1.,
                                _ => (bw / iw).max(bh / ih),
                            };
                            let _ = window.paint_image(b, around(iw * k, ih * k, 0., 0.), Default::default(), image, 0, false);
                        }
                    }
                    if dim > 0. {
                        window.paint_quad(fill(b, gpui::black().opacity(dim)));
                    }
                },
            )
            .absolute()
            .size_full()
            .into_any_element(),
        )
    }

    /// A picture being put in now belongs to an older choice (the file set another): dropped when it finishes.
    pub(super) fn backdrop_superseded(&mut self) {
        self.backdrop.generation += 1;
        // Nothing is being put in any more (a colour asked of the picture is taken from the one shown), and where an
        // old random picture came from no longer applies.
        self.backdrop.installing = None;
        self.backdrop.source.clear();
    }

    /// Writes `theme` into settings.toml and applies it (mine's save_theme); false if refused. Only the keys it
    /// changes (and sliders still waiting) are written, laid over the file as it is now: a key edited in the file
    /// meanwhile keeps its edit.
    pub fn save_theme(&mut self, mut theme: nook::config::Theme, window: &Window, cx: &mut Context<Self>) -> bool {
        let mut warnings = Vec::new();
        nook::config::validate_theme(&mut theme, &mut warnings);
        let round = |x: f32| ((x as f64 * 100.).round() / 100.) as f32;
        theme.chrome_opacity = round(theme.chrome_opacity);
        theme.terminal_opacity = round(theme.terminal_opacity);
        let as_map = |t: &nook::config::Theme| serde_json::to_value(t).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default();
        let (new, old) = (as_map(&theme), as_map(&self.config.theme));
        let mut values = serde_json::Map::new();
        for (k, v) in &new {
            if old.get(k) != Some(v) || self.pending_keys.contains(k.as_str()) {
                let v = match (k.as_str(), v.as_f64()) {
                    ("wallpaper_dim" | "wallpaper_blur", Some(x)) => serde_json::Value::from(x.round() as i64),
                    (_, Some(x)) if !v.is_i64() && !v.is_u64() => serde_json::Value::from((x * 100.).round() / 100.),
                    _ => v.clone(),
                };
                values.insert(k.clone(), v);
            }
        }
        // The file changed since it was last applied (an edit elsewhere the watcher has not read yet): this write keeps
        // that edit, and the watcher must still read it, so this write is not marked as seen.
        let edited_elsewhere = super::settings::settings_stamp() != self.settings_seen;
        let saved = if values.is_empty() { Ok(()) } else { nook::config::patch_section(&nook::config::path(), "theme", &values) };
        if saved.is_ok() && !values.is_empty() && !edited_elsewhere {
            // Applied here already: the watcher's echo of this write is not applied again.
            self.settings_seen = super::settings::settings_stamp();
            self.theme_on_disk = theme.clone();
        }
        match saved {
            Ok(()) => {
                if theme.color != self.config.theme.color || theme.wallpaper_seed != self.config.theme.wallpaper_seed {
                    self.colour_rev += 1;
                }
                self.config.theme = theme;
                self.apply_theme(window, cx);
                cx.notify();
                true
            }
            Err(e) => {
                self.notice(e, cx);
                false
            }
        }
    }

    /// Makes `src` the background picture (mine's use_wallpaper): on a background thread it is decoded through
    /// (a file that only looks like a picture is refused before anything changes), made ready to show (and its
    /// colour taken when the theme follows the picture) and copied aside; then settings.toml takes the new name and
    /// only then the earlier picture is replaced. `source`: where a random picture came from.
    pub fn use_wallpaper(&mut self, src: &Path, source: &str, window: &Window, cx: &mut Context<Self>) {
        self.use_wallpaper_from(src, source, false, window, cx);
    }

    /// `use_wallpaper`; `remove`: the file is a download of ours, deleted once read (kept or refused). Each request
    /// takes the next generation: one started before it (or a clear, a reset) is dropped whenever it finishes.
    fn use_wallpaper_from(&mut self, src: &Path, source: &str, remove: bool, window: &Window, cx: &mut Context<Self>) {
        let (src, source, data) = (src.to_path_buf(), source.to_string(), nook::paths::data_dir());
        self.backdrop.generation += 1;
        let generation = self.backdrop.generation;
        self.backdrop.installing = Some(generation);
        let how = self.showing(window);
        // Staged into a file of this request's own: requests side by side never share one.
        let own = format!("wallpaper.{generation}.tmp");
        let task = cx.background_executor().spawn({
            let own = own.clone();
            async move {
                let t0 = std::time::Instant::now();
                // Read once: the bytes decoded are the bytes kept.
                let r = read_bytes(&src).and_then(|bytes| {
                    let prepared = prepare(decode_bytes(&bytes)?, &how);
                    let name = nook::wallpaper::stage_bytes_as(&bytes, &data, &own)?;
                    Ok((name, prepared))
                });
                if remove {
                    let _ = std::fs::remove_file(&src);
                }
                let (name, prepared) = r?;
                Ok::<_, String>((name, prepared, t0.elapsed().as_secs_f64() * 1000.))
            }
        });
        let handle = window.window_handle();
        cx.spawn(async move |ws: WeakEntity<Workspace>, cx: &mut AsyncApp| {
            let r = task.await;
            let _ = handle.update(cx, |_, window, app| {
                ws.update(app, |ws, cx| {
                    // A newer picture was asked for, or the picture cleared, meanwhile: that stays.
                    if ws.backdrop.generation != generation {
                        let _ = std::fs::remove_file(nook::paths::data_dir().join(&own));
                        return;
                    }
                    ws.backdrop.installing = None;
                    match r {
                        Ok((name, prepared, ms)) => ws.commit_wallpaper(name, &own, prepared, ms, &source, window, cx),
                        Err(e) => {
                            ws.backdrop.colour_wanted = None;
                            ws.notice(e, cx);
                        }
                    }
                })
            });
        })
        .detach();
    }

    /// The checked picture goes in: settings first, then its staged file; its prepared image shown at once (no
    /// second decode) unless the blur or fit changed meanwhile; its colour made the theme's when the theme follows
    /// the picture or the colour was asked for while it was on its way.
    #[allow(clippy::too_many_arguments)]
    fn commit_wallpaper(&mut self, name: &str, own: &str, prepared: Prepared, ms: f64, source: &str, window: &Window, cx: &mut Context<Self>) {
        let data = nook::paths::data_dir();
        let old = self.config.theme.clone();
        let mut t = old.clone();
        t.wallpaper = name.to_string();
        if !self.save_theme(t, window, cx) {
            let _ = std::fs::remove_file(data.join(own));
            return;
        }
        if let Err(e) = nook::wallpaper::install_from(own, name, &data) {
            let _ = std::fs::remove_file(data.join(own));
            self.notice(e, cx);
            self.save_theme(old, window, cx);
            return;
        }
        self.backdrop.installed += 1;
        self.backdrop.source = source.to_string();
        self.backdrop.load_ms = ms;
        let seed = prepared.seed.clone();
        let now = self.showing(window);
        if prepared.how.blur == now.blur && (now.blur == 0 || prepared.how.fit == now.fit) {
            if let Some(key) = self.wanted_picture() {
                self.show_picture(key, prepared, cx);
            }
        } else {
            self.sync_backdrop(window, cx);
        }
        let asked = self.backdrop.colour_wanted.take().is_some_and(|(_, rev)| rev == self.colour_rev);
        if let Some(hex) = seed.filter(|_| asked || self.config.theme.color == "wallpaper") {
            let mut t = self.config.theme.clone();
            t.color = "wallpaper".into();
            t.wallpaper_seed = hex;
            self.save_theme(t, window, cx);
        }
    }

    /// A picture file chosen by the user (a test run: NOOK_SMOKE_WALLPAPER), on a thread of its own (the dialog runs
    /// its own message loop).
    pub fn pick_wallpaper(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if crate::smoke::name().is_some() {
            if let Some(src) = nook::paths::env("NOOK_SMOKE_WALLPAPER").map(PathBuf::from) {
                self.use_wallpaper(&src, "", window, cx);
            }
            return;
        }
        let owner = crate::hwnd_of(window).map_or(0, |h| h as isize);
        // One Windows dialog at a time.
        if std::mem::replace(&mut self.picking, true) {
            return;
        }
        let (tx, rx) = futures::channel::oneshot::channel();
        std::thread::spawn(move || {
            let _ = tx.send(nook::dialog::pick_image_on_own_thread(owner, "배경 그림"));
        });
        cx.spawn_in(window, async move |ws: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
            let r = rx.await;
            let _ = cx.update(|window, app| {
                ws.update(app, |ws, cx| {
                    ws.picking = false;
                    if let Ok(Some(src)) = r {
                        ws.use_wallpaper(&src, "", window, cx);
                    }
                })
            });
        })
        .detach();
    }

    /// Windows' desktop picture (a test run: NOOK_SMOKE_DESKTOP_WALLPAPER).
    pub fn desktop_wallpaper(&mut self, window: &Window, cx: &mut Context<Self>) {
        let src = if crate::smoke::name().is_some() { nook::paths::env("NOOK_SMOKE_DESKTOP_WALLPAPER").map(PathBuf::from) } else { nook::wallpaper::desktop() };
        match src {
            Some(src) => self.use_wallpaper(&src, "", window, cx),
            None => self.notice("Windows 바탕화면 그림을 찾지 못했습니다", cx),
        }
    }

    /// A random picture from the web (a test run copies NOOK_SMOKE_RANDOM_WALLPAPER instead), in the background.
    pub fn random_wallpaper(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if crate::COMPANY || self.backdrop.fetching {
            return;
        }
        self.backdrop.fetching = true;
        cx.notify();
        // A picture put in or cleared after this press wins over the download.
        self.backdrop.generation += 1;
        let generation = self.backdrop.generation;
        // A file of its own (a second press while this one is still being checked must not take it away).
        let dest = nook::paths::data_dir().join(format!("{RANDOM_DL}.{generation}"));
        let smoke = crate::smoke::name().is_some().then(|| nook::paths::env("NOOK_SMOKE_RANDOM_WALLPAPER").map(PathBuf::from));
        let task = cx.background_executor().spawn({
            let dest = dest.clone();
            async move {
                match smoke {
                    Some(Some(src)) => std::fs::copy(&src, &dest).map(|_| nook::wallpaper::random::source_page(1)).map_err(|e| e.to_string()),
                    Some(None) => Err("smoke: NOOK_SMOKE_RANDOM_WALLPAPER가 없음".to_string()),
                    None => std::fs::create_dir_all(nook::paths::data_dir()).map_err(|e| e.to_string()).and_then(|_| nook::wallpaper::random::fetch(&dest)),
                }
            }
        });
        cx.spawn_in(window, async move |ws: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
            let got = task.await;
            let _ = cx.update(|window, app| {
                ws.update(app, |ws, cx| {
                    ws.backdrop.fetching = false;
                    match got {
                        // The user put in or cleared a picture meanwhile: theirs stays, a late failure is not news.
                        _ if generation != ws.backdrop.generation => {
                            let _ = std::fs::remove_file(&dest);
                        }
                        // The download is deleted once it has been read.
                        Ok(source) => ws.use_wallpaper_from(&dest, &source, true, window, cx),
                        Err(e) => {
                            let _ = std::fs::remove_file(&dest);
                            ws.notice(format!("랜덤 그림을 받지 못했습니다: {e}"), cx);
                        }
                    }
                    cx.notify();
                })
            });
        })
        .detach();
    }

    /// No background picture (a random one on its way is dropped too).
    pub fn clear_wallpaper(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.backdrop.generation += 1;
        self.backdrop.installing = None;
        self.backdrop.colour_wanted = None;
        let mut t = self.config.theme.clone();
        t.wallpaper.clear();
        if self.save_theme(t, window, cx) {
            nook::wallpaper::clear(&nook::paths::data_dir());
            self.backdrop.source.clear();
        }
    }

    /// Makes the background picture's colour the theme (mine's extractFromWallpaper): the colour taken from its own
    /// pixels when it was loaded (no decode now); for a picture still on its way, once it arrives; only a picture
    /// never loaded is decoded for it, in the background. Dropped if another picture or colour came meanwhile.
    pub fn colour_from_wallpaper(&mut self, window: &Window, cx: &mut Context<Self>) {
        let name = self.config.theme.wallpaper.clone();
        if name.is_empty() && self.backdrop.installing.is_none() {
            return;
        }
        let (generation, rev) = (self.backdrop.generation, self.colour_rev);
        let want = self.wanted_picture();
        // A picture being put in, or the wanted one still loading: answered from its pixels when it arrives.
        if self.backdrop.installing.is_some() || (want.is_some() && self.backdrop.loading == want) {
            self.backdrop.colour_wanted = Some((generation, rev));
            return;
        }
        if let Some(p) = self.backdrop.picture.as_ref().filter(|p| Some(&p.key) == want.as_ref()) {
            match p.seed.clone() {
                Some(hex) => self.set_picture_colour(hex, window, cx),
                None => self.notice("배경 그림에서 색을 못 뽑음: 그림에 색이 없음", cx),
            }
            return;
        }
        let path = nook::paths::data_dir().join(&name);
        let task = cx.background_executor().spawn(async move {
            read_rgba(&path).and_then(|i| crate::wallpaper_seed::seed(i.as_raw(), i.width(), i.height()).ok_or_else(|| "그림에 색이 없음".to_string()))
        });
        let window_handle = window.window_handle();
        cx.spawn(async move |ws: WeakEntity<Workspace>, cx: &mut AsyncApp| {
            let r = task.await;
            let _ = window_handle.update(cx, |_, window, app| {
                ws.update(app, |ws, cx| {
                    // Another picture came, or another colour was chosen, meanwhile: that stays.
                    if ws.backdrop.generation != generation || ws.colour_rev != rev || ws.config.theme.wallpaper != name {
                        return;
                    }
                    match r {
                        Ok(hex) => ws.set_picture_colour(hex, window, cx),
                        Err(e) => ws.notice(format!("배경 그림에서 색을 못 뽑음: {e}"), cx),
                    }
                })
            });
        })
        .detach();
    }

    /// A colour asked of a picture that has now arrived (or turned out to be the one shown): its own.
    fn answer_colour(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some((generation, rev)) = self.backdrop.colour_wanted else { return };
        if generation != self.backdrop.generation || rev != self.colour_rev {
            self.backdrop.colour_wanted = None;
            return;
        }
        let want = self.wanted_picture();
        let Some(p) = self.backdrop.picture.as_ref().filter(|p| Some(&p.key) == want.as_ref()) else { return };
        self.backdrop.colour_wanted = None;
        match p.seed.clone() {
            Some(hex) => self.set_picture_colour(hex, window, cx),
            None => self.notice("배경 그림에서 색을 못 뽑음: 그림에 색이 없음", cx),
        }
    }

    fn set_picture_colour(&mut self, hex: String, window: &Window, cx: &mut Context<Self>) {
        crate::log(&format!("wallpaper colour {hex}"));
        let mut t = self.config.theme.clone();
        t.color = "wallpaper".into();
        t.wallpaper_seed = hex;
        self.save_theme(t, window, cx);
    }

    /// [theme] in force.
    pub fn theme_settings(&self) -> &nook::config::Theme {
        &self.config.theme
    }

    /// (the picture's name in settings, loaded, its size, last load ms, fetching, source). For smokes.
    /// Pictures put in so far. For smokes.
    pub fn wallpapers_installed(&self) -> u64 {
        self.backdrop.installed
    }

    pub fn wallpaper_state(&self) -> (String, bool, (f32, f32), f64, bool, String) {
        let b = &self.backdrop;
        let loaded = b.picture.as_ref().is_some_and(|p| self.wanted_picture().as_ref() == Some(&p.key)) && b.loading.is_none();
        (self.config.theme.wallpaper.clone(), loaded, b.picture.as_ref().map_or((0., 0.), |p| p.size), b.load_ms, b.fetching, b.source.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blur_spreads_a_dot_and_keeps_the_total_about() {
        let mut img = image::RgbaImage::from_pixel(41, 41, image::Rgba([0, 0, 0, 255]));
        img.put_pixel(20, 20, image::Rgba([255, 255, 255, 255]));
        box_blur(&mut img, 3.);
        let centre = img.get_pixel(20, 20)[0];
        let near = img.get_pixel(23, 20)[0];
        assert!(centre < 255 && centre > 0, "centre {centre}");
        assert!(near > 0, "spread {near}");
        assert_eq!(img.get_pixel(20, 20)[3], 255, "opaque stays opaque");
    }

    #[test]
    fn clear_pixels_do_not_tint_a_blur_and_small_pictures_get_a_tile() {
        // Left half opaque red, right half clear blue: the blurred edge stays red, never purple.
        let img = image::RgbaImage::from_fn(64, 8, |x, _| if x < 32 { image::Rgba([255, 0, 0, 255]) } else { image::Rgba([0, 0, 255, 0]) });
        let mut b = img.clone();
        premultiply(&mut b);
        box_blur(&mut b, 4.);
        unpremultiply(&mut b);
        let edge = b.get_pixel(33, 4);
        assert!(edge[3] > 0 && edge[2] < 10 && edge[0] > 200, "{edge:?}");
        // A 16 px picture: shown at its size, and a tile of at least 512 px for "tile".
        let p = prepare(image::RgbaImage::from_pixel(16, 16, image::Rgba([1, 2, 3, 255])), &Showing { blur: 0, fit: "tile".into(), window: (1100., 700.) });
        assert_eq!(p.size, (16., 16.));
        let (_, size) = p.tile.expect("a tile");
        assert!(size.0 >= 512. && size.1 >= 512., "{size:?}");
        // A blur of 12 on a 32 px picture shown at its size ("center") really blurs.
        let checker = image::RgbaImage::from_fn(32, 32, |x, y| if (x + y) % 2 == 0 { image::Rgba([255, 255, 255, 255]) } else { image::Rgba([0, 0, 0, 255]) });
        let p = prepare(checker, &Showing { blur: 12, fit: "center".into(), window: (1100., 700.) });
        let px = &p.image.as_bytes(0).unwrap()[..4];
        assert!((100..160).contains(&px[0]), "{px:?}");
    }

    #[test]
    fn the_glow_is_the_background_far_from_its_ellipses() {
        let g = glow(0x101418, 0x9fcafc, 0xd6bee4);
        let bytes = g.as_bytes(0).unwrap();
        let px = |x: usize, y: usize| &bytes[(y * 128 + x) * 4..(y * 128 + x) * 4 + 4];
        // Top left: accent mixed in (BGRA); the middle of the right edge: plain background.
        let tl = px(0, 0);
        assert!(tl[0] > 0x18 && tl[2] > 0x10, "{tl:?}");
        let mid = px(127, 20);
        assert_eq!((mid[2], mid[1], mid[0]), (0x10, 0x14, 0x18));
    }
}
