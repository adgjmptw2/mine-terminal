//! Which shell a new tab runs, and where it starts.
//!
//! PowerShell 7 (`pwsh.exe`) if it is installed, otherwise Windows PowerShell. Started plainly with `-NoLogo`:
//! nook never wraps the prompt or adds PSReadLine handlers (that is what made Aynx's input line drift).

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shell {
    pub program: PathBuf,
    pub args: Vec<String>,
}

impl Shell {
    pub fn command_line(&self) -> String {
        let mut s = quote(&self.program.to_string_lossy());
        for a in &self.args {
            s.push(' ');
            s.push_str(&quote(a));
        }
        s
    }
}

/// Finds the default shell, looking through PATH and the usual install folders.
pub fn default_shell() -> Shell {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let program_files = std::env::var_os("ProgramFiles").map(PathBuf::from);
    let system_root = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let found = find_in(&path, "pwsh.exe")
        .or_else(|| program_files.map(|p| p.join(r"PowerShell\7\pwsh.exe")).filter(|p| p.is_file()))
        .or_else(|| Some(system_root.join(r"System32\WindowsPowerShell\v1.0\powershell.exe")).filter(|p| p.is_file()))
        .unwrap_or_else(|| PathBuf::from("powershell.exe"));
    Shell { program: found, args: vec!["-NoLogo".into()] }
}

/// The folder new tabs start in: the user's home.
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").map(PathBuf::from).filter(|p| p.is_dir())
}

fn find_in(path: &std::ffi::OsStr, exe: &str) -> Option<PathBuf> {
    std::env::split_paths(path).map(|d| d.join(exe)).find(|p| p.is_file())
}

/// Quotes one command-line argument the way CommandLineToArgvW reads it back.
pub fn quote(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_string();
    }
    let mut out = String::from('"');
    let mut backslashes = 0usize;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

/// True if `p` names a PowerShell executable (used to pick the drift test's prompt pattern).
pub fn is_powershell(p: &Path) -> bool {
    p.file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .is_some_and(|n| n == "pwsh.exe" || n == "powershell.exe")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting_matches_commandlinetoargv_rules() {
        assert_eq!(quote("plain"), "plain");
        assert_eq!(quote(r"C:\Program Files\PowerShell\7\pwsh.exe"), r#""C:\Program Files\PowerShell\7\pwsh.exe""#);
        assert_eq!(quote(r#"a"b"#), r#""a\"b""#);
        assert_eq!(quote(r"ends\ "), r#""ends\ ""#);
        assert_eq!(quote(r"dir with\"), r#""dir with\\""#);
        assert_eq!(quote(""), r#""""#);
    }

    #[test]
    fn command_line_quotes_program_and_args() {
        let s = Shell { program: PathBuf::from(r"C:\Program Files\x\pwsh.exe"), args: vec!["-NoLogo".into()] };
        assert_eq!(s.command_line(), r#""C:\Program Files\x\pwsh.exe" -NoLogo"#);
    }

    #[test]
    fn default_shell_is_powershell() {
        assert!(is_powershell(&default_shell().program));
    }
}
