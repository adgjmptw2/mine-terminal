//! Claude Code and Codex accounts: one config folder per account, selected per new tab through the tools' own
//! folder variables (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`). Each folder signs in once with the tool's own login.
//!
//! The list lives in Headroom's `accounts.toml` (`[[claude]]` / `[[codex]]` with `name` and `dir`), so Headroom
//! tracks the same accounts. Without the file each tool has its `default` folder (`~/.claude`, `~/.codex`).
//!
//! nook never reads, copies or writes credential files (`.credentials.json`, `auth.json`) and never switches
//! accounts on its own. A new account folder shares the user's setup from the default folder (see `share`).

pub mod share;

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Vendor {
    Claude,
    Codex,
}

impl Vendor {
    pub const ALL: [Vendor; 2] = [Vendor::Claude, Vendor::Codex];

    pub fn key(self) -> &'static str {
        match self {
            Vendor::Claude => "claude",
            Vendor::Codex => "codex",
        }
    }

    /// The variable that points the tool at a config folder.
    pub fn env_var(self) -> &'static str {
        match self {
            Vendor::Claude => "CLAUDE_CONFIG_DIR",
            Vendor::Codex => "CODEX_HOME",
        }
    }

    /// The folder the tool uses when the variable is not set.
    pub fn default_dir(self) -> PathBuf {
        match self {
            Vendor::Claude => home().join(".claude"),
            Vendor::Codex => home().join(".codex"),
        }
    }

    /// What a new account runs first to sign in (the tool's own login).
    pub fn login_command(self) -> &'static str {
        match self {
            Vendor::Claude => "claude",
            Vendor::Codex => "codex login",
        }
    }

    pub fn parse(s: &str) -> Option<Vendor> {
        match s {
            "claude" => Some(Vendor::Claude),
            "codex" => Some(Vendor::Codex),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Account {
    pub vendor: Vendor,
    pub name: String,
    pub dir: PathBuf,
    /// This is the tool's default folder: launched without the variable.
    pub is_default: bool,
}

pub fn home() -> PathBuf {
    std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

/// Headroom's data folder: `HEADROOM_HOME` or `%LOCALAPPDATA%\headroom` (same rule as Headroom).
pub fn headroom_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("HEADROOM_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(d);
    }
    std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join("AppData").join("Local"))
        .join("headroom")
}

pub fn accounts_file() -> PathBuf {
    headroom_dir().join("accounts.toml")
}

/// Where nook creates new account folders.
pub fn accounts_root() -> PathBuf {
    crate::paths::data_dir().join("accounts")
}

/// `~` at the start means the home folder (as in Headroom's file).
pub fn expand(s: &str) -> PathBuf {
    let s = s.trim();
    if s == "~" {
        return home();
    }
    match s.strip_prefix("~/").or_else(|| s.strip_prefix("~\\")) {
        Some(rest) => home().join(rest),
        None => PathBuf::from(s),
    }
}

/// True if `a` and `b` are the same folder, also through junctions, short names or `.` segments (a folder not made
/// yet is resolved through the deepest part of it that exists).
pub fn same_folder(a: &Path, b: &Path) -> bool {
    resolved_id(a) == resolved_id(b)
}

/// True if one folder is inside the other (or they are the same), also through junctions and other spellings, and
/// for a folder not made yet (its deepest existing part resolved).
pub fn nested(a: &Path, b: &Path) -> bool {
    let (x, y) = (resolved_id(a), resolved_id(b));
    x == y || x.starts_with(&format!("{y}\\")) || y.starts_with(&format!("{x}\\"))
}

/// `folder_id` of `p` resolved on disk: `.`/`..` removed, the deepest part that exists resolved (junctions, short
/// names, case), the rest appended as written; Windows' `\\?\` form taken off (it never matches a plain path).
fn resolved_id(p: &Path) -> String {
    let abs = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    let mut cur: &Path = &abs;
    loop {
        if let Ok(c) = std::fs::canonicalize(cur) {
            let mut out = plain_path(&c);
            for part in rest.iter().rev() {
                out.push(part);
            }
            return folder_id(&out);
        }
        match (cur.parent(), cur.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_os_string());
                cur = parent;
            }
            _ => return folder_id(&abs),
        }
    }
}

/// A path without Windows' `\\?\` (or `\\?\UNC\`) prefix.
pub(crate) fn plain_path(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{unc}"));
    }
    PathBuf::from(s.strip_prefix(r"\\?\").or_else(|| s.strip_prefix(r"\??\")).unwrap_or(&s))
}

/// Headroom's id for a folder: absolute, backslashes, no trailing separator, lower case.
pub fn folder_id(p: &Path) -> String {
    let abs =
        if p.is_relative() { std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf()) } else { p.to_path_buf() };
    abs.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

/// The accounts in `text` (Headroom's accounts.toml), or each vendor's default when it lists none.
pub fn parse(text: Option<&str>) -> Result<Vec<Account>, String> {
    let table: toml::Table = match text {
        Some(t) => t.parse().map_err(|e: toml::de::Error| e.to_string().lines().next().unwrap_or("").to_string())?,
        None => toml::Table::new(),
    };
    let mut out = Vec::new();
    for v in Vendor::ALL {
        let default_dir = v.default_dir();
        let mut found = false;
        if let Some(toml::Value::Array(list)) = table.get(v.key()) {
            for item in list {
                let (Some(name), Some(dir)) =
                    (item.get("name").and_then(|x| x.as_str()), item.get("dir").and_then(|x| x.as_str()))
                else {
                    continue;
                };
                let dir = expand(dir);
                // A relative folder would mean something else in every shell's working folder: not used.
                if dir.is_relative() {
                    continue;
                }
                let is_default = same_folder(&dir, &default_dir);
                out.push(Account { vendor: v, name: name.trim().to_string(), dir, is_default });
                found = true;
            }
        }
        if !found {
            out.push(Account { vendor: v, name: "default".into(), dir: v.default_dir(), is_default: true });
        }
    }
    Ok(out)
}

pub fn list() -> Result<Vec<Account>, String> {
    let file = accounts_file();
    match std::fs::read_to_string(&file) {
        Ok(t) => parse(Some(&t)).map_err(|e| format!("{}: {e}", file.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => parse(None),
        // Locked, unreadable or not UTF-8: say so rather than act as if there were no accounts.
        Err(e) => Err(format!("{}: {e}", file.display())),
    }
}

/// A name for a new account must be short, printable and not taken.
pub fn check_name(existing: &[Account], vendor: Vendor, name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("이름이 비었습니다".into());
    }
    if name.chars().count() > 40 {
        return Err("이름은 40자까지".into());
    }
    if name.chars().any(|c| c.is_control() || matches!(c, '"' | '\\')) {
        return Err("이름에 쓸 수 없는 글자가 있습니다".into());
    }
    if existing.iter().any(|a| a.vendor == vendor && a.name.eq_ignore_ascii_case(name)) {
        return Err("같은 이름이 이미 있습니다".into());
    }
    Ok(name.to_string())
}

/// A folder name from the account name: ASCII letters and digits kept, anything else as `-`, made unique.
pub fn folder_for(root: &Path, vendor: Vendor, name: &str) -> PathBuf {
    let mut slug: String =
        name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    slug = slug.split('-').filter(|s| !s.is_empty()).collect::<Vec<_>>().join("-");
    if slug.is_empty() {
        slug = "account".into();
    }
    let base = format!("{}-{slug}", vendor.key());
    let mut dir = root.join(&base);
    let mut n = 2;
    while dir.exists() {
        dir = root.join(format!("{base}-{n}"));
        n += 1;
    }
    dir
}

/// Adds `[[vendor]] name/dir` to accounts.toml text. If the vendor had no entries, the default folder is added
/// first as `default` so the account used until now stays listed (Headroom does the same).
pub fn add_entry(text: Option<&str>, vendor: Vendor, name: &str, dir: &Path) -> Result<String, String> {
    let mut table: toml::Table = match text {
        Some(t) => t.parse().map_err(|e: toml::de::Error| e.to_string())?,
        None => toml::Table::new(),
    };
    let mut list = match table.remove(vendor.key()) {
        Some(toml::Value::Array(a)) => a,
        Some(_) => return Err(format!("[[{}]] 모양이 아닙니다", vendor.key())),
        None => Vec::new(),
    };
    let entry = |name: &str, dir: &Path| {
        let mut t = toml::Table::new();
        t.insert("name".into(), toml::Value::String(name.into()));
        t.insert("dir".into(), toml::Value::String(dir.display().to_string()));
        toml::Value::Table(t)
    };
    if list.is_empty() {
        list.push(entry("default", &vendor.default_dir()));
    }
    let id = folder_id(dir);
    if list.iter().any(|e| e.get("dir").and_then(|d| d.as_str()).is_some_and(|d| folder_id(&expand(d)) == id)) {
        return Err("이 폴더는 이미 목록에 있습니다".into());
    }
    list.push(entry(name, dir));
    table.insert(vendor.key().into(), toml::Value::Array(list));
    toml::to_string(&table).map_err(|e| e.to_string())
}

/// Creates the folder for a new account, shares the user's setup into it and lists it in accounts.toml.
pub fn add(vendor: Vendor, name: &str) -> Result<Account, String> {
    let existing = list()?;
    let name = check_name(&existing, vendor, name)?;
    let root = accounts_root();
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let dir = folder_for(&root, vendor, &name);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = accounts_file();
    // Only a missing file counts as empty; any other read error must not lead to replacing the file.
    let text = match std::fs::read_to_string(&file) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            let _ = std::fs::remove_dir(&dir);
            return Err(format!("{}: {e}", file.display()));
        }
    };
    let new_text = match add_entry(text.as_deref(), vendor, &name, &dir) {
        Ok(t) => t,
        Err(e) => {
            let _ = std::fs::remove_dir(&dir);
            return Err(e);
        }
    };
    // Check the result reads back before replacing the file.
    parse(Some(&new_text))?;
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let tmp = file.with_extension("toml.nook-tmp");
    std::fs::write(&tmp, &new_text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &file).map_err(|e| e.to_string())?;
    let report = share::provision(vendor, &vendor.default_dir(), &dir);
    if let Some(e) = report.errors.first() {
        crate::app::log(&format!("account {name}: {e}"));
    }
    Ok(Account { vendor, name, dir, is_default: false })
}

/// Which account new tabs use, per vendor (by name). Kept in nook's data folder.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selected {
    #[serde(default)]
    pub claude: Option<String>,
    #[serde(default)]
    pub codex: Option<String>,
}

impl Selected {
    pub fn get(&self, v: Vendor) -> Option<&str> {
        match v {
            Vendor::Claude => self.claude.as_deref(),
            Vendor::Codex => self.codex.as_deref(),
        }
    }

    pub fn set(&mut self, v: Vendor, name: Option<String>) {
        match v {
            Vendor::Claude => self.claude = name,
            Vendor::Codex => self.codex = name,
        }
    }
}

pub fn selected_file() -> PathBuf {
    crate::paths::data_dir().join("accounts.json")
}

pub fn load_selected() -> Selected {
    std::fs::read_to_string(selected_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn save_selected(s: &Selected) {
    let f = selected_file();
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(f, serde_json::to_vec_pretty(s).unwrap_or_default());
}

/// The selected account for `v`, falling back to the default one (or the first listed).
pub fn resolve<'a>(accounts: &'a [Account], sel: &Selected, v: Vendor) -> Option<&'a Account> {
    let of_v = || accounts.iter().filter(move |a| a.vendor == v);
    sel.get(v)
        .and_then(|n| of_v().find(|a| a.name == n))
        .or_else(|| of_v().find(|a| a.is_default))
        .or_else(|| of_v().next())
}

/// nook's environment with each vendor's folder variable set for the chosen accounts (removed for a default
/// folder, so the tool uses its own default exactly as outside nook).
pub fn launch_env(base: impl Iterator<Item = (String, String)>, chosen: &[&Account]) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> =
        base.filter(|(k, _)| !chosen.iter().any(|a| k.eq_ignore_ascii_case(a.vendor.env_var()))).collect();
    for a in chosen {
        if !a.is_default {
            env.push((a.vendor.env_var().to_string(), a.dir.display().to_string()));
        }
    }
    env
}

/// Open PowerShell tabs follow the account picked later (user 12/11: switching at the top right should work like
/// logging in again, not only for new tabs). Each workspace has a small file with the folder variable each tool
/// should use; a command-lookup hook mine installs when a PowerShell tab starts (`SHELL_SETUP`) applies it right
/// before `claude` or `codex` runs. A program already running keeps the account it started with.
pub const LIVE_VAR: &str = "MINE_ACCOUNTS";

/// `data\accounts\live\<workspace>.json`, the id spelled so that different ids never share a file on Windows'
/// case-insensitive disk: a capital becomes `^` + the letter, anything but a lowercase letter, digit or `-` becomes
/// `~` + its code (Astra 12/12: `Team`/`team`, and a hash had collisions).
pub fn live_file(ws: &str) -> PathBuf {
    let mut name = String::new();
    for c in ws.chars() {
        match c {
            'a'..='z' | '0'..='9' | '-' => name.push(c),
            'A'..='Z' => {
                name.push('^');
                name.push(c.to_ascii_lowercase());
            }
            _ => name.push_str(&format!("~{:x}~", c as u32)),
        }
    }
    if name.is_empty() {
        name.push('~');
    }
    crate::paths::data_dir().join("accounts").join("live").join(format!("{name}.json"))
}

/// Records in the workspace's file the variable each of `chosen` sets: its folder, or "" for the tool's default
/// folder (the variable removed). Other tools' entries stay. Written whole and renamed, so a shell never reads half.
pub fn write_live(path: &Path, chosen: &[&Account]) -> std::io::Result<()> {
    // A file that cannot be read now (held by a shell) is not an empty one: its other tool's entry must stay.
    let mut tries = 0;
    let text = loop {
        match std::fs::read_to_string(path) {
            Ok(t) => break t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break String::new(),
            Err(_) if tries < 10 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(e) => return Err(e),
        }
    };
    // A byte-order mark (the file saved by an editor) is not a reason to drop the other tool's entry.
    let mut map: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap_or_default();
    for a in chosen {
        let dir = if a.is_default { String::new() } else { a.dir.display().to_string() };
        map.insert(a.vendor.env_var().to_string(), serde_json::Value::String(dir));
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::Value::Object(map).to_string())?;
    // A shell reading the file at that moment holds it open without delete sharing: try again shortly.
    let mut tries = 0;
    loop {
        match std::fs::rename(&tmp, path) {
            Err(_) if tries < 10 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            r => return r,
        }
    }
}

/// Run at the start of every PowerShell tab (`-NoExit -Command`, after the user's profile). It hooks PowerShell's
/// command lookup (`PreCommandLookupAction`, chained after one the profile set): when the name being looked up is
/// `claude` or `codex` (also `claude.exe`, a path, or an alias of that name), the folder variable is taken from the
/// workspace's file (`MINE_ACCOUNTS`; a tool missing from it keeps what the tab has) before PowerShell finds and runs
/// the command itself. Nothing wraps the program, so arguments, pipelines, `$?` and exit codes are the program's
/// own (Astra 12/12: a wrapper function changed all four), and the user's own alias or function still runs. The
/// prompt and PSReadLine are left alone (see shell.rs). Single quotes only: it goes through a command line.
pub const SHELL_SETUP: &str = concat!(
    "function global:__mine_env { param($v) $f = $env:MINE_ACCOUNTS; ",
    "if (-not $f -or -not (Test-Path -LiteralPath $f)) { return }; ",
    "try { $j = Get-Content -LiteralPath $f -Raw -Encoding UTF8 | ConvertFrom-Json } catch { return }; ",
    "$p = $j.PSObject.Properties[$v]; if (-not $p) { return }; ",
    "if ($p.Value) { Set-Item -LiteralPath ('env:' + $v) -Value $p.Value } ",
    "else { Remove-Item -LiteralPath ('env:' + $v) -ErrorAction SilentlyContinue } }; ",
    "$global:__mine_prev = $ExecutionContext.InvokeCommand.PreCommandLookupAction; ",
    "$ExecutionContext.InvokeCommand.PreCommandLookupAction = { param($n, $e) ",
    "try { $b = [IO.Path]::GetFileName($n) } catch { $b = '' }; ",
    "if ($b -match '^claude(\\.(exe|cmd|bat|ps1|com))?$') { __mine_env 'CLAUDE_CONFIG_DIR' } ",
    "elseif ($b -match '^codex(\\.(exe|cmd|bat|ps1|com))?$') { __mine_env 'CODEX_HOME' }; ",
    "if ($global:__mine_prev) { $global:__mine_prev.Invoke($n, $e) } }",
);

/// Variables that make the tools ignore the folder login altogether (worth a warning).
pub fn overriding_keys(env: impl Iterator<Item = (String, String)>) -> Vec<String> {
    const KEYS: [&str; 4] = ["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "CLAUDE_CODE_OAUTH_TOKEN", "OPENAI_API_KEY"];
    let mut out: Vec<String> =
        env.filter(|(k, v)| !v.is_empty() && KEYS.iter().any(|x| k.eq_ignore_ascii_case(x))).map(|(k, _)| k).collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_file_keeps_other_tools_and_writes_default_as_empty() {
        let dir = std::env::temp_dir().join(format!("mine-live-{}", std::process::id()));
        let path = dir.join("ws.json");
        let _ = std::fs::remove_dir_all(&dir);
        let work = Account { vendor: Vendor::Claude, name: "w".into(), dir: PathBuf::from("D:/acc/claude-w"), is_default: false };
        let codex = Account { vendor: Vendor::Codex, name: "default".into(), dir: PathBuf::from("C:/u/.codex"), is_default: true };
        write_live(&path, &[&work, &codex]).unwrap();
        let def = Account { vendor: Vendor::Claude, name: "default".into(), dir: PathBuf::from("C:/u/.claude"), is_default: true };
        write_live(&path, &[&def]).unwrap();
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(v["CLAUDE_CONFIG_DIR"], "", "default folder: variable removed");
        assert_eq!(v["CODEX_HOME"], "", "codex entry kept");
        assert!(!path.with_extension("tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(live_file("a/b").file_name().unwrap().to_string_lossy(), "a~2f~b.json");
    }

    #[test]
    fn live_files_differ_by_case() {
        let name = |s: &str| live_file(s).file_name().unwrap().to_string_lossy().to_lowercase();
        // Compared lowercased: what Windows would treat as the same file.
        assert_ne!(name("Team"), name("team"));
        assert_ne!(name("AbcDEFgHiJklMNo"), name("ABcdeFGhijklmNO"));
        assert_ne!(name("a/b"), name("a_b"));
        assert_eq!(name("ws-1"), "ws-1.json");
    }

    #[test]
    fn shell_setup_has_no_double_quotes() {
        assert!(!SHELL_SETUP.contains('"'), "it is passed inside a quoted command-line argument");
    }

    #[test]
    fn missing_file_means_one_default_each() {
        let a = parse(None).unwrap();
        assert_eq!(a.len(), 2);
        assert!(a.iter().all(|x| x.is_default && x.name == "default"));
    }

    #[test]
    fn reads_folders_and_marks_the_default() {
        let a = parse(Some(
            "[[claude]]\nname = \"default\"\ndir = \"~/.claude\"\n[[claude]]\nname = \"업무\"\ndir = \"D:/acc/claude-work\"\n\
             [agy]\nenabled = true\n",
        ))
        .unwrap();
        let claude: Vec<_> = a.iter().filter(|x| x.vendor == Vendor::Claude).collect();
        assert_eq!(claude.len(), 2);
        assert!(claude[0].is_default);
        assert_eq!(claude[1].name, "업무");
        assert!(!claude[1].is_default);
        assert_eq!(a.iter().filter(|x| x.vendor == Vendor::Codex).count(), 1, "codex falls back to its default");
    }

    #[test]
    fn adding_keeps_other_sections_and_lists_the_old_default_first() {
        let text = "[agy]\nenabled = true\n\n[[account]]\nvendor = \"claude\"\nid = \"id:a\"\nname = \"x\"\n";
        let out = add_entry(Some(text), Vendor::Claude, "업무", Path::new("D:/acc/claude-work")).unwrap();
        let a = parse(Some(&out)).unwrap();
        let claude: Vec<_> = a.iter().filter(|x| x.vendor == Vendor::Claude).map(|x| x.name.as_str()).collect();
        assert_eq!(claude, ["default", "업무"]);
        let t: toml::Table = out.parse().unwrap();
        assert!(t.contains_key("agy") && t.contains_key("account"));
        assert!(add_entry(Some(&out), Vendor::Claude, "again", Path::new("d:\\acc\\CLAUDE-WORK\\")).is_err());
    }

    #[test]
    fn names_are_checked() {
        let a = parse(None).unwrap();
        assert!(check_name(&a, Vendor::Claude, "  ").is_err());
        assert!(check_name(&a, Vendor::Claude, "DEFAULT").is_err());
        assert!(check_name(&a, Vendor::Claude, "a\u{7}").is_err());
        assert_eq!(check_name(&a, Vendor::Claude, " 업무 ").unwrap(), "업무");
    }

    #[test]
    fn folder_names_are_ascii_and_unique() {
        let root = std::env::temp_dir().join(format!("nook-acc-{}", std::process::id()));
        std::fs::create_dir_all(root.join("claude-work")).unwrap();
        assert_eq!(folder_for(&root, Vendor::Claude, "Work"), root.join("claude-work-2"));
        assert_eq!(folder_for(&root, Vendor::Codex, "업무 2"), root.join("codex-2"));
        assert_eq!(folder_for(&root, Vendor::Codex, "업무"), root.join("codex-account"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn launch_env_sets_or_clears_the_folder_variable() {
        let def = Account {
            vendor: Vendor::Claude,
            name: "default".into(),
            dir: Vendor::Claude.default_dir(),
            is_default: true,
        };
        let work = Account {
            vendor: Vendor::Codex,
            name: "w".into(),
            dir: PathBuf::from("D:/acc/codex-w"),
            is_default: false,
        };
        let base = vec![("Path".to_string(), "x".to_string()), ("claude_config_dir".to_string(), "old".to_string())];
        let env = launch_env(base.into_iter(), &[&def, &work]);
        assert!(env.iter().all(|(k, _)| !k.eq_ignore_ascii_case("CLAUDE_CONFIG_DIR")), "default: variable removed");
        assert!(env.contains(&("CODEX_HOME".to_string(), "D:/acc/codex-w".to_string())));
        assert!(env.contains(&("Path".to_string(), "x".to_string())));
    }

    #[test]
    fn resolve_falls_back_to_default() {
        let a =
            parse(Some("[[codex]]\nname = \"default\"\ndir = \"~/.codex\"\n[[codex]]\nname = \"b\"\ndir = \"D:/b\"\n"))
                .unwrap();
        let mut s = Selected::default();
        assert_eq!(resolve(&a, &s, Vendor::Codex).unwrap().name, "default");
        s.set(Vendor::Codex, Some("b".into()));
        assert_eq!(resolve(&a, &s, Vendor::Codex).unwrap().name, "b");
        s.set(Vendor::Codex, Some("gone".into()));
        assert_eq!(resolve(&a, &s, Vendor::Codex).unwrap().name, "default");
    }

    #[test]
    fn overriding_keys_are_found_without_values() {
        let env = vec![("ANTHROPIC_API_KEY".to_string(), "sk-x".to_string()), ("OPENAI_API_KEY".into(), "".into())];
        assert_eq!(overriding_keys(env.into_iter()), vec!["ANTHROPIC_API_KEY".to_string()]);
    }
}
