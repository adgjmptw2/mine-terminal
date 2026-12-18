//! `data/workspaces.json`: the page's workspaces, tabs and layouts. The page checks the contents
//! (ui/workspace-model.js); this side only reads and writes the file safely.

use std::path::{Path, PathBuf};

/// Larger files are not read (a sane file is a few KB).
const MAX_BYTES: u64 = 1024 * 1024;

pub fn path() -> PathBuf {
    crate::paths::data_dir().join("workspaces.json")
}

/// The saved state, if the file exists, is small enough and is a JSON object.
pub fn load(path: &Path) -> Option<serde_json::Value> {
    if std::fs::metadata(path).ok()?.len() > MAX_BYTES {
        return None;
    }
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    v.is_object().then_some(v)
}

/// Writes atomically (temp file, then rename). Refuses anything but an object of sane size.
pub fn save(path: &Path, state: &serde_json::Value) -> Result<(), String> {
    if !state.is_object() {
        return Err("not an object".into());
    }
    let bytes = serde_json::to_vec_pretty(state).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("too large".into());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("json.tmp");
    {
        use std::io::Write;
        // On the disk before the rename: a power cut right after it never leaves an empty file in its place.
        let mut f = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
        f.write_all(&bytes).map_err(|e| e.to_string())?;
        f.sync_all().map_err(|e| e.to_string())?;
    }
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

/// A folder a pane may start in: an existing directory given as an absolute path, normalized.
pub fn usable_dir(dir: &str) -> Option<PathBuf> {
    let p = PathBuf::from(dir);
    (p.is_absolute() && p.is_dir()).then(|| normalize(&p))
}

/// Absolute, backslashes, no trailing backslash except on a drive root (`D:/nook/` -> `D:\nook`, `C:` -> `C:\`),
/// so one folder always has one spelling.
pub fn normalize(p: &Path) -> PathBuf {
    let abs = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let s = abs.to_string_lossy().replace('/', "\\");
    let t = s.trim_end_matches('\\');
    if t.is_empty() {
        return abs;
    }
    if t.len() == 2 && t.ends_with(':') { PathBuf::from(format!("{t}\\")) } else { PathBuf::from(t) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nook-ws-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn round_trip_and_atomic_write() {
        let d = tmp("rt");
        let f = d.join("workspaces.json");
        assert_eq!(load(&f), None);
        let v = json!({"version": 1, "workspaces": [{"id": "ws-1", "path": "D:\\nook"}]});
        save(&f, &v).unwrap();
        assert_eq!(load(&f), Some(v));
        assert!(!f.with_extension("json.tmp").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn rejects_garbage() {
        let d = tmp("bad");
        let f = d.join("workspaces.json");
        std::fs::write(&f, b"{ not json").unwrap();
        assert_eq!(load(&f), None);
        std::fs::write(&f, b"[1,2]").unwrap();
        assert_eq!(load(&f), None);
        assert!(save(&f, &json!([1])).is_err());
        std::fs::write(&f, vec![b' '; (MAX_BYTES + 1) as usize]).unwrap();
        assert_eq!(load(&f), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn one_spelling_per_folder() {
        assert_eq!(normalize(Path::new("D:/nook/")), PathBuf::from(r"D:\nook"));
        assert_eq!(normalize(Path::new(r"D:\nook\")), PathBuf::from(r"D:\nook"));
        assert_eq!(normalize(Path::new(r"C:\")), PathBuf::from(r"C:\"));
        assert!(normalize(Path::new(".")).is_absolute());
    }

    #[test]
    fn start_folders() {
        let d = tmp("dir");
        assert_eq!(usable_dir(&d.to_string_lossy()), Some(d.clone()));
        assert_eq!(usable_dir("relative\\x"), None);
        assert_eq!(usable_dir(&d.join("missing").to_string_lossy()), None);
        let _ = std::fs::remove_dir_all(&d);
    }
}
