//! Where nook keeps its files: `NOOK_HOME` if set, otherwise a `data` folder next to nook.exe (portable, and
//! it keeps the webview's cache off the system drive when nook lives on another drive).

use std::path::PathBuf;

pub fn data_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("NOOK_HOME").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(p);
        // Fixed once here, so a relative NOOK_HOME never ends up in a shell's environment as a relative path.
        return std::path::absolute(&p).unwrap_or(p);
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("data")))
        .unwrap_or_else(|| PathBuf::from("data"))
}

/// A `NOOK_*` setting from the environment; an empty value counts as unset (test runners "clear" variables by
/// setting them to "").
pub fn env(name: &str) -> Option<std::ffi::OsString> {
    std::env::var_os(name).filter(|v| !v.is_empty())
}

/// WebView2's profile (cache, local storage).
pub fn webview_dir() -> PathBuf {
    data_dir().join("webview")
}

pub fn window_state_file() -> PathBuf {
    data_dir().join("window.json")
}

/// Windows' own curl.exe (System32), set to run without a window. nook has no HTTP library of its own.
pub fn curl() -> std::process::Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let root = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("C:\\Windows"));
    let mut c = std::process::Command::new(root.join("System32").join("curl.exe"));
    // -q (first): ignore the user's .curlrc, which could turn on redirects or a proxy behind nook's back.
    c.creation_flags(CREATE_NO_WINDOW).arg("-q");
    c
}
