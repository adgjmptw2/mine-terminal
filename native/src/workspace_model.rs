//! `workspaces.json` as mine writes it (ui/workspace-model.js, version 1): the workspaces (name, folder, colour, the
//! accounts new tabs there use), the one in front and whether the sidebar is wide. Tabs are not kept (mine 12/13:
//! every start is on the home screen): saved as none, and an older file's tabs are not read.

use serde_json::{Map, Value, json};

pub const VERSION: u64 = 1;
pub const MAX_WORKSPACES: usize = 16;

/// Avatar colours (name, background, letter) on the dark palette (mine's COLORS).
pub const COLORS: [(&str, u32, u32); 6] = [
    ("blue", 0x284777, 0xd7e3ff),
    ("purple", 0x573e5c, 0xfad8fd),
    ("green", 0x1e502c, 0xb8f0bf),
    ("orange", 0x6b3b10, 0xffdcc2),
    ("teal", 0x00504a, 0xa6f2e8),
    ("pink", 0x6b2c45, 0xffd9e2),
];

#[derive(Clone, Debug, PartialEq)]
pub struct Space {
    pub id: String,
    pub name: String,
    pub path: String,
    pub color: String,
    /// { claude?, codex? }: the account names new tabs here use (absent in files from before; step 3 fills them).
    pub accounts: Option<Map<String, Value>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub sidebar_expanded: bool,
    pub active: String,
    pub spaces: Vec<Space>,
}

/// A non-empty string of at most `max` characters.
fn text(v: Option<&Value>, max: usize) -> Option<String> {
    v.and_then(Value::as_str).filter(|s| !s.is_empty() && s.chars().count() <= max).map(str::to_string)
}

fn good_id(s: &str) -> bool {
    (1..=40).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// The last part of a folder path: "D:\\nook" → "nook", "C:\\" → "C:".
pub fn folder_name(path: &str) -> String {
    path.split(['\\', '/']).rfind(|p| !p.is_empty()).unwrap_or("").to_string()
}

/// Folder paths compared the way Windows does: case, slash direction and a trailing slash do not matter.
pub fn same_path(a: &str, b: &str) -> bool {
    let n = |p: &str| p.replace('/', "\\").trim_end_matches('\\').to_lowercase();
    n(a) == n(b)
}

/// The same six for a light theme: pale background, dark letter (mine's COLORS_LIGHT).
pub const COLORS_LIGHT: [(&str, u32, u32); 6] = [
    ("blue", 0xd6e3ff, 0x0b305f),
    ("purple", 0xfad8fd, 0x3b2140),
    ("green", 0xb8f0bf, 0x0f3d1a),
    ("orange", 0xffdcc2, 0x4a2800),
    ("teal", 0xa6f2e8, 0x00382f),
    ("pink", 0xffd9e2, 0x4a1027),
];

/// (background, letter) for a saved colour name on a dark or light theme; any unknown name gets blue.
pub fn color_of(name: &str, light: bool) -> (u32, u32) {
    let set = if light { &COLORS_LIGHT } else { &COLORS };
    set.iter().find(|c| c.0 == name).map_or((set[0].1, set[0].2), |c| (c.1, c.2))
}

/// The colour the n-th workspace gets when none is saved.
pub fn color_at(n: usize) -> &'static str {
    COLORS[n % COLORS.len()].0
}

/// A new workspace for a folder; `taken`: ids already in use.
pub fn new_space(path: &str, taken: &[String], index: usize) -> Space {
    let mut n = 1;
    while taken.iter().any(|t| *t == format!("ws-{n}")) {
        n += 1;
    }
    let name = folder_name(path);
    Space { id: format!("ws-{n}"), name: if name.is_empty() { path.to_string() } else { name }, path: path.to_string(), color: color_at(index).into(), accounts: None }
}

/// The first run: one workspace for the start folder, the narrow sidebar.
pub fn first_run(path: &str) -> Saved {
    let s = new_space(path, &[], 0);
    Saved { sidebar_expanded: false, active: s.id.clone(), spaces: vec![s] }
}

/// { claude?, codex? } with only names that look like account names, or None.
pub fn clean_accounts(v: Option<&Value>) -> Option<Map<String, Value>> {
    let o = v?.as_object()?;
    let mut out = Map::new();
    for vendor in ["claude", "codex"] {
        if let Some(n) = text(o.get(vendor), 64).filter(|n| !n.chars().any(|c| c.is_control())) {
            out.insert(vendor.into(), Value::String(n));
        }
    }
    (!out.is_empty()).then_some(out)
}

pub fn serialize(s: &Saved) -> Value {
    let spaces: Vec<Value> = s
        .spaces
        .iter()
        .map(|w| {
            let mut o = json!({ "id": w.id, "name": w.name, "path": w.path, "color": w.color, "active_tab_id": null, "tabs": [] });
            if let Some(a) = clean_accounts(w.accounts.as_ref().map(|a| Value::Object(a.clone())).as_ref()) {
                o["accounts"] = Value::Object(a);
            }
            o
        })
        .collect();
    json!({ "version": VERSION, "sidebar_expanded": s.sidebar_expanded, "active_workspace_id": s.active, "workspaces": spaces })
}

/// A saved state, checked: anything malformed is dropped, limits applied. None when nothing usable is left (the
/// caller then uses `first_run`).
pub fn load(v: &Value) -> Option<Saved> {
    if v.get("version").and_then(Value::as_u64) != Some(VERSION) {
        return None;
    }
    let mut spaces: Vec<Space> = Vec::new();
    for w in v.get("workspaces")?.as_array()? {
        if spaces.len() >= MAX_WORKSPACES {
            break;
        }
        let Some(path) = text(w.get("path"), 400) else { continue };
        let taken: Vec<String> = spaces.iter().map(|s| s.id.clone()).collect();
        let id = text(w.get("id"), 40).filter(|i| good_id(i) && !taken.contains(i)).unwrap_or_else(|| new_space(&path, &taken, 0).id);
        let name = text(w.get("name"), 64).unwrap_or_else(|| {
            let f = folder_name(&path);
            if f.is_empty() { path.clone() } else { f }
        });
        let color = w.get("color").and_then(Value::as_str).filter(|c| COLORS.iter().any(|k| k.0 == *c)).map_or_else(|| color_at(spaces.len()).to_string(), str::to_string);
        spaces.push(Space { id, name, path, color, accounts: clean_accounts(w.get("accounts")) });
    }
    let first = spaces.first()?.id.clone();
    let active = v.get("active_workspace_id").and_then(Value::as_str).filter(|a| spaces.iter().any(|s| s.id == *a)).map_or(first, str::to_string);
    Some(Saved { sidebar_expanded: v.get("sidebar_expanded") == Some(&Value::Bool(true)), active, spaces })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names() {
        assert_eq!(folder_name("D:\\nook"), "nook");
        assert_eq!(folder_name("D:\\nook\\"), "nook");
        assert_eq!(folder_name("C:\\"), "C:");
        assert_eq!(folder_name(""), "");
    }

    #[test]
    fn first_run_is_one_workspace_for_the_start_folder_on_the_rail() {
        let s = first_run("D:\\nook");
        assert!(!s.sidebar_expanded);
        assert_eq!(s.spaces.len(), 1);
        assert_eq!(s.spaces[0].name, "nook");
        assert_eq!(s.active, s.spaces[0].id);
    }

    #[test]
    fn new_workspace_ids_do_not_collide() {
        assert_eq!(new_space("D:\\a", &["ws-1".into(), "ws-2".into()], 2).id, "ws-3");
    }

    #[test]
    fn malformed_files_fall_back_and_bad_parts_are_dropped() {
        assert_eq!(load(&Value::Null), None);
        assert_eq!(load(&json!({"version": 2, "workspaces": []})), None);
        assert_eq!(load(&json!({"version": 1, "workspaces": [{"name": "no path"}]})), None);
        let s = load(&json!({
            "version": 1,
            "active_workspace_id": "nope",
            "workspaces": [
                {"id": "a b", "path": "D:\\x", "color": "chartreuse", "tabs": [{"id": "t-1"}]},
                {"id": "ws-9", "path": "D:\\x", "tabs": "no"},
            ],
        }))
        .unwrap();
        assert_eq!(s.spaces.len(), 2);
        assert_ne!(s.spaces[0].id, "a b");
        assert_eq!(s.active, s.spaces[0].id);
        assert!(COLORS.iter().any(|c| c.0 == s.spaces[0].color));
        // Colour names that are not mine's six never get through.
        for bad in [json!("constructor"), json!("__proto__"), json!(5), Value::Null] {
            let s = load(&json!({"version": 1, "workspaces": [{"path": "D:\\x", "color": bad}]})).unwrap();
            assert!(COLORS.iter().any(|c| c.0 == s.spaces[0].color));
        }
        assert_eq!(color_of("constructor", false), (0x284777, 0xd7e3ff));
        assert_eq!(color_of("teal", true), (0xa6f2e8, 0x00382f));
    }

    #[test]
    fn limits() {
        let many: Vec<Value> = (0..MAX_WORKSPACES + 2).map(|i| json!({"id": format!("w{i}"), "path": format!("D:\\{i}")})).collect();
        assert_eq!(load(&json!({"version": 1, "workspaces": many})).unwrap().spaces.len(), MAX_WORKSPACES);
    }

    #[test]
    fn one_folder_however_it_is_spelled() {
        assert!(same_path("D:\\nook", "d:/nook/"));
        assert!(same_path("C:\\", "C:"));
        assert!(!same_path("D:\\nook", "D:\\nook2"));
    }

    #[test]
    fn saved_without_tabs_and_read_back() {
        let mut s = first_run("D:\\nook");
        s.spaces.push(new_space("D:\\x", &[s.spaces[0].id.clone()], 1));
        s.spaces[1].name = "둘째".into();
        s.sidebar_expanded = true;
        let mut a = Map::new();
        a.insert("claude".into(), json!("회사"));
        a.insert("codex".into(), json!("default"));
        s.spaces[0].accounts = Some(a.clone());
        let out = serialize(&s);
        assert!(out["workspaces"].as_array().unwrap().iter().all(|w| w["tabs"] == json!([]) && w["active_tab_id"].is_null()));
        assert!(out["workspaces"][1].get("accounts").is_none());
        let back = load(&out).unwrap();
        assert_eq!(back, s);
        assert_eq!(back.spaces[0].accounts, Some(a));
    }

    #[test]
    fn accounts_junk_dropped() {
        assert_eq!(clean_accounts(None), None);
        assert_eq!(clean_accounts(Some(&json!("x"))), None);
        assert_eq!(clean_accounts(Some(&json!([]))), None);
        assert_eq!(clean_accounts(Some(&json!({"claude": "a\u{7}b", "codex": "x".repeat(65), "extra": "y"}))), None);
        let ok = clean_accounts(Some(&json!({"claude": 5, "codex": "<img src=x>"}))).unwrap();
        assert_eq!(ok.get("codex"), Some(&json!("<img src=x>")));
        assert_eq!(ok.len(), 1);
    }
}
