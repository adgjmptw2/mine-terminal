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
    // Looked at once (a second look could see it mid-rename and take the folder for a new one).
    let has_record = record_path.is_file();
    if !has_record {
        // Empty but for nook's own temp files (a write that could not finish): still new.
        let empty = !target.exists()
            || std::fs::read_dir(target).is_ok_and(|d| d.flatten().all(|e| e.file_name().to_string_lossy().ends_with(".nook-tmp")));
        if !empty {
            r.kept.push("(mine이 만들지 않은 폴더)".into());
            return r;
        }
    }
    // A record that is there but cannot be read now (locked, damaged): nothing is done this time. Read as empty, every
    // key and file would count as never synced and the account's own values would be written over.
    let (mut record, record_text): (Record, Option<String>) = if has_record {
        match std::fs::read_to_string(&record_path).ok().and_then(|t| serde_json::from_str(&t).ok().map(|r| (r, t))) {
            Some((rec, text)) => (rec, Some(text)),
            None => {
                r.errors.push(format!("{RECORD}: 읽지 못함"));
                return r;
            }
        }
    } else {
        (Record::default(), None)
    };
    if let Err(e) = std::fs::create_dir_all(target) {
        r.errors.push(format!("{}: {e}", target.display()));
        return r;
    }
    // Mark the folder as nook's before anything else lands in it.
    if record_text.is_none()
        && let Err(e) = write_atomic(&record_path, b"{}")
    {
        r.errors.push(format!("{RECORD}: {e}"));
        return r;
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
    // Written only when it changed (a tab start that synced nothing writes nothing).
    if let Ok(text) = serde_json::to_string_pretty(&record)
        && record_text.as_deref() != Some(text.as_str())
        && let Err(e) = write_atomic(&record_path, text.as_bytes())
    {
        r.errors.push(format!("{RECORD}: {e}"));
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
        // The source changed, and so did the account's copy since nook wrote it: the account's own now (kept, and no
        // longer synced).
        (Ok(_), Some(d)) if std::fs::read(target).map_or(true, |t| hash(&t) != *d) => {
            record.files.remove(name);
            r.kept.push(name.to_string());
            return;
        }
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
/// account's copy, unless the account changed that key itself since (then its value stays, a `/model` or a
/// permission list of its own); every other key keeps the account's value.
fn merge_settings(source: &Path, target: &Path, record: &mut Record, r: &mut Report) {
    let Some(src) = read_object(source) else { return };
    let digests: BTreeMap<String, String> =
        src.iter().map(|(k, v)| (k.clone(), hash(v.to_string().as_bytes()))).collect();
    if std::fs::symlink_metadata(target).is_ok_and(|m| m.file_type().is_symlink()) {
        r.kept.push("settings.json".into());
        return;
    }
    let mut changed = false;
    let merged = match std::fs::read_to_string(target) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            changed = true;
            src.clone()
        }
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
                    // The account's own: synced before and its value is not what was written then; or never synced and
                    // the account set it itself (before the default folder had it, or to something else).
                    let own = match last.get(&k) {
                        Some(d) => cur.get(&k).map(|v| hash(v.to_string().as_bytes())).as_ref() != Some(d),
                        None => cur.get(&k).is_some_and(|v| src.get(&k) != Some(v)),
                    };
                    if own {
                        continue;
                    }
                    match src.get(&k) {
                        Some(v) => {
                            if cur.get(&k) != Some(v) {
                                cur.insert(k, v.clone());
                                changed = true;
                            }
                        }
                        None => {
                            changed |= cur.remove(&k).is_some();
                        }
                    }
                }
                cur
            }
        }
    };
    // Written only when the merge changed something (never a second read that could be the tool's newer file).
    if changed {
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
    if std::fs::symlink_metadata(target).is_ok() {
        return;
    }
    let projects = read_object(source).and_then(|o| o.get("projects").cloned()).unwrap_or(Value::Object(Map::new()));
    let mut seed = Map::new();
    seed.insert("projects".into(), projects);
    // Written whole aside, then moved in only if still not there (the tool may have written its own meanwhile: never
    // replaced, and never seen half-written).
    let made = write_beside(target, Value::Object(seed).to_string().as_bytes()).and_then(|tmp| {
        let moved = move_no_replace(&tmp, target);
        if moved.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        moved
    });
    match made {
        Ok(()) => r.synced.push(".claude.json (projects)".into()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => r.errors.push(format!(".claude.json: {e}")),
    }
}

fn read_object(p: &Path) -> Option<Map<String, Value>> {
    serde_json::from_str::<Value>(&std::fs::read_to_string(p).ok()?).ok()?.as_object().cloned()
}

pub(crate) fn write_atomic(p: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = write_beside(p, bytes)?;
    std::fs::rename(&tmp, p).inspect_err(|_| {
        // Not left behind (it would make a new folder look like someone else's).
        let _ = std::fs::remove_file(&tmp);
    })
}

/// `bytes` in a temp file next to `p` with a name of its own (another mine provisioning the same folder at once must
/// not write into it); its path.
fn write_beside(p: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = p.with_file_name(format!("{}.{}-{n}.nook-tmp", p.file_name().and_then(|n| n.to_str()).unwrap_or("file"), std::process::id()));
    std::fs::write(&tmp, bytes).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    Ok(tmp)
}

/// Moves `from` to `to` unless `to` exists (then AlreadyExists), in one step.
fn move_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    let wide = |p: &Path| p.as_os_str().encode_wide().chain(std::iter::once(0)).collect::<Vec<u16>>();
    // No MOVEFILE_REPLACE_EXISTING: an existing target makes it fail.
    if unsafe { MoveFileExW(wide(from).as_ptr(), wide(to).as_ptr(), 0) } != 0 {
        return Ok(());
    }
    let e = io::Error::last_os_error();
    // ERROR_FILE_EXISTS / ERROR_ALREADY_EXISTS
    if matches!(e.raw_os_error(), Some(80) | Some(183)) { Err(io::Error::new(io::ErrorKind::AlreadyExists, e)) } else { Err(e) }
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
    fn copies_refresh_only_when_the_source_changes_and_the_account_did_not() {
        let t = Tmp::new("d");
        let (src, dst) = (t.0.join("src"), t.0.join("acct"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("config.toml"), "model = \"a\"\n").unwrap();
        std::fs::write(src.join("AGENTS.md"), "v1").unwrap();
        std::fs::write(src.join("auth.json"), "{}").unwrap();
        provision(Vendor::Codex, &src, &dst);
        // The account's own edit (Codex trusting a folder there) stays, also when the source changes later; that file
        // is the account's from then on.
        std::fs::write(dst.join("config.toml"), "model = \"a\"\n[projects.'D:\\x']\ntrust_level = \"trusted\"\n")
            .unwrap();
        std::fs::write(src.join("config.toml"), "model = \"b\"\n").unwrap();
        let r = provision(Vendor::Codex, &src, &dst);
        assert!(r.kept.contains(&"config.toml".to_string()));
        assert!(std::fs::read_to_string(dst.join("config.toml")).unwrap().contains("trusted"), "the account's edit is kept");
        // A copy the account left alone follows the source.
        std::fs::write(src.join("AGENTS.md"), "v2").unwrap();
        provision(Vendor::Codex, &src, &dst);
        assert_eq!(std::fs::read_to_string(dst.join("AGENTS.md")).unwrap(), "v2");
        assert!(!dst.join("auth.json").exists());
    }

    #[test]
    fn a_setting_the_account_changed_is_not_overwritten_by_a_later_source_change() {
        let (_t, src, dst) = setup("own-setting");
        provision(Vendor::Claude, &src, &dst);
        // The account narrows its status line; the default folder changes its own later.
        std::fs::write(dst.join("settings.json"), r#"{"model":"a","statusLine":{"command":"mine"}}"#).unwrap();
        std::fs::write(src.join("settings.json"), r#"{"model":"b","statusLine":{"command":"z"}}"#).unwrap();
        provision(Vendor::Claude, &src, &dst);
        let v = read_object(&dst.join("settings.json")).unwrap();
        assert_eq!(v["statusLine"]["command"], "mine", "the account's own object stays whole");
        assert_eq!(v["model"], "b", "a key the account left alone follows the source");
    }

    #[test]
    fn a_key_the_account_set_before_the_default_had_it_stays() {
        let (_t, src, dst) = setup("own-before");
        provision(Vendor::Claude, &src, &dst);
        // The account sets a key the default folder does not have; later the default gets one of its own.
        std::fs::write(dst.join("settings.json"), r#"{"model":"a","statusLine":{"command":"x"},"permissions":{"allow":["mine"]}}"#).unwrap();
        provision(Vendor::Claude, &src, &dst);
        std::fs::write(src.join("settings.json"), r#"{"model":"a","statusLine":{"command":"x"},"permissions":{"allow":["theirs"]}}"#).unwrap();
        provision(Vendor::Claude, &src, &dst);
        let v = read_object(&dst.join("settings.json")).unwrap();
        assert_eq!(v["permissions"]["allow"][0], "mine");
    }

    #[test]
    fn a_left_over_temp_file_does_not_make_a_new_folder_someone_elses() {
        let (_t, src, dst) = setup("tmp-left");
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::write(dst.join(".nook-sync.json.1-0.nook-tmp"), "{}").unwrap();
        let r = provision(Vendor::Claude, &src, &dst);
        assert!(r.errors.is_empty() && !r.linked.is_empty(), "{r:?}");
        assert!(dst.join(RECORD).is_file());
    }

    #[test]
    fn seeding_never_replaces_an_existing_claude_json() {
        let t = Tmp::new("seed-keep");
        let (src, dst) = (t.0.join("s.json"), t.0.join("d.json"));
        std::fs::write(&src, r#"{"projects":{"a":1},"oauthAccount":{"x":1}}"#).unwrap();
        let mut r = Report::default();
        seed_claude_json(&src, &dst, &mut r);
        assert_eq!(read_object(&dst).unwrap().get("projects").unwrap()["a"], 1);
        assert!(read_object(&dst).unwrap().get("oauthAccount").is_none());
        std::fs::write(&dst, r#"{"own":true}"#).unwrap();
        seed_claude_json(&src, &dst, &mut Report::default());
        assert_eq!(read_object(&dst).unwrap()["own"], true);
        // Moving onto an existing file fails as AlreadyExists (never replaces).
        let tmp = write_beside(&dst, b"x").unwrap();
        assert_eq!(move_no_replace(&tmp, &dst).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        let _ = std::fs::remove_file(tmp);
    }

    #[test]
    fn an_unreadable_record_means_nothing_is_done() {
        let (_t, src, dst) = setup("bad-record");
        provision(Vendor::Claude, &src, &dst);
        std::fs::write(dst.join("settings.json"), r#"{"model":"mine","statusLine":{"command":"x"}}"#).unwrap();
        std::fs::write(dst.join(RECORD), "{broken").unwrap();
        std::fs::write(src.join("settings.json"), r#"{"model":"other","statusLine":{"command":"x"}}"#).unwrap();
        let r = provision(Vendor::Claude, &src, &dst);
        assert!(!r.errors.is_empty());
        assert_eq!(read_object(&dst.join("settings.json")).unwrap()["model"], "mine");
    }

    #[test]
    fn a_folder_not_made_yet_inside_the_default_one_is_refused() {
        let t = Tmp::new("inside-default");
        let src = t.0.join("home").join(".claude");
        std::fs::create_dir_all(&src).unwrap();
        // Inside, under another spelling (.. and a trailing part that does not exist yet).
        let inside = t.0.join("home").join("x").join("..").join(".claude").join("work");
        assert!(crate::accounts::nested(&src, &inside));
        let r = provision(Vendor::Claude, &src, &inside);
        assert_eq!(r, Report::default());
        assert!(!src.join("work").exists(), "nothing made inside the default folder");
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
