//! Starting Claude Code, Codex or agy directly in a pane (no shell in between).
//!
//! The program is looked up like Windows does (PATH, then PATHEXT), plus each tool's usual install folder for
//! the ones that are not on PATH (agy). Batch shims (`codex.cmd` from npm) run through `cmd.exe /d /s /c`;
//! PowerShell shims (`.ps1`) are skipped. `NOOK_AGENT_CMD_<NAME>` replaces the lookup (tests use fake agents).

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// What a pane runs.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Shell,
    Claude,
    Codex,
    Agy,
    Opencode,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Shell => "",
            Kind::Claude => "claude",
            Kind::Codex => "codex",
            Kind::Agy => "agy",
            Kind::Opencode => "opencode",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::Shell => "셸",
            Kind::Claude => "Claude Code",
            Kind::Codex => "Codex",
            Kind::Agy => "agy",
            Kind::Opencode => "OpenCode",
        }
    }

    pub fn override_var(self) -> &'static str {
        match self {
            Kind::Claude => "NOOK_AGENT_CMD_CLAUDE",
            Kind::Codex => "NOOK_AGENT_CMD_CODEX",
            Kind::Agy => "NOOK_AGENT_CMD_AGY",
            Kind::Opencode => "NOOK_AGENT_CMD_OPENCODE",
            Kind::Shell => "",
        }
    }

    /// Where the tool usually is when PATH does not have it.
    fn usual_dirs(self) -> Vec<PathBuf> {
        let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
        let mut v = Vec::new();
        match self {
            Kind::Claude => {
                v.extend(env("USERPROFILE").map(|p| p.join(".local").join("bin")));
                v.extend(env("APPDATA").map(|p| p.join("npm")));
            }
            Kind::Codex => v.extend(env("APPDATA").map(|p| p.join("npm"))),
            Kind::Agy => {
                v.extend(env("LOCALAPPDATA").map(|p| p.join("agy").join("bin")));
                v.extend(env("USERPROFILE").map(|p| p.join("AppData").join("Local").join("agy").join("bin")));
            }
            // npm's shim folder; its opencode.cmd only starts the native program in node_modules.
            Kind::Opencode => {
                if let Some(npm) = env("APPDATA").map(|p| p.join("npm")) {
                    v.push(npm.join("node_modules").join("opencode-ai").join("bin"));
                    v.push(npm);
                }
                v.extend(env("USERPROFILE").map(|p| p.join(".opencode").join("bin")));
                // winget's: its links, and the package's own folder (put on PATH only for programs started later:
                // a mine open since before the install still finds it).
                if let Some(w) = env("LOCALAPPDATA").map(|p| p.join("Microsoft").join("WinGet")) {
                    v.push(w.join("Links"));
                    v.extend(std::fs::read_dir(w.join("Packages")).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().contains(".OpenCode_")).map(|e| e.path()));
                }
            }
            Kind::Shell => {}
        }
        v
    }
}

/// Program extensions to try, native ones first (PATHEXT order kept within each group; never .ps1 or none).
fn extensions() -> Vec<String> {
    let pathext = std::env::var("PATHEXT").unwrap_or_default();
    let mut list: Vec<String> = pathext
        .split(';')
        .map(|e| e.trim().to_ascii_lowercase())
        .filter(|e| [".exe", ".com", ".cmd", ".bat"].contains(&e.as_str()))
        .collect();
    if list.is_empty() {
        list = [".exe", ".com", ".cmd", ".bat"].map(String::from).to_vec();
    }
    list.sort_by_key(|e| matches!(e.as_str(), ".cmd" | ".bat"));
    list.dedup();
    list
}

/// The first `<dir>\<name><ext>` that exists, trying every extension in a folder before the next folder.
pub fn find(name: &str, dirs: &[PathBuf], exts: &[String]) -> Option<PathBuf> {
    dirs.iter().find_map(|d| exts.iter().map(|e| d.join(format!("{name}{e}"))).find(|p| p.is_file()))
}

pub fn is_batch(path: &str) -> bool {
    let p = path.trim_matches('"').to_ascii_lowercase();
    p.ends_with(".cmd") || p.ends_with(".bat")
}

pub fn comspec() -> String {
    std::env::var("ComSpec").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
        format!("{root}\\System32\\cmd.exe")
    })
}

/// Always quoted: inside `cmd /s /c "…"` an unquoted `&`, `(` or `^` in a folder name would end the command.
fn quote(s: &str) -> String {
    if s.starts_with('"') { s.to_string() } else { format!("\"{s}\"") }
}

/// The program part of a command line: a quoted path (spaces allowed) or the first word.
fn first_token(line: &str) -> &str {
    let t = line.trim_start();
    if let Some(rest) = t.strip_prefix('"') {
        rest.find('"').map_or(rest, |end| &rest[..end])
    } else {
        t.split_whitespace().next().unwrap_or("")
    }
}

/// A batch file runs through cmd.exe; `/s` makes it strip exactly the outer quotes, so inner quotes survive.
fn through_cmd(line: &str) -> String {
    format!("{} /d /s /c \"{line}\"", quote(&comspec()))
}

/// The command line that starts `kind` (with its arguments as given), or a short message to show.
pub fn command_line(kind: Kind) -> Result<String, String> {
    command_line_with(kind, "")
}

/// `command_line` with `extra` arguments after the program's own (inside cmd's quotes for a batch file).
pub fn command_line_with(kind: Kind, extra: &str) -> Result<String, String> {
    if kind == Kind::Shell {
        return Err("셸은 agents로 시작하지 않습니다".into());
    }
    let join = |line: String| if extra.is_empty() { line } else { format!("{line} {extra}") };
    if let Some(o) = crate::paths::env(kind.override_var()) {
        let line = o.to_string_lossy().into_owned();
        return Ok(if is_batch(first_token(&line)) { through_cmd(&join(line)) } else { join(line) });
    }
    let shown = quote(&locate(kind)?.to_string_lossy());
    Ok(if is_batch(&shown) { through_cmd(&join(shown)) } else { join(shown) })
}

/// Where `kind`'s program is (PATH, then its usual folders), or a short message to show.
pub fn locate(kind: Kind) -> Result<PathBuf, String> {
    let mut dirs: Vec<PathBuf> =
        std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    dirs.extend(kind.usual_dirs());
    find(kind.name(), &dirs, &extensions()).ok_or_else(|| format!("{}를 찾을 수 없습니다", kind.label()))
}

/// True when `path` is one of the agent kinds' names (used for titles).
pub fn exe_kind(path: &Path) -> Option<Kind> {
    let stem = path.file_stem()?.to_string_lossy().to_ascii_lowercase();
    [Kind::Claude, Kind::Codex, Kind::Agy, Kind::Opencode].into_iter().find(|k| k.name() == stem)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nook-agents-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn finds_native_before_batch_and_never_ps1() {
        let a = tmp("a");
        let b = tmp("b");
        std::fs::write(a.join("codex.ps1"), "").unwrap();
        std::fs::write(a.join("codex.cmd"), "").unwrap();
        std::fs::write(b.join("codex.exe"), "").unwrap();
        let exts = [".exe", ".cmd"].map(String::from).to_vec();
        // The first folder wins; in it the batch shim, not the .ps1.
        assert_eq!(find("codex", &[a.clone(), b.clone()], &exts), Some(a.join("codex.cmd")));
        std::fs::write(a.join("codex.exe"), "").unwrap();
        assert_eq!(find("codex", &[a.clone(), b.clone()], &exts), Some(a.join("codex.exe")));
        assert_eq!(find("agy", &[a.clone(), b.clone()], &exts), None);
        let _ = std::fs::remove_dir_all(&a);
        let _ = std::fs::remove_dir_all(&b);
    }

    #[test]
    fn extensions_put_native_first() {
        let e = extensions();
        assert!(e.iter().position(|x| x == ".exe") < e.iter().position(|x| x == ".cmd"));
        assert!(!e.contains(&".ps1".to_string()));
    }

    #[test]
    fn program_paths_are_always_quoted() {
        // An `&` in a folder name stays inside the quotes cmd.exe keeps.
        assert_eq!(quote("D:\\R&D\\codex.cmd"), "\"D:\\R&D\\codex.cmd\"");
        assert!(through_cmd(&quote("D:\\R&D\\codex.cmd")).ends_with("/c \"\"D:\\R&D\\codex.cmd\"\""));
        assert_eq!(quote("\"C:\\x y\\a.exe\""), "\"C:\\x y\\a.exe\"");
        assert_eq!(first_token("\"D:\\Agent Tools\\codex.cmd\" --x"), "D:\\Agent Tools\\codex.cmd");
        assert!(is_batch(first_token("\"D:\\Agent Tools\\codex.cmd\" --x")));
        assert_eq!(first_token("node D:\\f.mjs claude"), "node");
    }

    #[test]
    fn batch_files_go_through_cmd() {
        let line = through_cmd("\"C:\\a b\\codex.cmd\"");
        assert!(line.contains(" /d /s /c \"\"C:\\a b\\codex.cmd\"\""), "{line}");
        assert!(is_batch("\"C:\\x\\codex.CMD\""));
        assert!(!is_batch("node"));
        assert_eq!(exe_kind(Path::new("C:\\x\\claude.exe")), Some(Kind::Claude));
        assert_eq!(exe_kind(Path::new("pwsh.exe")), None);
    }

    #[test]
    fn kinds_read_from_the_page() {
        let k: Kind = serde_json::from_str("\"codex\"").unwrap();
        assert_eq!(k, Kind::Codex);
        assert!(serde_json::from_str::<Kind>("\"vim\"").is_err());
        assert_eq!(serde_json::from_str::<Kind>("\"opencode\"").unwrap(), Kind::Opencode);
        assert_eq!(Kind::default(), Kind::Shell);
    }
}
