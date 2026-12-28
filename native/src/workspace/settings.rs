//! settings.toml for the window (mine's app.js on "config"): read at start, read again whenever it is saved and
//! applied at once: font (family list, size, line height; Ctrl+= / Ctrl+- / Ctrl+0 on top), scrollback, cursor
//! blink, right click, Ctrl+C copying, copy on select, the multi-line paste question, OSC 52, bell flash,
//! close_on_exit, [keys] and [theme] (theme.rs; "system" follows Windows' dark/light as it changes). What could not
//! be used shows in a notice (four lines at most).
//!
//! Also here: what reaches a pane from outside the keyboard (a paste that asks first, dropped files, links) and the
//! cursor's blink (one timer, only while the window is in front with a pane focused).

use super::*;
use crate::terminal_view::BLINK;
use crate::text;
use gpui::{App, ExternalPaths};
use nook::config::Terminal;

pub(super) fn view_opts(t: &Terminal) -> ViewOpts {
    ViewOpts {
        right_menu: t.right_click == "menu",
        ctrl_c_copies: t.ctrl_c_copies,
        copy_on_select: t.copy_on_select,
        confirm_paste: t.confirm_multiline_paste,
        blink: t.cursor_blink,
    }
}

pub(super) fn term_opts(t: &Terminal) -> TermOpts {
    TermOpts { scrollback: t.scrollback as usize, osc52: t.osc52 }
}

/// The font size in use: settings' font_size with Ctrl+= / Ctrl+- on top, 6 to 48 (mine).
/// The company build's settings.toml when there is none (main sets it as nook::config's default text, which every
/// read and save writes into a missing file): mine's default less the [orchestration] table (with the comment above
/// it), the pipeline panel's key and the random picture in the wallpaper comment.
pub fn company_default_file() -> String {
    let full = nook::config::default_file();
    let head = match full.find("\n[orchestration]") {
        Some(at) => full[..at].rfind("\n\n").map_or(&full[..at], |blank| &full[..blank]),
        None => full.as_str(),
    };
    let mut out: String = head
        .lines()
        .filter(|l| !l.starts_with("toggle-pipeline ="))
        .map(|l| l.replace("고르거나 랜덤으로 받으면", "고르면"))
        .collect::<Vec<_>>()
        .join("\n");
    out.push('\n');
    out
}

fn font_size(t: &Terminal, delta: f32) -> f32 {
    (t.font_size + delta).clamp(6., 48.)
}

pub(super) fn metrics_for(t: &Terminal, delta: f32, fonts: &[String], window: &Window) -> Metrics {
    let mut m = Metrics::new(window, fonts, font_size(t, delta), t.line_height);
    // No scrollback, no scrollbar (mine's FitAddon then keeps no room for it).
    if t.scrollback == 0 {
        m.bar = 0.;
    }
    m
}

/// settings.toml's time and size now (None: not there).
pub(super) fn settings_stamp() -> Option<(Option<std::time::SystemTime>, u64)> {
    std::fs::metadata(nook::config::path()).ok().map(|m| (m.modified().ok(), m.len()))
}

impl Workspace {
    /// Problems with the settings (or the keys) in a notice: four lines at most (mine's warn).
    pub(super) fn warn(&mut self, problems: &[String], cx: &mut Context<Self>) {
        for p in problems {
            crate::log(&format!("settings: {p}"));
        }
        if !problems.is_empty() {
            self.notice(problems.iter().take(4).cloned().collect::<Vec<_>>().join("\n"), cx);
        }
    }

    /// Reads settings.toml again each time it is saved (mine's config::watch: a thread waiting on the folder).
    pub(super) fn watch_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<()>();
        nook::config::watch(nook::config::path(), move || {
            let _ = tx.unbounded_send(());
        });
        cx.spawn_in(window, async move |ws: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
            while rx.next().await.is_some() {
                // The file as applied last (our own save, read back at once): not read and applied a second time.
                let r = cx.update(|window, app| {
                    ws.update(app, |ws, cx| {
                        if ws.settings_seen.is_none() || ws.settings_seen != settings_stamp() {
                            ws.reload(window, cx);
                        }
                    })
                });
                if !matches!(r, Ok(Ok(()))) {
                    break;
                }
            }
        })
        .detach();
    }

    /// settings.toml was saved: read it (a file that does not parse keeps the settings in force) and apply it.
    pub fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // What is read now counts as applied only if it can be read (a locked file is read again at its next change).
        let stamp = settings_stamp();
        let mut loaded = nook::config::load(&nook::config::path(), Some(&self.config));
        // Read and parsed (a file that does not parse keeps what is in force, a slider's unsaved value with it: not
        // what is on disk).
        if loaded.fresh {
            self.settings_seen = stamp;
            self.theme_on_disk = loaded.config.theme.clone();
        }
        // A slider's change not saved yet stays (the file has the value from before it); the rest is the file's.
        loaded.config.theme = self.keep_pending_theme(loaded.config.theme);
        // A colour chosen in the file: a picture's colour still being taken must not replace it.
        let (old, new) = (&self.config.theme, &loaded.config.theme);
        if old.color != new.color || old.wallpaper_seed != new.wallpaper_seed {
            self.colour_rev += 1;
        }
        // A picture set in the file: one still being put in from before must not replace it when it finishes.
        if old.wallpaper != new.wallpaper {
            self.backdrop_superseded();
        }
        self.keymap = Keymap::compile(&loaded.config.keys);
        // A file that does not parse keeps the keys in force, whose problems were said when they came in: only why the
        // file was not used is said.
        let key_problems: &[String] = if loaded.fresh { &self.keymap.problems } else { &[] };
        let problems: Vec<String> = loaded.warnings.iter().chain(key_problems).cloned().collect();
        // New tabs start in the new start_dir (the shells open now stay where they are).
        if loaded.config.terminal.start_dir != self.config.terminal.start_dir {
            self.start_dir = nook::app::start_dir(&loaded.config);
        }
        self.config = loaded.config;
        // Panes are drawn again only for what they draw with (a colour or icon change is apply_theme's own).
        let mut view_changed = view_opts(&self.config.terminal) != self.view_opts.get();
        self.view_opts.set(view_opts(&self.config.terminal));
        let opts = term_opts(&self.config.terminal);
        if opts != self.term_opts {
            // Rows dropped from a smaller scrollback may be on screen: drawn again.
            view_changed = true;
            self.term_opts = opts;
            for p in self.panes.values() {
                p.engine.set_options(opts);
            }
            // A smaller scrollback may have dropped matches the find bar counted.
            if self.find.is_some() {
                self.recount_later(cx);
            }
        }
        // The size Ctrl+= / Ctrl+- reached stays within 6..48 of the new font_size.
        self.set_font_delta(self.font_delta, window, cx);
        self.start_blink(window, cx);
        if view_changed {
            self.notify_visible(cx);
        }
        self.apply_theme(window, cx);
        self.settings_fields_refresh(window, cx);
        self.pipe_talk_sync(window, cx);
        self.warn(&problems, cx);
        cx.notify();
    }

    /// The colours for settings' [theme] and Windows' dark/light now: the chrome's (redrawn) and the terminals'
    /// (every pane drawn again once, only when they changed).
    pub(super) fn apply_theme(&mut self, window: &Window, cx: &mut Context<Self>) {
        let system_dark = matches!(window.appearance(), gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark);
        let r = crate::theme::resolve(&self.config.theme, system_dark);
        let chrome = crate::theme::set(crate::theme::Pal::of(&r));
        if crate::colors::set_term(crate::colors::TermPalette::of(&r.xterm, r.find)) {
            // Hidden panes are only marked: they draw when shown.
            for p in self.panes.values() {
                p.view.update(cx, |_, cx| cx.notify());
            }
        }
        if chrome {
            cx.notify();
        }
        self.sync_backdrop(window, cx);
    }

    /// Ctrl+= / Ctrl+- / Ctrl+0: every pane's font, and so its grid and console size.
    pub(super) fn set_font_delta(&mut self, delta: f32, window: &mut Window, cx: &mut Context<Self>) {
        let base = self.config.terminal.font_size;
        self.font_delta = delta.clamp(6. - base, 48. - base);
        // The installed families are looked up only when font_family changes (it lists every font on the system).
        let family = &self.config.terminal.font_family;
        if self.fonts.0 != *family {
            let t0 = std::time::Instant::now();
            self.fonts = (family.clone(), Metrics::installed(window, family));
            crate::log(&format!("fonts {:?} in {} ms", self.fonts.1, t0.elapsed().as_millis()));
        }
        let m = metrics_for(&self.config.terminal, self.font_delta, &self.fonts.1, window);
        if m != self.m {
            self.m = m.clone();
            for p in self.panes.values() {
                p.view.update(cx, |v, cx| v.set_metrics(m.clone(), cx));
            }
        }
    }

    /// The font size in use now (for smokes).
    pub fn font_px(&self) -> f32 {
        f32::from(self.m.font_size)
    }

    /// 터미널 초기화: the screen starts over; the find bar on it counts again.
    pub(super) fn reset_pane(&mut self, id: PaneId, cx: &mut Context<Self>) {
        let Some(e) = self.engine(id) else { return };
        e.reset();
        if let Some(v) = self.view(id) {
            v.update(cx, |_, cx| cx.notify());
        }
        // The screen changed without output (an ended shell sends none).
        if self.find.as_ref().is_some_and(|f| f.pane == id) {
            self.recount_later(cx);
        }
    }

    /// A paste with a line break, confirm_multiline_paste on: "N줄 붙여넣을까요?" with the first lines (mine).
    pub fn ask_paste(&mut self, id: PaneId, clean: String, window: &mut Window, cx: &mut Context<Self>) {
        let (n, head) = text::paste_preview(&clean);
        let m = overlays::Modal::Confirm { text: format!("{n}줄 붙여넣을까요?"), detail: Some(head), ok: "붙여넣기", then: overlays::Then::Paste(id, clean) };
        self.open_modal(m, window, cx);
    }

    /// Ctrl+click on a link: the browser, for http and https only (a test run only notes it).
    pub(super) fn open_link(&mut self, uri: &str, cx: &mut Context<Self>) {
        if !nook::ipc::safe_url(uri) {
            return;
        }
        if crate::smoke::name().is_some() {
            nook::app::log(&format!("open {uri}"));
            self.opened_links.push(uri.to_string());
        } else {
            cx.open_url(uri.trim());
        }
    }

    /// Files dropped on the window: their paths, quoted for PowerShell, typed into the pane under the pointer (or
    /// the focused one), which takes the keyboard (mine's app.js "drop").
    pub(super) fn drop_paths(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        // Over the pipeline panel: the pictures go into the room on screen.
        let w = f32::from(window.viewport_size().width);
        if self.pipe_open() && f32::from(window.mouse_position().x) >= w - self.right_width(w) - 8. {
            return self.pipe_drop(paths.paths(), cx);
        }
        // The pane drawn under the pointer: if it has closed since (no frame in between), the drop goes nowhere rather
        // than to whichever pane took its place. Not over a pane: the focused one.
        let Some(id) = self.pane_at(window.mouse_position()).or(self.focused()) else { return };
        let Some(p) = self.panes.get(&id) else { return };
        if p.ended.is_some() || paths.paths().is_empty() {
            return;
        }
        let typed: Vec<String> = paths.paths().iter().map(|p| text::quote_path(&p.to_string_lossy())).collect();
        // Through the view: an agent counts dropped paths as something to send.
        p.view.update(cx, |v, cx| v.send(typed.join(" "), cx));
        self.focus_pane(id, window, cx);
    }

    /// The pane whose card was drawn under `pos` in the last frame.
    fn pane_at(&self, pos: gpui::Point<Pixels>) -> Option<PaneId> {
        self.cards.borrow().iter().find(|(_, b)| b.contains(&pos)).map(|(id, _)| *id)
    }

    /// Where pane `id`'s card was drawn last (smokes point at its head's buttons).
    pub fn card_box(&self, id: PaneId) -> Option<Bounds<Pixels>> {
        self.cards.borrow().get(&id).copied()
    }

    /// Starts the blink timer if the cursor should blink now: cursor_blink on, the window in front, a pane focused.
    /// It stops by itself when that is no longer so (no timer while the window is behind others: mine).
    pub(super) fn start_blink(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.blinking || !self.should_blink(window, cx) {
            return;
        }
        self.blinking = true;
        cx.spawn_in(window, async move |ws: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
            loop {
                cx.background_executor().timer(BLINK).await;
                let r = cx.update(|window, app| ws.update(app, |ws, cx| ws.blink_tick(window, cx)));
                if !matches!(r, Ok(Ok(true))) {
                    break;
                }
            }
        })
        .detach();
    }

    /// The focused pane's terminal has the keyboard (not the find bar, a tab's name box or a question box).
    fn should_blink(&self, window: &Window, cx: &App) -> bool {
        let typing_here = self.focused().and_then(|id| self.view(id)).is_some_and(|v| v.read(cx).focus_handle().is_focused(window));
        self.view_opts.get().blink && self.front && typing_here
    }

    /// One blink step: hidden or shown (shown for a while after typing); false when it should stop.
    fn blink_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let keep = self.should_blink(window, cx);
        let on = !keep || self.blink.typed.get().is_some_and(|t| t.elapsed() < BLINK) || !self.blink.on.get();
        if on != self.blink.on.get() {
            self.blink.on.set(on);
            if let Some(v) = self.focused().and_then(|id| self.view(id)) {
                v.update(cx, |_, cx| cx.notify());
            }
        }
        self.blinking = keep;
        keep
    }
}

#[cfg(test)]
mod tests {
    /// The company build's first settings.toml: none of the dev pipeline's parts, read without a warning, the same
    /// settings as mine's default otherwise (the pipeline's key and table are their defaults when missing).
    #[test]
    fn company_default_file_has_no_pipeline() {
        let text = super::company_default_file();
        for gone in ["[orchestration]", "toggle-pipeline", "astra", "파이프라인", "랜덤"] {
            assert!(!text.contains(gone), "{gone} in:\n{text}");
        }
        assert!(text.contains("[keys]\n") && text.contains("\nnew-tab = ") && text.ends_with("\"\n"), "{text}");
        let company = nook::config::parse(&text, None);
        assert!(company.warnings.is_empty(), "{:?}", company.warnings);
        let full = nook::config::parse(&nook::config::default_file(), None);
        assert_eq!(company.config, full.config);
    }
}
