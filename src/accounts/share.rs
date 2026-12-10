//! Sharing the user's setup from a tool's default folder into an account folder, so every account works the same
//! and only the sign-in differs (the user's choice, 12/08).
//!
//! - Folders on a fixed list (skills, agents, plugins, projects with their memory, ...) become directory junctions
//!   to the default folder's, so there is one copy.
//! - Files are copied, not linked (editors and the tools replace files by renaming, which would break a link). A
//!   copy is refreshed only when the source changed since the last copy, so changes made in the account stay until
//!   then. Claude's `settings.json` is merged key by key the same way, so `/model` saved in an account survives.
//! - Claude's `CLAUDE.md` in the account only imports the default one (`@~/.claude/CLAUDE.md`).
//! - A new Claude account's `.claude.json` starts with the default one's `projects` (folder trust, allowed tools)
//!   and nothing else; sign-in data is never read, copied, linked or written.
//!
//! Anything already in the account folder that nook did not put there is left alone. Nothing is ever deleted except
//! an empty folder standing where a junction should go.

use super::{Vendor, folder_id, nested};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

const CLAUDE_DIRS: &[&str] =
    &["agents", "commands", "skills", "plugins", "projects", "hooks", "output-styles", "rules"];
const CLAUDE_FILES: &[&str] = &["settings.local.json", "keybindings.json"];
const CODEX_DIRS: &[&str] = &["prompts", "skills", "rules"];
const CODEX_FILES: &[&str] = &["config.toml", "AGENTS.md"];
/// Sign-in files: never touched, whatever the lists above say.
const NEVER: &[&str] = &[".credentials.json", "auth.json", "auth.json.lock", "auth.lock"];

const RECORD: &str = ".nook-sync.json";
const CLAUDE_MD_IMPORT: &str = "@~/.claude/CLAUDE.md\n";

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub linked: Vec<String>,
    pub synced: Vec<String>,
    /// Left alone because something not made by nook is there.
    pub kept: Vec<String>,
    pub errors: Vec<String>,
}

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct Record {
    #[serde(default)]
    files: BTreeMap<String, String>,
    #[serde(default)]
    settings_keys: BTreeMap<String, String>,
    /// settings.json has been merged at least once (an empty source object leaves `settings_keys` empty).
    #[serde(default)]
    settings_synced: bool,
}

/// Brings the account folder `target` up to date with `source` (the tool's default folder). Cheap when nothing
/// changed: a few metadata reads.
///
/// Only folders nook set up itself are touched: one holding nook's record file, or a missing or empty one (a new
/// account). A folder listed in Headroom's file that already has its own contents is left exactly as it is, and the
/// default folder (also when reached through another spelling or a junction) never is.
pub fn provision(vendor: Vendor, source: &Path, target: &Path) -> Report {
    let mut r = Report::default();
    if nested(source, target) {
        return r;
    }
    let record_path = target.join(RECORD);
    if !record_path.is_file() {
        let empty = !target.exists() || std::fs::read_dir(target).is_ok_and(|mut d| d.next().is_none());
        if !empty {
            r.kept.push("(mine이 만들지 않은 폴더)".into());
            return r;
        }
    }
    if let Err(e) = std::fs::create_dir_all(target) {
        r.errors.push(format!("{}: {e}", target.display()));
        return r;
    }
    let mut record: Record =
        std::fs::read_to_string(&record_path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    // Mark the folder as nook's before anything else lands in it.
    if !record_path.is_file() {
        let _ = write_atomic(&record_path, b"{}");
    }
    let (dirs, files) = match vendor {
        Vendor::Claude => (CLAUDE_DIRS, CLAUDE_FILES),
        Vendor::Codex => (CODEX_DIRS, CODEX_FILES),
    };
    for d in dirs {
        let s = source.join(d);
        if s.is_dir() {
            link_dir(&s, &target.join(d), d, &mut r);
        }
    }
    for f in files {
        if !NEVER.contains(f) {
            copy_file(&source.join(f), &target.join(f), f, &mut record, &mut r);
        }
    }
    if vendor == Vendor::Claude {
        claude_md(source, target, &mut r);
        merge_settings(&source.join("settings.json"), &target.join("settings.json"), &mut record, &mut r);
        // The default Claude folder keeps its .claude.json next to it (in the home folder).
        let claude_json = source.parent().unwrap_or(source).join(".claude.json");
        seed_claude_json(&claude_json, &target.join(".claude.json"), &mut r);
    }
    if let Ok(text) = serde_json::to_string_pretty(&record) {
        let _ = write_atomic(&record_path, text.as_bytes());
    }
    r
}

fn link_dir(source: &Path, link: &Path, name: &str, r: &mut Report) {
    match std::fs::symlink_metadata(link) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => {
            r.errors.push(format!("{name}: {e}"));
            return;
        }
        Ok(m) if m.file_type().is_symlink() => {
            let points_here =
                std::fs::read_link(link).is_ok_and(|t| folder_id(&strip_verbatim(&t)) == folder_id(source));
            if !points_here {
                r.kept.push(name.to_string());
            }
            return;
        }
        Ok(m) if m.is_dir() && std::fs::read_dir(link).is_ok_and(|mut d| d.next().is_none()) => {
            // An empty folder (the tool may create some on first start): replace it with the junction.
            if let Err(e) = std::fs::remove_dir(link) {
                r.errors.push(format!("{name}: {e}"));
                return;
            }
        }
        Ok(_) => {
            r.kept.push(name.to_string());
            return;
        }
    }
    match create_junction(link, source) {
        Ok(()) => r.linked.push(name.to_string()),
        Err(e) => r.errors.push(format!("{name}: {e}")),
    }
}

fn copy_file(source: &Path, target: &Path, name: &str, record: &mut Record, r: &mut Report) {
    let Ok(bytes) = std::fs::read(source) else { return };
    let digest = hash(&bytes);
    match (std::fs::symlink_metadata(target), record.files.get(name)) {
        // Not copied by nook (or a link): the account's own.
        (Ok(m), _) if m.file_type().is_symlink() => {
            r.kept.push(name.to_string());
            return;
        }
        (Ok(_), None) => {
            r.kept.push(name.to_string());
            return;
        }
        (Ok(_), Some(d)) if *d == digest => return,
        (Err(e), _) if e.kind() != io::ErrorKind::NotFound => {
            r.errors.push(format!("{name}: {e}"));
            return;
        }
        _ => {}
    }
    match write_atomic(target, &bytes) {
        Ok(()) => {
            record.files.insert(name.to_string(), digest);
            r.synced.push(name.to_string());
        }
        Err(e) => r.errors.push(format!("{name}: {e}")),
    }
}

fn claude_md(source: &Path, target: &Path, r: &mut Report) {
    if !source.join("CLAUDE.md").is_file() {
        return;
    }
    let t = target.join("CLAUDE.md");
    match std::fs::symlink_metadata(&t) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => match write_atomic(&t, CLAUDE_MD_IMPORT.as_bytes()) {
            Ok(()) => r.synced.push("CLAUDE.md".into()),
            Err(e) => r.errors.push(format!("CLAUDE.md: {e}")),
        },
        Err(e) => r.errors.push(format!("CLAUDE.md: {e}")),
        // Anything there that is not exactly the import line (a link, other text, unreadable) is the account's own.
        Ok(m) if !m.file_type().is_symlink() && std::fs::read(&t).is_ok_and(|b| b == CLAUDE_MD_IMPORT.as_bytes()) => {}
        Ok(_) => r.kept.push("CLAUDE.md".into()),
    }
}

/// Key by key: a key the default folder changed (or added, or removed) since the last sync is applied to the
/// account's copy; every other key keeps the account's value.
fn merge_settings(source: &Path, target: &Path, record: &mut Record, r: &mut Report) {
    let Some(src) = read_object(source) else { return };
    let digests: BTreeMap<String, String> =
        src.iter().map(|(k, v)| (k.clone(), hash(v.to_string().as_bytes()))).collect();
    if std::fs::symlink_metadata(target).is_ok_and(|m| m.file_type().is_symlink()) {
        r.kept.push("settings.json".into());
        return;
    }
    let merged = match std::fs::read_to_string(target) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => src.clone(),
        Err(_) => {
            // There but unreadable (locked, not UTF-8): never overwrite it.
            r.kept.push("settings.json".into());
            return;
        }
        Ok(text) => {
            let Some(mut cur) = serde_json::from_str::<Value>(&text).ok().and_then(|v| v.as_object().cloned()) else {
                r.kept.push("settings.json".into());
                return;
            };
            {
                // Before the first sync every source key counts as changed (the account's other keys stay).
                let last = if record.settings_synced { record.settings_keys.clone() } else { BTreeMap::new() };
                let keys: Vec<String> = digests.keys().chain(last.keys()).cloned().collect();
                for k in keys {
                    if last.get(&k) == digests.get(&k) {
                        continue;
                    }
                    match src.get(&k) {
                        Some(v) => {
                            cur.insert(k, v.clone());
                        }
                        None => {
                            cur.remove(&k);
                        }
                    }
                }
                cur
            }
        }
    };
    let unchanged = read_object(target).is_some_and(|t| t == merged);
    if !unchanged {
        let text = serde_json::to_string_pretty(&Value::Object(merged)).unwrap_or_default();
        if let Err(e) = write_atomic(target, text.as_bytes()) {
            r.errors.push(format!("settings.json: {e}"));
            return;
        }
        r.synced.push("settings.json".into());
    }
    record.settings_keys = digests;
    record.settings_synced = true;
}

/// A new account's `.claude.json` starts with only the default one's `projects` (trust and allowed tools per
/// folder). Written once; Claude Code owns the file after that.
fn seed_claude_json(source: &Path, target: &Path, r: &mut Report) {
    if target.exists() {
        return;
    }
    let projects = read_object(source).and_then(|o| o.get("projects").cloned()).unwrap_or(Value::Object(Map::new()));
    let mut seed = Map::new();
    seed.insert("projects".into(), projects);
    match write_atomic(target, Value::Object(seed).to_string().as_bytes()) {
        Ok(()) => r.synced.push(".claude.json (projects)".into()),
        Err(e) => r.errors.push(format!(".claude.json: {e}")),
    }
}

fn read_object(p: &Path) -> Option<Map<String, Value>> {
    serde_json::from_str::<Value>(&std::fs::read_to_string(p).ok()?).ok()?.as_object().cloned()
}

fn write_atomic(p: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = p.with_file_name(format!("{}.nook-tmp", p.file_name().and_then(|n| n.to_str()).unwrap_or("file")));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, p)
}

/// FNV-1a 64, hex. Only to notice changes, not for security.
fn hash(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

fn strip_verbatim(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    let s = s.strip_prefix(r"\\?\").or_else(|| s.strip_prefix(r"\??\")).unwrap_or(&s);
    PathBuf::from(s)
}

/// Creates a directory junction at `link` pointing to `target` (no administrator rights needed, unlike symbolic
/// links). `link` must not exist.
pub fn create_junction(link: &Path, target: &Path) -> io::Result<()> {
    use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;
    const FSCTL_SET_REPARSE_POINT: u32 = 0x0009_00A4;
    const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;

    let target = strip_verbatim(&std::fs::canonicalize(target)?);
    let target_s = target.to_string_lossy().trim_end_matches('\\').to_string();
    let substitute: Vec<u16> = format!(r"\??\{target_s}").encode_utf16().collect();
    let print: Vec<u16> = target_s.encode_utf16().collect();
    // REPARSE_DATA_BUFFER, mount point form.
    let path_bytes = (substitute.len() + 1 + print.len() + 1) * 2;
    let data_len = 8 + path_bytes;
    let mut buf: Vec<u8> = Vec::with_capacity(8 + data_len);
    buf.extend_from_slice(&IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes());
    buf.extend_from_slice(&(data_len as u16).to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes()); // substitute name offset
    buf.extend_from_slice(&((substitute.len() * 2) as u16).to_le_bytes());
    buf.extend_from_slice(&(((substitute.len() + 1) * 2) as u16).to_le_bytes()); // print name offset
    buf.extend_from_slice(&((print.len() * 2) as u16).to_le_bytes());
    for w in substitute.iter().chain(&[0]).chain(print.iter()).chain(&[0]) {
        buf.extend_from_slice(&w.to_le_bytes());
    }

    std::fs::create_dir(link)?;
    let wide: Vec<u16> = link.to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
    let result = unsafe {
        let h = CreateFileW(
            wide.as_ptr(),
            GENERIC_WRITE,
            0,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
            std::ptr::null_mut(),
        );
        if h == INVALID_HANDLE_VALUE {
            Err(io::Error::last_os_error())
        } else {
            let mut ret = 0u32;
            let ok = DeviceIoControl(
                h,
                FSCTL_SET_REPARSE_POINT,
                buf.as_ptr().cast(),
                buf.len() as u32,
                std::ptr::null_mut(),
                0,
                &mut ret,
                std::ptr::null_mut(),
            );
            let e = io::Error::last_os_error();
            CloseHandle(h);
            if ok == 0 { Err(e) } else { Ok(()) }
        }
    };
    if result.is_err() {
        let _ = std::fs::remove_dir(link);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tmp(PathBuf);
    impl Tmp {
        fn new(tag: &str) -> Tmp {
            let p = std::env::temp_dir().join(format!("nook-share-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Tmp(p)
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            // remove_dir_all does not follow junctions (it removes the link), so the sources survive.
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn setup(tag: &str) -> (Tmp, PathBuf, PathBuf) {
        let t = Tmp::new(tag);
        let src = t.0.join("src");
        let dst = t.0.join("acct");
        for d in ["skills", "projects/p/memory"] {
            std::fs::create_dir_all(src.join(d)).unwrap();
        }
        std::fs::write(src.join("projects/p/memory/MEMORY.md"), "memo").unwrap();
        std::fs::write(src.join("CLAUDE.md"), "rules").unwrap();
        std::fs::write(src.join(".credentials.json"), "{\"secret\":1}").unwrap();
        std::fs::write(src.join("settings.json"), r#"{"model":"a","statusLine":{"command":"x"}}"#).unwrap();
        std::fs::write(src.join("settings.local.json"), "{}").unwrap();
        (t, src, dst)
    }

    #[test]
    fn shares_folders_imports_claude_md_and_never_touches_sign_in() {
        let (_t, src, dst) = setup("a");
        let r = provision(Vendor::Claude, &src, &dst);
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        assert!(r.linked.contains(&"skills".to_string()) && r.linked.contains(&"projects".to_string()));
        assert_eq!(std::fs::read_to_string(dst.join("projects/p/memory/MEMORY.md")).unwrap(), "memo", "junction works");
        assert_eq!(std::fs::read_to_string(dst.join("CLAUDE.md")).unwrap(), CLAUDE_MD_IMPORT);
        assert!(!dst.join(".credentials.json").exists(), "sign-in data is never copied");
        assert!(dst.join("settings.local.json").is_file());
        // A second run changes nothing.
        let again = provision(Vendor::Claude, &src, &dst);
        assert_eq!(again, Report::default());
    }

    #[test]
    fn settings_merge_keeps_account_changes_and_applies_source_changes() {
        let (_t, src, dst) = setup("b");
        provision(Vendor::Claude, &src, &dst);
        // The account changes its model; the default folder changes its status line.
        std::fs::write(dst.join("settings.json"), r#"{"model":"mine","statusLine":{"command":"x"}}"#).unwrap();
        std::fs::write(src.join("settings.json"), r#"{"model":"a","statusLine":{"command":"y"},"new":1}"#).unwrap();
        provision(Vendor::Claude, &src, &dst);
        let v = read_object(&dst.join("settings.json")).unwrap();
        assert_eq!(v["model"], "mine", "account's own change kept");
        assert_eq!(v["statusLine"]["command"], "y", "source change applied");
        assert_eq!(v["new"], 1, "new source key added");
        // The source drops a key: it goes from the account too.
        std::fs::write(src.join("settings.json"), r#"{"model":"a","statusLine":{"command":"y"}}"#).unwrap();
        provision(Vendor::Claude, &src, &dst);
        assert!(read_object(&dst.join("settings.json")).unwrap().get("new").is_none());
    }

    #[test]
    fn user_owned_things_in_the_account_are_left_alone() {
        // A folder nook set up (its record is there) where the user later put things of their own.
        let (_t, src, dst) = setup("c");
        std::fs::create_dir_all(dst.join("skills/own")).unwrap();
        std::fs::write(dst.join(RECORD), "{}").unwrap();
        std::fs::write(dst.join("CLAUDE.md"), "account's own").unwrap();
        let r = provision(Vendor::Claude, &src, &dst);
        assert!(r.kept.contains(&"skills".to_string()) && r.kept.contains(&"CLAUDE.md".to_string()));
        assert!(dst.join("skills/own").is_dir());
        assert_eq!(std::fs::read_to_string(dst.join("CLAUDE.md")).unwrap(), "account's own");
    }

    #[test]
    fn copies_refresh_only_when_the_source_changes() {
        let t = Tmp::new("d");
        let (src, dst) = (t.0.join("src"), t.0.join("acct"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("config.toml"), "model = \"a\"\n").unwrap();
        std::fs::write(src.join("auth.json"), "{}").unwrap();
        provision(Vendor::Codex, &src, &dst);
        std::fs::write(dst.join("config.toml"), "model = \"a\"\n[projects.'D:\\x']\ntrust_level = \"trusted\"\n")
            .unwrap();
        provision(Vendor::Codex, &src, &dst);
        assert!(
            std::fs::read_to_string(dst.join("config.toml")).unwrap().contains("trusted"),
            "kept until the source changes"
        );
        std::fs::write(src.join("config.toml"), "model = \"b\"\n").unwrap();
        provision(Vendor::Codex, &src, &dst);
        assert_eq!(std::fs::read_to_string(dst.join("config.toml")).unwrap(), "model = \"b\"\n");
        assert!(!dst.join("auth.json").exists());
    }

    #[test]
    fn deleting_an_account_folder_does_not_reach_through_its_junctions() {
        // The 11/05 incident: deleting a folder that held junctions emptied their targets. Rust's remove_dir_all
        // removes a junction itself, not what it points to; this pins that down.
        let outside = Tmp::new("f-out");
        let t = Tmp::new("f");
        std::fs::create_dir_all(outside.0.join("skills")).unwrap();
        std::fs::write(outside.0.join("skills/keep.md"), "keep").unwrap();
        let acct = t.0.join("acct");
        std::fs::create_dir_all(&acct).unwrap();
        create_junction(&acct.join("skills"), &outside.0.join("skills")).unwrap();
        assert!(acct.join("skills/keep.md").is_file());
        std::fs::remove_dir_all(&acct).unwrap();
        assert!(!acct.exists());
        assert_eq!(std::fs::read_to_string(outside.0.join("skills/keep.md")).unwrap(), "keep");
    }

    #[test]
    fn a_listed_folder_with_its_own_contents_is_left_alone() {
        let (_t, src, dst) = setup("g");
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::write(dst.join("settings.json"), r#"{"model":"own"}"#).unwrap();
        std::fs::write(dst.join("settings.local.json"), "own").unwrap();
        let r = provision(Vendor::Claude, &src, &dst);
        assert!(r.linked.is_empty() && r.synced.is_empty(), "{r:?}");
        assert_eq!(std::fs::read_to_string(dst.join("settings.local.json")).unwrap(), "own");
        assert!(!dst.join(RECORD).exists());
    }

    #[test]
    fn an_empty_source_settings_object_still_keeps_account_changes() {
        let (_t, src, dst) = setup("h");
        std::fs::write(src.join("settings.json"), "{}").unwrap();
        provision(Vendor::Claude, &src, &dst);
        std::fs::write(dst.join("settings.json"), r#"{"model":"mine"}"#).unwrap();
        provision(Vendor::Claude, &src, &dst);
        assert_eq!(read_object(&dst.join("settings.json")).unwrap()["model"], "mine");
    }

    #[test]
    fn the_default_folder_is_not_provisioned_through_another_spelling() {
        let (t, src, _dst) = setup("i");
        // A junction to the source, and a "." spelling of it.
        let alias = t.0.join("alias");
        create_junction(&alias, &src).unwrap();
        assert_eq!(provision(Vendor::Claude, &src, &alias), Report::default());
        assert_eq!(provision(Vendor::Claude, &src, &src.join(".")), Report::default());
        assert!(!src.join(RECORD).exists());
        // Never inside it either.
        assert_eq!(provision(Vendor::Claude, &src, &src.join("skills")), Report::default());
    }

    #[test]
    fn the_default_folder_is_never_provisioned_into_itself() {
        let (_t, src, _dst) = setup("e");
        assert_eq!(provision(Vendor::Claude, &src, &src), Report::default());
        assert!(!src.join(RECORD).exists());
    }
}
