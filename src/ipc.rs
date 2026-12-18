//! Messages between the page (ui/*.js) and the Rust side. Page → Rust arrive through `window.ipc.postMessage`
//! as JSON; Rust → page go out through WebView2's `PostWebMessageAsString`, also JSON.

use base64::Engine;
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize, Debug, PartialEq)]
#[serde(tag = "t", rename_all = "kebab-case")]
pub enum In {
    /// The page has loaded and drawn its first frame: show the window.
    Ready,
    /// Start a shell for pane `id`, sized to the pane.
    Spawn {
        id: u32,
        cols: u16,
        rows: u16,
        /// The workspace folder; the settings' start folder when absent or not a folder.
        #[serde(default)]
        cwd: Option<String>,
        /// What to run: the shell (default) or an agent.
        #[serde(default)]
        kind: crate::agents::Kind,
        /// The pane's workspace: its PowerShell tabs follow that workspace's later picks (accounts::live_file).
        #[serde(default)]
        ws: Option<String>,
        /// The accounts of the pane's workspace; a tool left out uses the last pick.
        #[serde(default)]
        accounts: Option<crate::accounts::Selected>,
    },
    /// Typed or pasted text.
    Input {
        id: u32,
        d: String,
    },
    /// Raw bytes (xterm's onBinary, e.g. some mouse reports), base64.
    InputBin {
        id: u32,
        d: String,
    },
    Resize {
        id: u32,
        cols: u16,
        rows: u16,
    },
    /// The page finished writing `n` output bytes of pane `id`.
    Ack {
        id: u32,
        n: usize,
    },
    /// The pane closed.
    Kill {
        id: u32,
    },
    Copy {
        text: String,
    },
    /// Read the clipboard and send it back for pane `id`.
    Paste {
        id: u32,
    },
    /// Ctrl+click on a link.
    Open {
        url: String,
    },
    Win {
        op: WinOp,
    },
    /// Mouse went down on the title strip: let Windows move the window (snap included).
    Drag,
    /// Mouse went down on the top resize band ("n", "nw", "ne").
    ResizeEdge {
        dir: String,
    },
    /// Result of a `--smoke` scenario.
    Smoke {
        ok: bool,
        detail: serde_json::Value,
    },
    Log {
        msg: String,
    },
    /// Keyboard/IME events around a suspected doubled syllable (ui/inputtrace.js): saved under data/input-trace.
    InputTrace {
        text: String,
    },
    /// The page did not close after `close-requested` (a dialog was open, or the user said no): the next close
    /// request asks again instead of forcing the window shut.
    CloseCancelled,
    /// Save `[theme]` to settings.toml (only those keys; comments stay).
    SaveTheme {
        theme: crate::config::Theme,
    },
    /// Save some `[terminal]` or `[keys]` values (settings screen, palette shortcut change).
    SaveSettings {
        section: String,
        values: serde_json::Map<String, serde_json::Value>,
    },
    /// Pick a background picture (answered with `wallpaper`).
    PickWallpaper,
    /// Use the Windows desktop's picture as the background (answered like `pick-wallpaper`).
    DesktopWallpaper,
    /// Fetch a random picture from konachan.net and use it (`wallpaper-fetch` busy, then `wallpaper` with its
    /// source page, or a notice; `wallpaper-fetch` not busy at the end either way).
    RandomWallpaper,
    /// Start the side chat's program ("claude" or "codex") in the workspace folder with its accounts (answered with
    /// `chat-started` or `chat-error`); any earlier chat ends.
    ChatStart {
        cli: String,
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        accounts: Option<crate::accounts::Selected>,
        /// Claude's session id to continue.
        #[serde(default)]
        resume: Option<String>,
    },
    /// One JSON line to the chat program of `epoch`.
    ChatWrite {
        epoch: u64,
        line: String,
    },
    /// End the side chat's program.
    ChatClose,
    /// The pipeline panel opened: read events.jsonl and keep sending what is appended (`pipeline-lines`).
    PipelineOpen,
    /// The pipeline panel closed: stop reading.
    PipelineClose,
    /// A brief or an answer the events file named (answered with `pipeline-file`).
    PipelineRead {
        req: u32,
        path: String,
    },
    /// The user's message in a room: typed into the pane running that task's Claude Code and logged (answered with
    /// `pipeline-sent`). `images` are names `pipeline-image` gave.
    PipelineSend {
        req: u32,
        task: String,
        #[serde(default)]
        text: String,
        #[serde(default)]
        images: Vec<String>,
    },
    /// A picture pasted into a room's message box, base64 (answered with `pipeline-image`).
    PipelineImage {
        req: u32,
        data: String,
    },
    /// A picture dropped on the panel: one of the last drop's paths (answered with `pipeline-image`).
    PipelineImportImage {
        req: u32,
        path: String,
    },
    /// A picture taken out of a message before it was sent: its file goes.
    PipelineDiscardImage {
        name: String,
    },
    /// Read the GPT resets now (the usage chip was hovered); at most once a minute.
    ResetsRefresh,
    /// Use one GPT usage-limit reset of Codex account `name` (the page asked the user first).
    UseReset {
        name: String,
    },
    /// Remove the background picture.
    ClearWallpaper,
    /// Write `data/workspaces.json` (the page checks the contents).
    SaveWorkspaces {
        state: serde_json::Value,
    },
    /// Show Windows' folder picker; answered with `folder-picked`.
    PickFolder {
        req: u32,
        #[serde(default)]
        initial: Option<String>,
    },
    /// The panes now on screen (their CPU and memory are sampled while nook is focused).
    VisiblePanes {
        ids: Vec<u32>,
    },
    /// Smoke runs only: save a PNG of the page next to the smoke result (`<stem>-<name>.png`), then answer
    /// `shot-done`.
    Shot {
        name: String,
    },
    /// Open settings.toml in an editor.
    OpenSettings,
    /// The active tab's title changed (shown in the taskbar).
    Title {
        text: String,
    },
    /// A bell while nook is in the background: flash the taskbar button.
    Attention,
    /// Report nook's own handle/GDI/USER object counts and shell count (leak checks).
    Stats,
    /// New tabs use this account for `vendor` ("claude" | "codex").
    SelectAccount {
        vendor: String,
        name: String,
        /// The workspace the pick is for: its open PowerShell tabs follow it.
        #[serde(default)]
        ws: Option<String>,
    },
    /// Create an account folder (shared setup), list it and select it.
    AddAccount {
        vendor: String,
        name: String,
        /// The workspace it was added from: its open PowerShell tabs follow the new account.
        #[serde(default)]
        ws: Option<String>,
    },
}

#[derive(Deserialize, Debug, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "kebab-case")]
pub enum WinOp {
    Min,
    ToggleMax,
    Close,
}

pub fn parse(s: &str) -> Result<In, serde_json::Error> {
    serde_json::from_str(s)
}

pub fn output(id: u32, bytes: &[u8]) -> String {
    json!({"t": "o", "id": id, "d": base64::engine::general_purpose::STANDARD.encode(bytes)}).to_string()
}

pub fn output_end(id: u32) -> String {
    json!({"t": "eof", "id": id}).to_string()
}

pub fn exited(id: u32, code: u32) -> String {
    json!({"t": "exit", "id": id, "code": code}).to_string()
}

pub fn spawn_failed(id: u32, error: &str) -> String {
    json!({"t": "spawn-failed", "id": id, "error": error}).to_string()
}

/// `text: null` means the clipboard holds no text (an image, say): the page then sends a plain Ctrl+V so the
/// program in the shell can read the clipboard itself (Claude Code pastes images that way).
pub fn paste(id: u32, text: Option<&str>) -> String {
    json!({"t": "paste", "id": id, "text": text}).to_string()
}

pub fn window_state(maximized: bool, focused: bool) -> String {
    json!({"t": "win", "maximized": maximized, "focused": focused}).to_string()
}

pub fn config(loaded: &crate::config::Loaded) -> String {
    json!({"t": "config", "config": loaded.config, "warnings": loaded.warnings}).to_string()
}

/// The window's close button, Alt+F4 or the taskbar asked to close: the page decides (it may ask first).
pub fn close_requested() -> String {
    json!({"t": "close-requested"}).to_string()
}

/// Files dropped on the window at client pixel (`x`, `y`).
pub fn dropped(paths: &[std::path::PathBuf], x: i32, y: i32) -> String {
    let paths: Vec<String> = paths.iter().map(|p| p.to_string_lossy().into_owned()).collect();
    json!({"t": "drop", "paths": paths, "x": x, "y": y}).to_string()
}

/// The account list for the status strip: `[{vendor, name, is_default}]`, the selection, and warnings.
pub fn accounts(
    list: &[crate::accounts::Account],
    selected: &crate::accounts::Selected,
    warnings: &[String],
    overriding: &[String],
) -> String {
    let list: Vec<serde_json::Value> =
        list.iter().map(|a| json!({"vendor": a.vendor.key(), "name": a.name, "is_default": a.is_default})).collect();
    json!({"t": "accounts", "list": list, "selected": selected, "warnings": warnings, "overriding": overriding})
        .to_string()
}

pub fn account_added(vendor: &str, name: &str, login: &str) -> String {
    json!({"t": "account-added", "vendor": vendor, "name": name, "login": login}).to_string()
}

pub fn account_error(error: &str) -> String {
    json!({"t": "account-error", "error": error}).to_string()
}

/// Which accounts pane `id` was started with.
/// What pane `id` was started with: accounts, its folder (full path and last part) and that folder's branch.
pub fn pane_accounts(
    id: u32,
    claude: Option<&str>,
    codex: Option<&str>,
    cwd: Option<&std::path::Path>,
    branch: Option<&str>,
    kind: crate::agents::Kind,
    follows: bool,
) -> String {
    let folder = cwd.and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
    let cwd = cwd.map(|p| p.display().to_string());
    json!({"t": "pane-accounts", "id": id, "claude": claude, "codex": codex, "cwd": cwd, "folder": folder,
           "branch": branch, "kind": kind, "follows": follows})
    .to_string()
}

/// A pane's folder is now on another branch (checked when nook comes to the front).
pub fn pane_branch(id: u32, branch: Option<&str>) -> String {
    json!({"t": "pane-branch", "id": id, "branch": branch}).to_string()
}

/// The background picture after picking or clearing: its name ("" = none), a version for the page's cache, and
/// the page it came from when the random button fetched it ("" otherwise).
pub fn wallpaper(name: &str, version: u64, source: &str) -> String {
    json!({"t": "wallpaper", "name": name, "v": version, "source": source}).to_string()
}

/// Whether a random picture is being fetched.
pub fn wallpaper_fetch(busy: bool) -> String {
    json!({"t": "wallpaper-fetch", "busy": busy}).to_string()
}

/// A short message for the page to show (kind "err" or "warn").
pub fn notice(text: &str, kind: &str) -> String {
    json!({"t": "notice", "text": text, "kind": kind}).to_string()
}

pub fn folder_picked(req: u32, path: Option<&std::path::Path>) -> String {
    json!({"t": "folder-picked", "req": req, "path": path.map(|p| p.to_string_lossy())}).to_string()
}

/// Changed per-pane CPU and memory as display strings: `cpu` is null until there is a previous sample, both are
/// null when the pane has no numbers.
pub fn pane_stats(list: &[(u32, crate::procmon::Shown)]) -> String {
    let list: Vec<_> = list
        .iter()
        .map(|(id, v)| match v {
            Some((cpu, mem)) => json!({"id": id, "cpu": cpu, "mem": mem}),
            None => json!({"id": id, "cpu": null, "mem": null}),
        })
        .collect();
    json!({"t": "pane-stats", "list": list}).to_string()
}

pub fn stats(
    handles: u32,
    gdi: u32,
    user: u32,
    shells: usize,
    branch_round: std::time::Duration,
    chat: bool,
    pipeline: bool,
) -> String {
    let [read, write, wait, close] = crate::pty::live_threads();
    json!({"t": "stats", "handles": handles, "gdi": gdi, "user": user, "shells": shells, "chat": chat, "pipeline": pipeline,
           "threads": {"read": read, "write": write, "wait": wait, "close": close},
           "branch_us": branch_round.as_micros() as u64})
    .to_string()
}

pub fn chat_started(epoch: u64, cli: &str) -> String {
    json!({"t": "chat-started", "epoch": epoch, "cli": cli}).to_string()
}

pub fn chat_error(error: &str) -> String {
    json!({"t": "chat-error", "error": error}).to_string()
}

pub fn chat_line(epoch: u64, line: &str) -> String {
    json!({"t": "chat-line", "epoch": epoch, "line": line}).to_string()
}

pub fn chat_exit(epoch: u64, detail: &str) -> String {
    json!({"t": "chat-exit", "epoch": epoch, "detail": detail}).to_string()
}

pub fn usage(list: &serde_json::Value) -> String {
    json!({"t": "usage", "list": list}).to_string()
}

pub fn resets(list: &serde_json::Value) -> String {
    json!({"t": "resets", "list": list}).to_string()
}

/// `{name, outcome | error, read}` after using a reset.
pub fn reset_used(v: &serde_json::Value) -> String {
    let mut m = v.clone();
    m["t"] = json!("reset-used");
    m.to_string()
}

/// A room message was typed into its pane (`error` empty) or not.
pub fn pipeline_sent(req: u32, error: &str) -> String {
    json!({"t": "pipeline-sent", "req": req, "ok": error.is_empty(), "error": error}).to_string()
}

/// A picture was kept for a room under `name`, or not (`error`).
pub fn pipeline_image(req: u32, result: &Result<String, String>) -> String {
    match result {
        Ok(name) => json!({"t": "pipeline-image", "req": req, "name": name}),
        Err(e) => json!({"t": "pipeline-image", "req": req, "error": e}),
    }
    .to_string()
}

pub fn decode_b64(s: &str) -> Option<Vec<u8>> {
    base64::engine::general_purpose::STANDARD.decode(s).ok()
}

/// Only web links are opened from the terminal; anything else (file:, ms-settings:, …) is ignored.
pub fn safe_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    (lower.starts_with("https://") || lower.starts_with("http://")) && !url.chars().any(|c| c.is_control())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_page_messages() {
        assert_eq!(
            parse(r#"{"t":"spawn","id":1,"cols":80,"rows":24}"#).unwrap(),
            In::Spawn { id: 1, cols: 80, rows: 24, cwd: None, kind: crate::agents::Kind::Shell, ws: None, accounts: None }
        );
        assert_eq!(parse(r#"{"t":"input","id":2,"d":"ls\r"}"#).unwrap(), In::Input { id: 2, d: "ls\r".into() });
        assert_eq!(parse(r#"{"t":"win","op":"toggle-max"}"#).unwrap(), In::Win { op: WinOp::ToggleMax });
        assert_eq!(parse(r#"{"t":"resize-edge","dir":"nw"}"#).unwrap(), In::ResizeEdge { dir: "nw".into() });
        assert!(parse(r#"{"t":"nope"}"#).is_err());
    }

    #[test]
    fn output_is_base64_json() {
        let s = output(3, "가\x1b[0m".as_bytes());
        let v: serde_json::Value = serde_json::from_str(&s).unwrap();
        assert_eq!(v["t"], "o");
        assert_eq!(decode_b64(v["d"].as_str().unwrap()).unwrap(), "가\x1b[0m".as_bytes());
    }

    #[test]
    fn paste_without_text_is_null() {
        let v: serde_json::Value = serde_json::from_str(&paste(1, None)).unwrap();
        assert!(v["text"].is_null());
        let v: serde_json::Value = serde_json::from_str(&paste(1, Some("a\nb"))).unwrap();
        assert_eq!(v["text"], "a\nb");
    }

    #[test]
    fn only_web_links_open() {
        assert!(safe_url("https://claude.ai/oauth?x=1"));
        assert!(safe_url("HTTP://example.com"));
        assert!(!safe_url("file:///C:/Windows/System32/calc.exe"));
        assert!(!safe_url("ms-settings:"));
        assert!(!safe_url("https://a\nb"));
    }
}
