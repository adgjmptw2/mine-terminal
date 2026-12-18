//! The page's files, built into the program. With `NOOK_UI_DIR` set they are read from that folder instead,
//! so the page can be edited without rebuilding.
//!
//! `assets/…` is the exception: large optional files (the Pretendard font) live in an `assets` folder next to
//! nook.exe (put there by scripts/get-assets.ps1) and are read from disk; without them the page falls back to
//! system fonts.

use std::borrow::Cow;

macro_rules! ui {
    ($($name:literal),* $(,)?) => {
        &[$(($name, include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/", $name)) as &[u8])),*]
    };
}

const FILES: &[(&str, &[u8])] = ui![
    "index.html",
    "styles.css",
    "app.js",
    "ipc.js",
    "state.js",
    "icons.js",
    "panes.js",
    "statusbar.js",
    "toasts.js",
    "sidebar.js",
    "workspaces.js",
    "workspace-model.js",
    "theme.js",
    "color.js",
    "color-themes.js",
    "titlebar.js",
    "pipeline.js",
    "pipeline-model.js",
    "theme-panel.js",
    "commands.js",
    "agents.js",
    "agent-state.js",
    "home.js",
    "palette.js",
    "settings.js",
    "terminal.js",
    "layout.js",
    "keymap.js",
    "overlays.js",
    "text.js",
    "resets.js",
    "inputtrace.js",
    "chat.js",
    "chat-claude.js",
    "chat-codex.js",
    "chat-md.js",
    "smoke.js",
    "icons/claude.svg",
    "icons/codex.svg",
    "icons/agy.svg",
    "icons/opencode.svg",
    "icons/avatars/claude.png",
    "icons/avatars/codex.png",
    "icons/avatars/agy.png",
    "vendor/xterm.mjs",
    "vendor/xterm.css",
    "vendor/addon-fit.mjs",
    "vendor/addon-webgl.mjs",
    "vendor/addon-unicode11.mjs",
    "vendor/addon-web-links.mjs",
    "vendor/addon-search.mjs",
    "vendor/material-color.mjs",
];

/// Only these names are served from the `assets` folder next to nook.exe.
const DISK_ASSETS: &[&str] = &["assets/PretendardVariable.woff2", "assets/avatars/opencode.png"];

pub fn get(path: &str) -> Option<Cow<'static, [u8]>> {
    let path = path.trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    if path.contains("..") || path.contains('\\') || path.contains(':') {
        return None;
    }
    // Pictures sent in the pipeline panel's rooms (only names it made).
    if let Some(name) = path.strip_prefix("pipeline-images/").filter(|n| crate::pipeline::image_name_ok(n)) {
        return std::fs::read(crate::pipeline::images_dir().join(name)).ok().map(Cow::Owned);
    }
    // The background picture lives in the data folder (only these names).
    if let Some(name) = path.strip_prefix("data/").filter(|n| crate::config::is_wallpaper_name(n)) {
        return std::fs::read(crate::paths::data_dir().join(name)).ok().map(Cow::Owned);
    }
    if DISK_ASSETS.contains(&path) {
        let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
        return std::fs::read(dir.join(path)).ok().map(Cow::Owned);
    }
    if let Some(dir) = crate::paths::env("NOOK_UI_DIR") {
        return std::fs::read(std::path::Path::new(&dir).join(path)).ok().map(Cow::Owned);
    }
    FILES.iter().find(|(n, _)| *n == path).map(|(_, b)| Cow::Borrowed(*b))
}

/// True when the optional UI font is installed next to nook.exe.
pub fn has_pretendard() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("assets/PretendardVariable.woff2")))
        .is_some_and(|p| p.is_file())
}

/// True when the user put their own OpenCode picture next to the exe (`assets\avatars\opencode.png`); the
/// repository ships none, so character mode draws OpenCode's logo otherwise.
pub fn has_opencode_avatar() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("assets/avatars/opencode.png")))
        .is_some_and(|p| p.is_file())
}

pub fn content_type(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "gif" => "image/gif",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_file_is_built_in() {
        let ui = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
        let mut missing = Vec::new();
        for dir in ["", "icons"] {
            for e in std::fs::read_dir(ui.join(dir)).unwrap().flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if !name.ends_with(".js")
                    && !name.ends_with(".css")
                    && !name.ends_with(".html")
                    && !name.ends_with(".svg")
                {
                    continue;
                }
                let rel = if dir.is_empty() { name } else { format!("{dir}/{name}") };
                if !FILES.iter().any(|(n, _)| *n == rel) {
                    missing.push(rel);
                }
            }
        }
        assert!(missing.is_empty(), "not in FILES: {missing:?}");
    }

    #[test]
    fn serves_index_and_rejects_traversal() {
        assert!(super::get("/").is_some());
        assert!(super::get("/vendor/xterm.mjs").is_some());
        assert!(super::get("/icons/claude.svg").is_some());
        assert!(super::get("/../Cargo.toml").is_none());
        assert!(super::get("/assets/../../x").is_none());
        assert!(super::get("/assets/other.bin").is_none(), "only listed disk assets");
        assert!(super::get("/missing.js").is_none());
        assert_eq!(super::content_type("vendor/xterm.mjs"), "text/javascript; charset=utf-8");
        assert_eq!(super::content_type("assets/PretendardVariable.woff2"), "font/woff2");
    }
}
