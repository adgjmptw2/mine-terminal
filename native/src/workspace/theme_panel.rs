//! The quick theme panel (Ctrl+Shift+,; mine's ui/theme-panel.js): mode, colour (three families of colour themes, a
//! colour of one's own through Windows' colour dialog, the background picture's), the terminal's tone, material,
//! opacities, the background picture (pick, random, desktop, clear; darkness, blur, fit) and the agents' pictures.
//! Every change shows at once; saving to settings.toml waits a moment while a slider moves (and a reload meanwhile
//! keeps the slider's value).

use super::*;
use gpui::{AnyElement, ScrollHandle, deferred};
use std::time::Duration;
use nook::config::Theme;

/// (key, low, high, step, unit) of each slider; unit "ratio" shows 0-1 as %.
const SLIDERS: [(&str, f32, f32, f32, &str); 4] =
    [("chrome_opacity", 0.25, 1., 0.01, "ratio"), ("terminal_opacity", 0.5, 1., 0.01, "ratio"), ("wallpaper_dim", 0., 100., 5., "%"), ("wallpaper_blur", 0., 20., 1., "px")];

#[derive(Default)]
pub(super) struct ThemePanel {
    scroll: ScrollHandle,
}

/// Where each slider's track was drawn (the panel or the settings window's 모양), and the one being dragged.
#[derive(Default)]
pub(super) struct Sliders {
    tracks: Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>>,
    pub(super) drag: Option<&'static str>,
}

fn slider_value(t: &Theme, key: &str) -> f32 {
    match key {
        "chrome_opacity" => t.chrome_opacity,
        "terminal_opacity" => t.terminal_opacity,
        "wallpaper_dim" => t.wallpaper_dim,
        _ => t.wallpaper_blur,
    }
}

fn set_slider(t: &mut Theme, key: &str, v: f32) {
    match key {
        "chrome_opacity" => t.chrome_opacity = v,
        "terminal_opacity" => t.terminal_opacity = v,
        "wallpaper_dim" => t.wallpaper_dim = v,
        _ => t.wallpaper_blur = v,
    }
}

fn seg_value<'a>(t: &'a Theme, key: &str) -> &'a str {
    match key {
        "mode" => &t.mode,
        "term_tone" => &t.term_tone,
        "material" => &t.material,
        "wallpaper_fit" => &t.wallpaper_fit,
        _ => &t.icons,
    }
}

fn set_seg(t: &mut Theme, key: &str, v: &str) {
    let v = v.to_string();
    match key {
        "mode" => t.mode = v,
        "term_tone" => t.term_tone = v,
        "material" => t.material = v,
        "wallpaper_fit" => t.wallpaper_fit = v,
        _ => t.icons = v,
    }
}

fn shown(v: f32, unit: &str) -> String {
    if unit == "ratio" { format!("{}%", (v * 100.).round() as i32) } else { format!("{}{unit}", v.round() as i32) }
}

impl Workspace {
    /// Ctrl+Shift+,: the panel, or closes it.
    pub fn toggle_theme_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.theme_panel.is_some() {
            return self.theme_panel_close(true, window, cx);
        }
        self.menu = None;
        self.close_palette(false, window, cx);
        self.theme_panel = Some(ThemePanel::default());
        cx.notify();
    }

    /// Closes the panel (a slider save still waiting goes now).
    pub(super) fn theme_panel_close(&mut self, refocus: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.theme_panel.take().is_none() {
            return;
        }
        self.sliders.drag = None;
        self.flush_theme(window, cx);
        cx.notify();
        if refocus {
            self.focus_active(window, cx);
        }
    }

    /// Changes [theme] and shows it at once; saved now, or (a slider moving) after 250 ms without a change.
    pub fn theme_set(&mut self, change: impl FnOnce(&mut Theme), now: bool, window: &mut Window, cx: &mut Context<Self>) {
        let mut t = self.config.theme.clone();
        change(&mut t);
        let mut warnings = Vec::new();
        nook::config::validate_theme(&mut t, &mut warnings);
        if now {
            // Sliders still waiting go with it; forgotten only once it is saved.
            if self.save_theme(t, window, cx) {
                self.pending_keys.clear();
            }
            return;
        }
        // Which sliders moved: only those are kept over a reload and laid over the file's [theme] when saved.
        for key in SLIDERS.iter().map(|s| s.0) {
            if slider_value(&t, key) != slider_value(&self.config.theme, key) {
                self.pending_keys.insert(key);
            }
        }
        self.config.theme = t;
        self.apply_theme(window, cx);
        self.theme_save_n += 1;
        let n = self.theme_save_n;
        cx.spawn_in(window, async move |ws: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
            cx.background_executor().timer(Duration::from_millis(250)).await;
            let _ = cx.update(|window, app| {
                ws.update(app, |ws, cx| {
                    if ws.theme_save_n == n {
                        ws.flush_theme(window, cx);
                    }
                })
            });
        })
        .detach();
        cx.notify();
    }

    /// A slider's change still waiting: saved now (before a picture change, or when the panel closes).
    pub(super) fn flush_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending_keys.is_empty() {
            return;
        }
        // Only the sliders that moved, written into the file as it is now (an edit made meanwhile stays), then read
        // back; refused (the file is being edited): they stay waiting for the next save.
        let mut values = serde_json::Map::new();
        for key in &self.pending_keys {
            let v = slider_value(&self.config.theme, key);
            let v = if matches!(*key, "wallpaper_dim" | "wallpaper_blur") { serde_json::Value::from(v.round() as i64) } else { serde_json::Value::from(((v as f64) * 100.).round() / 100.) };
            values.insert(key.to_string(), v);
        }
        match nook::config::patch_section(&nook::config::path(), "theme", &values) {
            Ok(()) => {
                self.pending_keys.clear();
                self.reload(window, cx);
            }
            // Not saved: the sliders go back to what the file had (said once), rather than showing a value that is
            // not kept and laying it over the file later. Not read again now (the file may be half-written).
            Err(e) => {
                self.notice(e, cx);
                let mut t = self.config.theme.clone();
                for key in std::mem::take(&mut self.pending_keys) {
                    set_slider(&mut t, key, slider_value(&self.theme_on_disk, key));
                }
                self.theme_save_n += 1;
                self.config.theme = t;
                self.apply_theme(window, cx);
                cx.notify();
            }
        }
    }

    /// A reload's [theme] with the sliders still waiting to be saved laid over it (mine's keepPendingTheme).
    pub(super) fn keep_pending_theme(&self, mut t: Theme) -> Theme {
        for key in &self.pending_keys {
            set_slider(&mut t, key, slider_value(&self.config.theme, key));
        }
        t
    }

    /// A slider pressed or dragged to `x`: its value there, stepped.
    fn slider_to(&mut self, key: &'static str, x: Pixels, window: &mut Window, cx: &mut Context<Self>) {
        let Some(b) = self.sliders.tracks.borrow().get(key).copied() else { return };
        let Some(&(_, lo, hi, step, _)) = SLIDERS.iter().find(|s| s.0 == key) else { return };
        let f = ((f32::from(x) - f32::from(b.origin.x)) / f32::from(b.size.width)).clamp(0., 1.);
        let v = ((lo + f * (hi - lo)) / step).round() * step;
        let v = (v * 100.).round() / 100.;
        if (slider_value(&self.config.theme, key) - v).abs() < f32::EPSILON {
            return;
        }
        self.theme_set(|t| set_slider(t, key, v), false, window, cx);
    }

    /// The window's mouse moves while a slider is held; true when one is.
    pub(super) fn theme_drag_move(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(key) = self.sliders.drag else { return false };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.theme_drag_end(window, cx);
            return true;
        }
        self.slider_to(key, ev.position.x, window, cx);
        true
    }

    pub(super) fn theme_drag_end(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sliders.drag.take().is_some() {
            self.flush_theme(window, cx);
        }
    }

    /// "직접 고르기": Windows' colour dialog (a test run: NOOK_SMOKE_COLOR), on a thread of its own.
    pub fn pick_theme_colour(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if crate::smoke::name().is_some() {
            if let Some(hex) = nook::paths::env("NOOK_SMOKE_COLOR").map(|v| v.to_string_lossy().to_lowercase()).filter(|h| crate::theme::is_hex(h)) {
                self.theme_set(|t| t.color = hex, true, window, cx);
            }
            return;
        }
        let t = &self.config.theme;
        let seed = if t.color == "wallpaper" && !t.wallpaper_seed.is_empty() { t.wallpaper_seed.clone() } else { crate::theme::seed_of(&t.color) };
        let initial = crate::color::hex_u32(&seed);
        let owner = crate::hwnd_of(window).map_or(0, |h| h as isize);
        // One Windows dialog at a time.
        if std::mem::replace(&mut self.picking, true) {
            return;
        }
        let (tx, rx) = futures::channel::oneshot::channel();
        std::thread::spawn(move || {
            let _ = tx.send(nook::dialog::pick_color(owner, initial));
        });
        cx.spawn_in(window, async move |ws: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
            let r = rx.await;
            let _ = cx.update(|window, app| {
                ws.update(app, |ws, cx| {
                    ws.picking = false;
                    if let Ok(Some(rgb)) = r {
                        ws.theme_set(|t| t.color = format!("#{rgb:06x}"), true, window, cx);
                    }
                })
            });
        })
        .detach();
    }

    /// "유리 느낌": glass over a picture with see-through terminals; without a picture of its own, the desktop's.
    pub fn glass_look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.theme_set(
            |t| {
                t.mode = "dark".into();
                t.term_tone = "match".into();
                t.material = "glass".into();
                t.chrome_opacity = 0.55;
                t.terminal_opacity = 0.75;
            },
            true,
            window,
            cx,
        );
        if self.config.theme.wallpaper.is_empty() {
            self.desktop_wallpaper(window, cx);
        }
    }

    /// "기본값": mine's defaults, the picture cleared (and one on its way dropped).
    pub fn theme_defaults(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Any picture still on its way (checked, downloaded) is dropped too.
        self.clear_wallpaper(window, cx);
        // Sliders still waiting are written with the rest (one moved to its default value must reach the file too).
        if self.save_theme(Theme::default(), window, cx) {
            self.pending_keys.clear();
            self.theme_save_n += 1;
        }
    }

    pub(super) fn render_theme_panel(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let scroll = self.theme_panel.as_ref()?.scroll.clone();
        let controls = self.theme_controls(cx);
        let max_h = (f32::from(window.viewport_size().height) - 56.).max(120.);
        let left = (f32::from(window.viewport_size().width) - 316.).max(8.);
        let link = |id: &'static str, label: &'static str| {
            div().id(id).h(px(28.)).px(px(12.)).flex().items_center().rounded_full().text_size(px(12.)).text_color(hex(c().fg2)).hover(|s| s.bg(ink(0.08)).text_color(hex(c().fg))).child(label)
        };
        let panel = div()
            .id("theme-panel")
            .absolute()
            .left(px(left))
            .top(px(48.))
            .w(px(300.))
            .max_h(px(max_h))
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(14.))
            .rounded(px(16.))
            .bg(c().float())
            .shadow(overlays::raised())
            .font_family(ui_font())
            .text_size(px(13.))
            .text_color(hex(c().fg))
            .occlude()
            .on_mouse_down_out(cx.listener(|ws, _: &MouseDownEvent, window, cx| ws.theme_panel_close(true, window, cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(div().flex_1().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child("테마"))
                    .child(icon_button("tp-close", "✕").text_color(hex(c().muted)).on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.theme_panel_close(true, window, cx)))),
            )
            .child(controls)
            .child(
                div()
                    .flex()
                    .justify_between()
                    .pt(px(10.))
                    .border_t_1()
                    .border_color(hex(c().line))
                    .child(link("tp-settings", "설정").on_click(cx.listener(|ws, _: &ClickEvent, window, cx| {
                        ws.theme_panel_close(false, window, cx);
                        ws.open_settings(Some("look"), window, cx);
                    })))
                    .child(link("tp-file", "settings.toml").on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.run_command("settings-file", window, cx)))),
            );
        Some(deferred(panel).with_priority(2).into_any_element())
    }

    /// The controls (the panel; the settings window's 모양 tab shows the same).
    pub(super) fn theme_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.config.theme.clone();
        let tracks = Rc::clone(&self.sliders.tracks);
        let row = |label: &'static str, body: AnyElement| div().flex().items_center().gap(px(10.)).child(div().flex_none().w(px(64.)).text_size(px(12.)).text_color(hex(c().fg2)).child(label)).child(div().flex_1().min_w_0().child(body));
        let seg = |key: &'static str, options: &[(&'static str, &'static str)], cx: &mut Context<Self>| {
            let cur = seg_value(&t, key).to_string();
            div()
                .flex()
                .p(px(2.))
                .rounded_full()
                .bg(hex(c().high))
                .children(options.iter().map(|&(v, label)| {
                    let on = cur == v;
                    div()
                        .id(SharedString::from(format!("seg-{key}-{v}")))
                        .flex_1()
                        .h(px(26.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .text_size(px(12.))
                        .text_color(hex(if on { c().fg } else { c().fg2 }))
                        .when(on, |d| d.bg(hex(c().surface_sel)).font_weight(FontWeight::SEMIBOLD).shadow(vec![BoxShadow { color: hex(c().border), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(1.), inset: true }]))
                        .when(!on, |d| d.hover(|s| s.text_color(hex(c().fg))))
                        .child(label)
                        .on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| ws.theme_set(|t| set_seg(t, key, v), true, window, cx)))
                }))
                .into_any_element()
        };
        let slider = |key: &'static str, cx: &mut Context<Self>| {
            let &(_, lo, hi, _, unit) = SLIDERS.iter().find(|s| s.0 == key).expect("a slider");
            let v = slider_value(&t, key);
            let f = ((v - lo) / (hi - lo)).clamp(0., 1.);
            let tracks = Rc::clone(&tracks);
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .id(SharedString::from(format!("slider-{key}")))
                        .flex_1()
                        .h(px(18.))
                        .relative()
                        .child(canvas(move |b, _, _| { tracks.borrow_mut().insert(key, b); }, |_, _, _, _| {}).absolute().size_full())
                        .child(div().absolute().left_0().right_0().top(px(7.)).h(px(4.)).rounded_full().bg(hex(c().high)))
                        .child(div().absolute().left_0().top(px(7.)).h(px(4.)).w(relative(f)).rounded_full().bg(hex(c().accent)))
                        .child(div().absolute().left(relative(f)).top(px(2.)).ml(px(-7.)).w(px(14.)).h(px(14.)).rounded_full().bg(hex(c().accent)).border_2().border_color(hex(c().panel)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |ws, ev: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                ws.sliders.drag = Some(key);
                                ws.slider_to(key, ev.position.x, window, cx);
                            }),
                        ),
                )
                .child(div().flex_none().w(px(36.)).flex().justify_end().text_size(px(12.)).text_color(hex(c().fg2)).child(shown(v, unit)))
                .into_any_element()
        };
        let button = |id: &'static str, label: String, enabled: bool| {
            div()
                .id(id)
                .h(px(28.))
                .px(px(12.))
                .flex()
                .items_center()
                .rounded_full()
                .bg(hex(c().high))
                .text_size(px(12.))
                .text_color(hex(c().fg))
                .whitespace_nowrap()
                .when(enabled, |d| d.hover(|s| s.bg(hex(c().highest))))
                .when(!enabled, |d| d.opacity(0.5))
                .child(label)
        };
        // Three families: a chip each with its theme in use (or its first); pressing the chip in use moves on.
        let fam_of = crate::theme::color_theme(&t.color).and_then(|v| v.get("family")).and_then(|f| f.as_str()).map(str::to_string);
        let families = crate::theme::families().into_iter().map(|(id, name, variants)| {
            let on = fam_of.as_deref() == Some(id.as_str());
            let shown_id = if on { t.color.clone() } else { variants.first().cloned().unwrap_or_default() };
            let theme_name = crate::theme::color_theme(&shown_id).and_then(|v| v.get("name")).and_then(|n| n.as_str()).unwrap_or("").to_string();
            let dots = variants.iter().map(|v| {
                let sw = crate::theme::color_theme(v).and_then(|x| x.get("swatch")).and_then(|s| s.as_str()).map_or(0, crate::color::hex_u32);
                div().w(px(8.)).h(px(8.)).rounded_full().bg(hex(sw))
            });
            let vars = variants.clone();
            div()
                .id(SharedString::from(format!("fam-{id}")))
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(4.))
                .p(px(8.))
                .rounded(px(10.))
                .bg(hex(if on { c().surface_sel } else { c().high }))
                .when(on, |d| d.shadow(vec![BoxShadow { color: hex(c().accent), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(1.), inset: true }]))
                .hover(|s| s.bg(hex(c().highest)))
                .child(div().flex().gap(px(2.)).children(dots))
                .child(div().text_size(px(11.)).text_color(hex(c().fg2)).child(name))
                .child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).overflow_hidden().text_ellipsis().whitespace_nowrap().child(theme_name))
                .on_click(cx.listener(move |ws, _: &ClickEvent, window, cx| {
                    let cur = ws.config.theme.color.clone();
                    let next = match vars.iter().position(|v| *v == cur) {
                        Some(i) => vars[(i + 1) % vars.len()].clone(),
                        None => vars.first().cloned().unwrap_or_default(),
                    };
                    ws.theme_set(|t| t.color = next, true, window, cx);
                }))
        });
        let custom = crate::theme::is_hex(&t.color) || crate::theme::PRESETS.iter().any(|p| p.0 == t.color);
        let seed = if t.color == "wallpaper" { if t.wallpaper_seed.is_empty() { crate::theme::seed_of("blue") } else { t.wallpaper_seed.clone() } } else { crate::theme::seed_of(&t.color) };
        let has_pic = !t.wallpaper.is_empty();
        let from_pic = t.color == "wallpaper";
        let colour = div()
            .flex()
            .flex_col()
            .gap(px(7.))
            .child(div().flex().gap(px(6.)).children(families))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .child(
                        div()
                            .id("swatch-custom")
                            .tooltip(hint("직접 고르기"))
                            .w(px(22.))
                            .h(px(22.))
                            .rounded_full()
                            .bg(if custom { hex(crate::color::hex_u32(&seed)) } else { hex(0x8ab4f8) })
                            .when(!custom, |d| d.border_2().border_color(hex(0xc58af9)))
                            .when(custom, |d| d.shadow(vec![BoxShadow { color: hex(c().panel), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(2.), inset: false }, BoxShadow { color: hex(c().fg), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(4.), inset: false }]))
                            .on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.pick_theme_colour(window, cx))),
                    )
                    .child(
                        button("tfam-pic", "배경 그림에서".into(), has_pic)
                            .tooltip(hint("배경 그림의 대표 색으로"))
                            .when(from_pic, |d| d.bg(hex(c().surface_sel)))
                            .when(from_pic && !t.wallpaper_seed.is_empty(), |d| d.child(div().ml(px(6.)).w(px(10.)).h(px(10.)).rounded_full().bg(hex(crate::color::hex_u32(&t.wallpaper_seed)))))
                            .when(has_pic, |d| d.on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.colour_from_wallpaper(window, cx)))),
                    ),
            )
            .into_any_element();
        let fetching = self.backdrop.fetching;
        let source = if has_pic { self.backdrop.source.clone() } else { String::new() };
        let picture = div()
            .flex()
            .flex_wrap()
            .gap(px(6.))
            .child(button("wp-pick", "고르기".into(), true).on_click(cx.listener(|ws, _: &ClickEvent, window, cx| {
                ws.flush_theme(window, cx);
                ws.pick_wallpaper(window, cx);
            })))
            // The company build fetches nothing from the web.
            .children((!crate::COMPANY).then(|| {
                button("wp-random", if fetching { "받는 중…".into() } else { "랜덤".into() }, !fetching).tooltip(hint("konachan.net에서 그림 하나를 받아 씀")).when(!fetching, |d| {
                    d.on_click(cx.listener(|ws, _: &ClickEvent, window, cx| {
                        ws.flush_theme(window, cx);
                        ws.random_wallpaper(window, cx);
                    }))
                })
            }))
            .child(button("wp-desktop", "바탕화면".into(), true).on_click(cx.listener(|ws, _: &ClickEvent, window, cx| {
                ws.flush_theme(window, cx);
                ws.desktop_wallpaper(window, cx);
            })))
            .child(button("wp-clear", "지우기".into(), has_pic).when(has_pic, |d| {
                d.on_click(cx.listener(|ws, _: &ClickEvent, window, cx| {
                    ws.flush_theme(window, cx);
                    ws.clear_wallpaper(window, cx);
                }))
            }))
            .into_any_element();
        let mut rows = div().flex().flex_col().gap(px(12.));
        rows = rows.child(row("모드", seg("mode", &[("dark", "어둡게"), ("light", "밝게"), ("system", "시스템")], cx)));
        rows = rows.child(row("색", colour));
        rows = rows.child(row("터미널", seg("term_tone", &[("match", "앱 따라"), ("dark", "어둡게"), ("light", "밝게")], cx)));
        rows = rows.child(row("재질", seg("material", &[("solid", "단색"), ("glass", "유리")], cx)));
        if t.material == "glass" {
            rows = rows.child(row("유리 판", slider("chrome_opacity", cx)));
        }
        rows = rows.child(row("터미널 바탕", slider("terminal_opacity", cx)));
        rows = rows.child(row("배경 그림", picture));
        if !crate::COMPANY && !source.is_empty() {
            let shown = source.trim_start_matches("https://").to_string();
            rows = rows.child(row(
                "",
                div()
                    .id("tp-source")
                    .h(px(22.))
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(12.))
                    .text_color(hex(c().accent))
                    .child(format!("출처: {shown}"))
                    .on_click(cx.listener(move |ws, _: &ClickEvent, _, cx| ws.open_link(&source, cx)))
                    .into_any_element(),
            ));
        }
        if has_pic {
            rows = rows.child(row("어둡게", slider("wallpaper_dim", cx)));
            rows = rows.child(row("블러", slider("wallpaper_blur", cx)));
            rows = rows.child(row("배치", seg("wallpaper_fit", &[("cover", "채움"), ("contain", "맞춤"), ("tile", "반복"), ("center", "가운데")], cx)));
        }
        rows = rows.child(row("에이전트", seg("icons", &[("character", "캐릭터"), ("logo", "로고")], cx)));
        rows = rows.child(row(
            "",
            div()
                .flex()
                .gap(px(6.))
                .child(button("tp-glass", "유리 느낌".into(), true).on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.glass_look(window, cx))))
                .child(button("tp-reset", "기본값".into(), true).on_click(cx.listener(|ws, _: &ClickEvent, window, cx| ws.theme_defaults(window, cx))))
                .into_any_element(),
        ));
        rows.into_any_element()
    }

    /// Whether the panel is open. For smokes.
    pub fn theme_panel_open(&self) -> bool {
        self.theme_panel.is_some()
    }
}
