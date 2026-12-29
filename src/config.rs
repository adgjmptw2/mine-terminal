//! `settings.toml` in the data folder: read at start, re-read whenever it is saved. A file that does not parse
//! leaves the previous settings in force and produces a warning for the page to show.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Terminal {
    pub font_family: String,
    #[serde(deserialize_with = "number")]
    pub font_size: f32,
    #[serde(deserialize_with = "number")]
    pub line_height: f32,
    pub scrollback: u32,
    pub cursor_blink: bool,
    /// "copy-paste": copy if text is selected, else paste. "menu": show the menu.
    pub right_click: String,
    /// Ctrl+C copies when text is selected (otherwise it interrupts as usual).
    pub ctrl_c_copies: bool,
    pub confirm_multiline_paste: bool,
    /// Let programs in the terminal (tmux, vim, ...) write the clipboard with OSC 52.
    pub osc52: bool,
    /// "always", "success" (exit code 0) or "never".
    pub close_on_exit: String,
    /// Selecting text copies it right away (as in many Linux terminals).
    pub copy_on_select: bool,
    /// A bell in a background tab flashes the taskbar button while nook is not in front.
    pub bell_flash: bool,
    /// Folder new tabs start in; empty = the home folder. `~` means the home folder.
    pub start_dir: String,
    /// The bottom status bar: "expanded" (only with the wide sidebar), "always" or "never".
    pub status_bar: String,
}

impl Default for Terminal {
    fn default() -> Self {
        Terminal {
            font_family: r#""Cascadia Mono", Consolas, "D2Coding", "Malgun Gothic", monospace"#.into(),
            font_size: 14.0,
            line_height: 1.0,
            scrollback: 10_000,
            cursor_blink: true,
            right_click: "copy-paste".into(),
            ctrl_c_copies: true,
            confirm_multiline_paste: false,
            osc52: true,
            close_on_exit: "success".into(),
            copy_on_select: false,
            bell_flash: true,
            start_dir: String::new(),
            status_bar: "never".into(),
        }
    }
}

/// Accepts `16` as well as `16.0` (people write both).
fn number<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum N {
        I(i64),
        F(f64),
    }
    Ok(match N::deserialize(d)? {
        N::I(i) => i as f32,
        N::F(f) => f as f32,
    })
}

/// `[theme]`: how the page looks. Checked again on the page (ui/theme.js `cleanTheme`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Theme {
    /// "dark", "light" or "system" (follow Windows).
    pub mode: String,
    /// One of the colour themes (`COLOR_THEMES`), an older nook preset ("blue" …), "#rrggbb", or "wallpaper" (the
    /// colour taken from the background picture, kept in `wallpaper_seed`).
    pub color: String,
    /// The terminal's own brightness: "match" (the app's), "dark" or "light".
    pub term_tone: String,
    /// "solid" or "glass".
    pub material: String,
    /// How opaque glass panels are, 0.25–1.
    #[serde(deserialize_with = "number")]
    pub chrome_opacity: f32,
    /// How opaque the terminal background is, 0–1.
    #[serde(deserialize_with = "number")]
    pub terminal_opacity: f32,
    /// A picture copied into the data folder ("wallpaper.png" …), or "".
    pub wallpaper: String,
    /// How agents are drawn: "character" (pictures) or "logo".
    pub icons: String,
    /// The colour taken from the background picture ("#rrggbb"), or "".
    pub wallpaper_seed: String,
    /// Black over the picture, 0–100 %.
    #[serde(deserialize_with = "number")]
    pub wallpaper_dim: f32,
    /// Blur on the picture, 0–20 px.
    #[serde(deserialize_with = "number")]
    pub wallpaper_blur: f32,
    /// "cover" (fill, cut the overflow), "contain" (whole picture), "tile" or "center" (actual size).
    pub wallpaper_fit: String,
}

impl Default for Theme {
    fn default() -> Self {
        Theme {
            mode: "dark".into(),
            color: "blue".into(),
            term_tone: "match".into(),
            material: "solid".into(),
            chrome_opacity: 0.72,
            terminal_opacity: 1.0,
            wallpaper: String::new(),
            icons: "character".into(),
            wallpaper_seed: String::new(),
            wallpaper_dim: 40.0,
            wallpaper_blur: 0.0,
            wallpaper_fit: "cover".into(),
        }
    }
}

pub const PRESETS: &[&str] = &["blue", "violet", "emerald", "amber", "rose", "slate"];

/// The colour themes (ui/color-themes.js, from Aynx's, MIT): 선명, 클래식, 흑백.
pub const COLOR_THEMES: &[&str] = &[
    "azure",
    "tide",
    "phosphor",
    "volt",
    "ember",
    "iris",
    "ocean",
    "forest",
    "sunset",
    "lavender",
    "rose",
    "amber",
    "slate",
    "mono-white",
    "mono-silver",
    "mono-graphite",
];

fn is_hex_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())
}

pub fn is_wallpaper_name(s: &str) -> bool {
    ["wallpaper.png", "wallpaper.jpg", "wallpaper.jpeg", "wallpaper.webp"].contains(&s)
}

/// Bad values go back to their defaults, with a warning each.
pub fn validate_theme(t: &mut Theme, warnings: &mut Vec<String>) {
    let d = Theme::default();
    let mut pick = |name: &str, v: &mut String, ok: bool, def: &str| {
        if !ok {
            warnings.push(format!("theme.{name}: \"{v}\" 대신 \"{def}\""));
            *v = def.to_string();
        }
    };
    let ok = ["dark", "light", "system"].contains(&t.mode.as_str());
    pick("mode", &mut t.mode, ok, &d.mode);
    // An id an older nook wrote: today's, quietly (written back on the next save).
    if t.color == "aynx" {
        t.color = "azure".into();
    }
    let ok = PRESETS.contains(&t.color.as_str())
        || COLOR_THEMES.contains(&t.color.as_str())
        || is_hex_color(&t.color)
        || t.color == "wallpaper";
    pick("color", &mut t.color, ok, &d.color);
    let ok = t.wallpaper_seed.is_empty() || is_hex_color(&t.wallpaper_seed);
    pick("wallpaper_seed", &mut t.wallpaper_seed, ok, &d.wallpaper_seed);
    let ok = ["match", "dark", "light"].contains(&t.term_tone.as_str());
    pick("term_tone", &mut t.term_tone, ok, &d.term_tone);
    let ok = ["solid", "glass"].contains(&t.material.as_str());
    pick("material", &mut t.material, ok, &d.material);
    let ok = t.wallpaper.is_empty() || is_wallpaper_name(&t.wallpaper);
    pick("wallpaper", &mut t.wallpaper, ok, &d.wallpaper);
    let ok = ["character", "logo"].contains(&t.icons.as_str());
    pick("icons", &mut t.icons, ok, &d.icons);
    let ok = ["cover", "contain", "tile", "center"].contains(&t.wallpaper_fit.as_str());
    pick("wallpaper_fit", &mut t.wallpaper_fit, ok, &d.wallpaper_fit);
    if !(0.25..=1.0).contains(&t.chrome_opacity) {
        warnings.push(format!("theme.chrome_opacity는 0.25~1: {} 대신 {}", t.chrome_opacity, d.chrome_opacity));
        t.chrome_opacity = d.chrome_opacity;
    }
    if !(0.0..=1.0).contains(&t.terminal_opacity) {
        warnings.push(format!("theme.terminal_opacity는 0~1: {} 대신 {}", t.terminal_opacity, d.terminal_opacity));
        t.terminal_opacity = d.terminal_opacity;
    }
    for (name, v, max, def) in [
        ("wallpaper_dim", &mut t.wallpaper_dim, 100.0, d.wallpaper_dim),
        ("wallpaper_blur", &mut t.wallpaper_blur, 20.0, d.wallpaper_blur),
    ] {
        if (0.0..=max).contains(v) {
            *v = v.round();
        } else {
            warnings.push(format!("theme.{name}는 0~{max}: {v} 대신 {def}"));
            *v = def;
        }
    }
}

/// Writes `[theme]` into `file`, changing only those keys: comments, blank lines and every other setting stay as
/// they are. Refuses to touch a file that does not parse (the user is probably editing it). Atomic.
pub fn patch_theme(file: &Path, theme: &Theme) -> Result<(), String> {
    use toml_edit::{DocumentMut, Value};
    let (text, fresh) = current_text(file)?;
    let mut doc: DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| {
        format!(
            "settings.toml에 문법 오류가 있어 테마를 저장하지 않았습니다: {}",
            e.to_string().lines().next().unwrap_or("")
        )
    })?;
    refuse_unreadable(&text)?;
    to_table(&mut doc, "theme");
    let table = doc["theme"].as_table_mut().ok_or("theme")?;
    let round = |x: f32| ((x as f64) * 100.0).round() / 100.0;
    let values: [(&str, Value); 12] = [
        ("mode", theme.mode.as_str().into()),
        ("color", theme.color.as_str().into()),
        ("term_tone", theme.term_tone.as_str().into()),
        ("material", theme.material.as_str().into()),
        ("chrome_opacity", round(theme.chrome_opacity).into()),
        ("terminal_opacity", round(theme.terminal_opacity).into()),
        ("wallpaper", theme.wallpaper.as_str().into()),
        ("icons", theme.icons.as_str().into()),
        ("wallpaper_seed", theme.wallpaper_seed.as_str().into()),
        ("wallpaper_dim", (theme.wallpaper_dim.round() as i64).into()),
        ("wallpaper_blur", (theme.wallpaper_blur.round() as i64).into()),
        ("wallpaper_fit", theme.wallpaper_fit.as_str().into()),
    ];
    for (key, v) in values {
        set_value(table, key, v);
    }
    write_atomic(file, &doc.to_string(), fresh)
}

/// The file as it is now, to write a change into: the default text only when there truly is no file (not when it
/// cannot be read this moment: locked, being replaced), and never an empty one (an editor halfway through saving: the
/// change would be laid over nothing and every other setting and comment lost).
/// `true` with the default text: written only if the file is still not there then (an editor's new file wins).
fn current_text(file: &Path) -> Result<(String, bool), String> {
    match std::fs::read_to_string(file) {
        Ok(t) if t.trim().is_empty() => Err("settings.toml이 비어 있어 저장하지 않았습니다".into()),
        Ok(t) => Ok((t, false)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound
            && std::fs::symlink_metadata(file).is_err_and(|m| m.kind() == std::io::ErrorKind::NotFound) =>
        {
            Ok((default_text(), true))
        }
        Err(e) => Err(format!("settings.toml을 읽지 못해 저장하지 않았습니다: {e}")),
    }
}

/// Moves `from` to `to` unless `to` exists (then an error), in one step.
fn move_no_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    let wide = |p: &Path| p.as_os_str().encode_wide().chain(std::iter::once(0)).collect::<Vec<u16>>();
    if unsafe { MoveFileExW(wide(from).as_ptr(), wide(to).as_ptr(), 0) } != 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}

/// A file that parses as TOML but not as nook's settings (a wrong type somewhere) is being edited: leave it.
fn refuse_unreadable(text: &str) -> Result<(), String> {
    toml::from_str::<Config>(text).map(|_| ()).map_err(|e| {
        format!("settings.toml을 읽을 수 없어 저장하지 않았습니다: {}", e.to_string().lines().next().unwrap_or(""))
    })
}

/// Makes `doc[name]` a normal table: an inline `name = { ... }` keeps its keys, anything else becomes an empty table.
fn to_table(doc: &mut toml_edit::DocumentMut, name: &str) {
    use toml_edit::{Item, Table};
    match doc.get(name) {
        Some(Item::Table(_)) => {}
        Some(Item::Value(toml_edit::Value::InlineTable(t))) => {
            let table = t.clone().into_table();
            doc.insert(name, Item::Table(table));
        }
        _ => {
            doc.insert(name, Item::Table(Table::new()));
        }
    }
}

/// Sets `key` in `table`, keeping a comment written after the old value.
fn set_value(table: &mut toml_edit::Table, key: &str, mut v: toml_edit::Value) {
    use toml_edit::Item;
    match table.get_mut(key).and_then(Item::as_value_mut) {
        Some(old) => {
            *v.decor_mut() = old.decor().clone();
            *old = v;
        }
        None => {
            table.insert(key, Item::Value(v));
        }
    }
}

/// `only_new`: the file was not there when read; it is not replaced if it has appeared since.
fn write_atomic(file: &Path, text: &str, only_new: bool) -> Result<(), String> {
    use std::io::Write;
    // A temp name of its own (mine and mine-native may both save at once), on the disk before the rename, and not
    // left behind when something fails.
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = file.with_extension(format!("toml.{}-{n}.tmp", std::process::id()));
    let written = std::fs::File::create(&tmp).and_then(|mut f| {
        f.write_all(text.as_bytes())?;
        f.sync_all()
    });
    let done = written.and_then(|_| if only_new { move_no_replace(&tmp, file) } else { std::fs::rename(&tmp, file) });
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done.map_err(|e| e.to_string())
}

/// Writes some `[terminal]` or `[keys]` values (from the settings screen or the palette) the same careful way as
/// `patch_theme`. A value the settings check would reject is not written: the first new warning comes back.
pub fn patch_section(
    file: &Path,
    section: &str,
    values: &serde_json::Map<String, serde_json::Value>,
) -> Result<(), String> {
    use toml_edit::{Array, DocumentMut, Value};
    let known: Vec<String> = match section {
        "terminal" => {
            toml::Table::try_from(Terminal::default()).map(|t| t.keys().cloned().collect()).unwrap_or_default()
        }
        "keys" => default_keys().keys().cloned().collect(),
        // Some of [theme]'s keys only (mine-native: the sliders that moved, laid over the file as it is now).
        "theme" => toml::Table::try_from(Theme::default()).map(|t| t.keys().cloned().collect()).unwrap_or_default(),
        "orchestration" => toml::Table::try_from(Orchestration::default())
            .map(|t| t.keys().cloned().collect())
            .unwrap_or_default(),
        _ => return Err(format!("모르는 설정 묶음: {section}")),
    };
    let (text, fresh) = current_text(file)?;
    let mut doc: DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| {
        format!("settings.toml에 문법 오류가 있어 저장하지 않았습니다: {}", e.to_string().lines().next().unwrap_or(""))
    })?;
    refuse_unreadable(&text)?;
    // [[orchestration]] (an array) or a value under that name: saving would replace it and lose what is in it.
    if section == "orchestration" && doc.get(section).is_some_and(|i| !i.is_table() && !i.is_inline_table()) {
        return Err("settings.toml의 [orchestration]이 표가 아니라 저장하지 않았습니다".into());
    }
    to_table(&mut doc, section);
    let table = doc[section].as_table_mut().ok_or("table")?;
    let named = |names: &[&str]| section == "orchestration" && values.keys().any(|k| names.contains(&k.as_str()));
    if named(&REVIEW_NEW) {
        // The first of the reviewer's new names in a file with the earlier ones: all of them, so that no part of the
        // reviewer is read from one and the rest from the other.
        let now = toml::Table::try_from(parse(&text, None).config.orchestration).unwrap_or_default();
        for k in REVIEW_NEW.iter().filter(|k| !values.contains_key(**k)) {
            if let Some(v) = now.get(*k).and_then(|v| v.as_str()).filter(|_| !table.contains_key(k)) {
                table.insert(k, toml_edit::Item::Value(v.into()));
            }
        }
    } else if named(&REVIEW_OLD) {
        // Saved by a window that knows only the earlier names: those count, the ones it does not name as they were.
        let now = toml::Table::try_from(parse(&text, None).config.orchestration).unwrap_or_default();
        for k in REVIEW_OLD.iter().filter(|k| !values.contains_key(**k)) {
            if let Some(v) = now.get(*k).and_then(|v| v.as_str()) {
                set_value(table, k, v.into());
            }
        }
        for k in REVIEW_NEW {
            table.remove(k);
        }
    }
    for (key, v) in values {
        if !known.contains(key) {
            return Err(format!("모르는 설정: {section}.{key}"));
        }
        if section == "orchestration" {
            check_orchestration_value(key, v)?;
        }
        let value: Value = match v {
            serde_json::Value::String(s) => s.as_str().into(),
            serde_json::Value::Bool(b) => (*b).into(),
            serde_json::Value::Number(n) if n.is_i64() => n.as_i64().unwrap_or(0).into(),
            serde_json::Value::Number(n) => (((n.as_f64().unwrap_or(0.0)) * 100.0).round() / 100.0).into(),
            serde_json::Value::Array(a) if a.iter().all(|x| x.is_string()) => {
                Value::Array(a.iter().filter_map(|x| x.as_str()).collect::<Array>())
            }
            _ => return Err(format!("{section}.{key}: 쓸 수 없는 값")),
        };
        set_value(table, key, value);
    }
    if named(&REVIEW_NEW) {
        // The earlier names, where the file has them, go along (scripts read those).
        let now = toml::Table::try_from(parse(&doc.to_string(), None).config.orchestration).unwrap_or_default();
        let table = doc[section].as_table_mut().ok_or("table")?;
        for k in REVIEW_OLD {
            if let Some(v) = now.get(k).and_then(|v| v.as_str()).filter(|_| table.contains_key(k)) {
                set_value(table, k, v.into());
            }
        }
    }
    let new_text = doc.to_string();
    let before = parse(&text, None).warnings;
    if let Some(w) = parse(&new_text, None).warnings.into_iter().find(|w| !before.contains(w)) {
        return Err(w);
    }
    write_atomic(file, &new_text, fresh)
}

/// Who plans, codes and reviews when Claude Code works in a tab, with which model and how deep (Settings →
/// 오케스트레이션). `orchestration` makes the rules Claude Code is handed out of these; a hook or script of the user's
/// own may read this file as well (it finds it by `MINE_SETTINGS`). `progress_chat` and `chat_model` are the group
/// chat's (mine-native's `talk`), `show_tracks` and `tracks_style` its sidebar's.
/// The defaults are the flow as it ran before there was a choice. Read leniently, value by value
/// (`orchestration_from`): a wrong type in this section must not cost the rest of the file (Astra 12/13).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Orchestration {
    /// "auto" (Jev, or Claude by the job's size), "always", "never".
    pub plan_mode: String,
    /// One of [`TOOLS`]; a model of it ("": the tool's own choice); one of [`EFFORTS`].
    pub plan_tool: String,
    pub plan_model: String,
    pub plan_depth: String,
    /// "auto" (small jobs to Sonnet) or one of [`CLAUDE_MODELS`].
    pub coder: String,
    pub code_effort: String,
    /// "always", "auto", "never".
    pub review_mode: String,
    pub review_tool: String,
    pub review_model: String,
    pub review_effort: String,
    /// A second reviewer beside the first: "none" or a tool.
    pub review2_tool: String,
    pub review2_model: String,
    pub review2_effort: String,
    /// Looks at what changed as the one who uses it would: "none" or a tool.
    pub critic_tool: String,
    pub critic_model: String,
    pub critic_effort: String,
    /// When `review_mode` is "auto": trivial changes may go to a light model (Carbon).
    pub allow_carbon: bool,
    /// 1-3; the other safety rules stay as they are.
    pub max_fix_rounds: u32,
    /// What is "auto" is Jev's to decide (it needs Headroom and an OPENCODE_API_KEY); how deep where it is not sure.
    pub use_jev: bool,
    pub jev_unsure: String,
    /// From how many percent on a tool is left alone, and what then: "other" tool, "claude", "ask".
    pub max_weekly: u32,
    pub max_weekly_codex: u32,
    pub max_five_hour: u32,
    pub over_limit: String,
    /// The reviewer's earlier names ("auto", "astra", "astra+neon", "neon"; its model and effort): read where the new
    /// ones are missing, and kept in step with them for the scripts that read these.
    pub review: String,
    pub astra_model: String,
    pub astra_effort: String,
    /// The AIs talk in the group chat while they work (when OpenCode is connected).
    pub progress_chat: bool,
    /// The OpenCode model that writes their lines ("provider/model"); "": mine picks a small one.
    pub chat_model: String,
    /// Who worked when, at the foot of mine-native's wide sidebar (its `tracks`).
    pub show_tracks: bool,
    /// "today" (a row for each AI: today, and the last 15 minutes wider) or "one" (all of them in one lane).
    pub tracks_style: String,
}

impl Default for Orchestration {
    fn default() -> Self {
        let s = String::from;
        Orchestration {
            plan_mode: s("auto"),
            plan_tool: s("agy"),
            plan_model: s(NEON),
            plan_depth: s("auto"),
            coder: s("auto"),
            code_effort: s("auto"),
            review_mode: s("always"),
            review_tool: s("codex"),
            review_model: s(ASTRA),
            review_effort: s("high"),
            review2_tool: s("none"),
            review2_model: String::new(),
            review2_effort: s("high"),
            critic_tool: s("none"),
            critic_model: String::new(),
            critic_effort: s("auto"),
            allow_carbon: false,
            max_fix_rounds: 2,
            use_jev: true,
            jev_unsure: s("xhigh"),
            max_weekly: 70,
            max_weekly_codex: 90,
            max_five_hour: 85,
            over_limit: s("other"),
            review: s("astra"),
            astra_model: s(ASTRA),
            astra_effort: s("high"),
            progress_chat: true,
            chat_model: String::new(),
            show_tracks: false,
            tracks_style: s("today"),
        }
    }
}

const NEON: &str = "gemini-4-neon";
const ASTRA: &str = "gpt-6.3-astra";
pub const TOOLS: [&str; 4] = ["claude", "codex", "agy", "opencode"];
pub const CLAUDE_MODELS: [&str; 4] = ["opus", "sonnet", "haiku", "fable"];
pub const EFFORTS: [&str; 6] = ["auto", "low", "medium", "high", "xhigh", "max"];
const TOOLS_OR_NONE: [&str; 5] = ["none", "claude", "codex", "agy", "opencode"];

const ORCH_CHOICES: [(&str, &[&str]); 17] = [
    ("plan_mode", &["auto", "always", "never"]),
    ("plan_tool", &TOOLS),
    ("plan_depth", &EFFORTS),
    ("coder", &["auto", "opus", "sonnet", "haiku", "fable"]),
    ("code_effort", &EFFORTS),
    ("review_mode", &["always", "auto", "never"]),
    ("review_tool", &TOOLS),
    ("review_effort", &EFFORTS),
    ("review2_tool", &TOOLS_OR_NONE),
    ("review2_effort", &EFFORTS),
    ("critic_tool", &TOOLS_OR_NONE),
    ("critic_effort", &EFFORTS),
    ("jev_unsure", &["low", "medium", "high", "xhigh", "max"]),
    ("over_limit", &["other", "claude", "ask"]),
    ("review", &["auto", "astra", "astra+neon", "neon"]),
    ("astra_effort", &["low", "medium", "high", "xhigh", "max"]),
    ("tracks_style", &["today", "one"]),
];
/// Whole numbers and what they may be.
const ORCH_NUMBERS: [(&str, std::ops::RangeInclusive<i64>); 4] = [("max_fix_rounds", 1..=3), ("max_weekly", 10..=100), ("max_weekly_codex", 10..=100), ("max_five_hour", 10..=100)];
/// A stage's tool and its model.
const ORCH_MODELS: [(&str, &str); 4] = [("plan_tool", "plan_model"), ("review_tool", "review_model"), ("review2_tool", "review2_model"), ("critic_tool", "critic_model")];
/// The reviewer's names, now and earlier.
const REVIEW_NEW: [&str; 7] = ["review_mode", "review_tool", "review_model", "review_effort", "review2_tool", "review2_model", "review2_effort"];
const REVIEW_OLD: [&str; 3] = ["review", "astra_model", "astra_effort"];

/// The model a tool begins with when it is chosen.
pub fn default_model(tool: &str) -> &'static str {
    match tool {
        "claude" => "opus",
        "codex" => ASTRA,
        "agy" => NEON,
        _ => "",
    }
}

/// An OpenCode model's name as the group chat may use it (it goes on a command line): "" or "provider/model", ASCII
/// letters, digits and . _ : / # - only, 100 at most.
pub fn chat_model_ok(m: &str) -> bool {
    m.is_empty()
        || (m.len() <= 100
            && m.split_once('/').is_some_and(|(a, b)| !a.is_empty() && !b.is_empty())
            && m.starts_with(|c: char| c.is_ascii_alphanumeric())
            && m.chars().all(|c| c.is_ascii_alphanumeric() || "._:/#-".contains(c)))
}

/// A model name the pipeline may pass on: no control characters, then trimmed, 1-64 of A-Z a-z 0-9 . _ : -
/// (scripts that read it apply the same rule), and no "-" first (it would be an option).
fn astra_model_ok(m: &str) -> Option<String> {
    if m.chars().any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r')) {
        return None;
    }
    let t = m.trim();
    let first = t.starts_with(|c: char| c.is_ascii_alphanumeric());
    (first && t.len() <= 64 && t.chars().all(|c| c.is_ascii_alphanumeric() || "._:-".contains(c))).then(|| t.to_string())
}

/// `model` may be asked of `tool` ("": the tool chooses): it goes into commands Claude Code runs.
pub fn model_ok(tool: &str, model: &str) -> bool {
    model.is_empty()
        || match tool {
            "claude" => CLAUDE_MODELS.contains(&model),
            "codex" | "agy" => astra_model_ok(model).is_some_and(|m| m == model),
            "opencode" => chat_model_ok(model),
            _ => false,
        }
}

/// One value the settings window wants to save, checked on its own (a warning the file already had must not let a
/// second bad value through).
fn check_orchestration_value(key: &str, v: &serde_json::Value) -> Result<(), String> {
    let ok = match key {
        "allow_carbon" | "progress_chat" | "show_tracks" | "use_jev" => v.is_boolean(),
        "astra_model" => v.as_str().and_then(astra_model_ok).is_some(),
        "chat_model" => v.as_str().is_some_and(chat_model_ok),
        k if ORCH_MODELS.iter().any(|(_, m)| *m == k) => v.as_str().is_some_and(|m| TOOLS.iter().any(|t| model_ok(t, m))),
        k => match (ORCH_CHOICES.iter().find(|(n, _)| *n == k), ORCH_NUMBERS.iter().find(|(n, _)| *n == k)) {
            (Some((_, choices)), _) => v.as_str().is_some_and(|s| choices.contains(&s)),
            (_, Some((_, range))) => v.as_i64().is_some_and(|n| range.contains(&n)),
            _ => return Err(format!("모르는 설정: orchestration.{key}")),
        },
    };
    if ok { Ok(()) } else { Err(format!("orchestration.{key}: 쓸 수 없는 값")) }
}

/// The [orchestration] table, value by value: a missing or wrongly typed value is the default (with a warning).
fn orchestration_from(t: Option<&toml::Value>, warnings: &mut Vec<String>) -> Orchestration {
    let none = toml::Table::new();
    let t = match t {
        Some(toml::Value::Table(t)) => t,
        Some(_) => {
            warnings.push("orchestration: 표여야 함".into());
            &none
        }
        None => &none,
    };
    let mut all = toml::Table::try_from(Orchestration::default()).unwrap_or_default();
    for (k, v) in t {
        match all.get(k) {
            None => warnings.push(format!("모르는 설정: orchestration.{k}")),
            Some(d) if d.same_type(v) => {
                let v = match v {
                    toml::Value::String(s) if k.ends_with("_model") && !s.chars().any(char::is_control) => s.trim().into(),
                    // Below what the field holds is as wrong as any other number out of its range.
                    toml::Value::Integer(n) => u32::try_from(*n).unwrap_or(0).into(),
                    v => v.clone(),
                };
                all.insert(k.clone(), v);
            }
            Some(_) => warnings.push(format!("orchestration.{k}: 형식이 맞지 않아 기본값")),
        }
    }
    let mut o: Orchestration = all.try_into().unwrap_or_default();
    validate_orchestration(&mut o, &|k| t.contains_key(k), warnings);
    o
}

/// Puts back the default of each value that is not one of its choices, and fills in the reviewer from its earlier
/// names where the file (`has`) has no new ones.
fn validate_orchestration(o: &mut Orchestration, has: &dyn Fn(&str) -> bool, warnings: &mut Vec<String>) {
    let d = Orchestration::default();
    let mut all = toml::Table::try_from(&*o).unwrap_or_default();
    let usual = toml::Table::try_from(&d).unwrap_or_default();
    for (name, choices) in &ORCH_CHOICES {
        if !all.get(*name).and_then(|v| v.as_str()).is_some_and(|v| choices.contains(&v)) {
            warnings.push(format!("orchestration.{name}: {} 중 하나여야 함", choices.join("·")));
            all.insert(name.to_string(), usual[*name].clone());
        }
    }
    for (name, range) in &ORCH_NUMBERS {
        if !all.get(*name).and_then(|v| v.as_integer()).is_some_and(|n| range.contains(&n)) {
            warnings.push(format!("orchestration.{name}: {}~{}", range.start(), range.end()));
            all.insert(name.to_string(), usual[*name].clone());
        }
    }
    *o = all.try_into().unwrap_or_default();
    match astra_model_ok(&o.astra_model) {
        Some(m) => o.astra_model = m,
        None => {
            warnings.push("orchestration.astra_model: 영문·숫자·._:- 64자까지".into());
            o.astra_model = d.astra_model.clone();
        }
    }
    if !chat_model_ok(&o.chat_model) {
        warnings.push("orchestration.chat_model: \"\"이거나 \"제공자/모델\"".into());
        o.chat_model = d.chat_model.clone();
    }
    // The earlier names' meaning.
    let (old_mode, old_tool, old_model, old_effort) = match o.review.as_str() {
        "neon" => ("always", "agy", NEON.to_string(), d.review_effort.clone()),
        "auto" => ("auto", "codex", o.astra_model.clone(), o.astra_effort.clone()),
        _ => ("always", "codex", o.astra_model.clone(), o.astra_effort.clone()),
    };
    let second = if o.review == "astra+neon" { "agy" } else { "none" };
    if !has("review_mode") {
        o.review_mode = old_mode.into();
    }
    if !has("review_tool") {
        o.review_tool = old_tool.into();
    }
    if !has("review_effort") {
        o.review_effort = old_effort;
    }
    if !has("review2_tool") {
        o.review2_tool = second.into();
    }
    // A model stands with its tool: one that is not said is the earlier one, or what the tool begins with.
    if !has("review_model") {
        o.review_model = if o.review_tool == old_tool { old_model } else { default_model(&o.review_tool).into() };
    }
    for (has, tool, model) in [
        (has("plan_model"), &o.plan_tool, &mut o.plan_model),
        (has("review2_model"), &o.review2_tool, &mut o.review2_model),
        (has("critic_model"), &o.critic_tool, &mut o.critic_model),
    ] {
        if !has {
            *model = default_model(tool).into();
        }
    }
    for (name, tool, model) in
        [("plan_model", &o.plan_tool, &mut o.plan_model), ("review_model", &o.review_tool, &mut o.review_model), ("review2_model", &o.review2_tool, &mut o.review2_model), ("critic_model", &o.critic_tool, &mut o.critic_model)]
    {
        if tool == "none" {
            model.clear();
        } else if !model_ok(tool, model) {
            warnings.push(format!("orchestration.{name}: {tool}에 쓸 수 없는 모델 이름"));
            *model = default_model(tool).into();
        }
    }
    o.keep_old_names();
}

impl Orchestration {
    /// The earlier names say what the new ones do, as far as they can.
    fn keep_old_names(&mut self) {
        let old = match (self.review_mode.as_str(), self.review_tool.as_str(), self.review2_tool.as_str()) {
            ("auto", "codex", "none") => Some("auto"),
            ("always", "codex", "none") => Some("astra"),
            ("always", "codex", "agy") => Some("astra+neon"),
            ("always", "agy", "none") => Some("neon"),
            _ => None,
        };
        if let Some(old) = old {
            self.review = old.into();
        }
        if self.review_tool == "codex" {
            if !self.review_model.is_empty() {
                self.astra_model = self.review_model.clone();
            }
            if self.review_effort != "auto" {
                self.astra_effort = self.review_effort.clone();
            }
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(untagged)]
pub enum Keys {
    One(String),
    Many(Vec<String>),
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Config {
    pub terminal: Terminal,
    pub theme: Theme,
    /// Read by `orchestration_from` (value by value), not by serde: see `Orchestration`.
    #[serde(skip_deserializing)]
    pub orchestration: Orchestration,
    /// Action → shortcut(s). Merged over `default_keys()`; "" turns an action's shortcut off.
    pub keys: BTreeMap<String, Keys>,
}

pub fn default_keys() -> BTreeMap<String, Keys> {
    let one = |s: &str| Keys::One(s.to_string());
    let many = |v: &[&str]| Keys::Many(v.iter().map(|s| s.to_string()).collect());
    let mut k = BTreeMap::new();
    k.insert("new-tab".into(), one("Ctrl+Shift+T"));
    k.insert("close-pane".into(), one("Ctrl+Shift+W"));
    k.insert("next-tab".into(), many(&["Ctrl+Tab", "Ctrl+PageDown"]));
    k.insert("prev-tab".into(), many(&["Ctrl+Shift+Tab", "Ctrl+PageUp"]));
    for i in 1..=9 {
        k.insert(format!("tab-{i}"), one(&format!("Ctrl+Alt+{i}")));
    }
    k.insert("split-right".into(), one("Alt+Shift+="));
    k.insert("split-down".into(), one("Alt+Shift+-"));
    for d in ["left", "right", "up", "down"] {
        let key = d[..1].to_uppercase() + &d[1..];
        k.insert(format!("focus-{d}"), one(&format!("Alt+{key}")));
        k.insert(format!("resize-{d}"), one(&format!("Alt+Shift+{key}")));
    }
    k.insert("copy".into(), many(&["Ctrl+Shift+C", "Ctrl+Insert"]));
    k.insert("paste".into(), many(&["Ctrl+V", "Ctrl+Shift+V", "Shift+Insert"]));
    k.insert("find".into(), one("Ctrl+Shift+F"));
    k.insert("scroll-page-up".into(), one("Shift+PageUp"));
    k.insert("scroll-page-down".into(), one("Shift+PageDown"));
    k.insert("scroll-top".into(), one("Ctrl+Shift+Home"));
    k.insert("scroll-bottom".into(), one("Ctrl+Shift+End"));
    k.insert("font-bigger".into(), one("Ctrl+="));
    k.insert("font-smaller".into(), one("Ctrl+-"));
    k.insert("font-reset".into(), one("Ctrl+0"));
    k.insert("reset-terminal".into(), one(""));
    k.insert("shortcuts".into(), one("Ctrl+Shift+/"));
    k.insert("settings".into(), one("Ctrl+,"));
    k.insert("theme".into(), one("Ctrl+Shift+,"));
    k.insert("palette".into(), one("Ctrl+Shift+P"));
    // Ctrl+K is the shell's "delete to end of line"; this one is free.
    k.insert("search".into(), one("Ctrl+Shift+K"));
    k.insert("toggle-chat".into(), one("Ctrl+Shift+L"));
    k.insert("toggle-pipeline".into(), one(""));
    k.insert("toggle-tracks".into(), one(""));
    // Starting an agent has no key of its own (none taken from the shell); set one if you like.
    for a in ["new-claude", "new-codex", "new-agy", "new-opencode", "home"] {
        k.insert(a.into(), one(""));
    }
    // Not Ctrl+B: Claude Code uses it (run in background), and tmux as its prefix.
    k.insert("toggle-sidebar".into(), one("Ctrl+Shift+B"));
    k
}

/// What the page receives: the effective settings plus anything worth telling the user.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Loaded {
    pub config: Config,
    pub warnings: Vec<String>,
    /// The file's own settings (false: it could not be read or parsed, and `config` is the one in force before).
    pub fresh: bool,
}

pub fn path() -> PathBuf {
    crate::paths::data_dir().join("settings.toml")
}

/// Reads `file`, writing the default file first if there is none. On a parse error, `previous` stays in force.
pub fn load(file: &Path, previous: Option<&Config>) -> Loaded {
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        // Not there: the default file is written and used. One that appeared meanwhile (an editor saving) is read
        // instead; if that cannot be read, the settings in force stay.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if let Some(dir) = file.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            match std::fs::OpenOptions::new().write(true).create_new(true).open(file) {
                Ok(mut f) => {
                    use std::io::Write;
                    let text = default_text();
                    let _ = f.write_all(text.as_bytes());
                    text
                }
                Err(_) => match std::fs::read_to_string(file) {
                    Ok(t) => t,
                    Err(e) => {
                        let warnings = vec![format!("설정 파일을 읽지 못해 이전 설정을 씁니다: {e}")];
                        return Loaded { config: previous.cloned().unwrap_or_else(with_defaults), warnings, fresh: false };
                    }
                },
            }
        }
        // There but not readable (not UTF-8, locked by an editor, access taken away): the settings in force stay, as
        // for a file that does not parse; the defaults would silently turn off a paste question or turn OSC 52 back on.
        Err(e) => {
            let warnings = vec![format!("설정 파일을 읽지 못해 이전 설정을 씁니다: {e}")];
            return Loaded { config: previous.cloned().unwrap_or_else(with_defaults), warnings, fresh: false };
        }
    };
    parse(&text, previous)
}

pub fn parse(text: &str, previous: Option<&Config>) -> Loaded {
    let mut warnings = Vec::new();
    let mut config: Config = match toml::from_str(text) {
        Ok(c) => c,
        Err(e) => {
            let first = e.to_string().lines().next().unwrap_or("").to_string();
            warnings.push(format!("설정 파일을 읽지 못해 이전 설정을 씁니다: {first}"));
            return Loaded { config: previous.cloned().unwrap_or_else(with_defaults), warnings, fresh: false };
        }
    };
    if let Ok(table) = text.parse::<toml::Table>() {
        for (k, v) in &table {
            match (k.as_str(), v) {
                ("terminal", toml::Value::Table(t)) => {
                    let known = toml::Table::try_from(Terminal::default()).unwrap_or_default();
                    for name in t.keys().filter(|n| !known.contains_key(*n)) {
                        warnings.push(format!("모르는 설정: terminal.{name}"));
                    }
                }
                ("theme", toml::Value::Table(t)) => {
                    let known = toml::Table::try_from(Theme::default()).unwrap_or_default();
                    for name in t.keys().filter(|n| !known.contains_key(*n)) {
                        warnings.push(format!("모르는 설정: theme.{name}"));
                    }
                }
                ("orchestration", _) => {}
                ("keys", _) => {}
                (other, _) => warnings.push(format!("모르는 설정: {other}")),
            }
        }
    }
    let mut keys = default_keys();
    for (action, spec) in std::mem::take(&mut config.keys) {
        if !keys.contains_key(&action) {
            warnings.push(format!("모르는 단축키 동작: {action}"));
            continue;
        }
        keys.insert(action, spec);
    }
    config.keys = keys;
    validate(&mut config.terminal, &mut warnings);
    validate_theme(&mut config.theme, &mut warnings);
    config.orchestration = orchestration_from(text.parse::<toml::Table>().ok().as_ref().and_then(|t| t.get("orchestration")), &mut warnings);
    Loaded { config, warnings, fresh: true }
}

fn with_defaults() -> Config {
    Config { terminal: Terminal::default(), theme: Theme::default(), orchestration: Orchestration::default(), keys: default_keys() }
}

fn validate(t: &mut Terminal, warnings: &mut Vec<String>) {
    let d = Terminal::default();
    if !(6.0..=48.0).contains(&t.font_size) {
        warnings.push(format!("font_size는 6~48: {} 대신 {}", t.font_size, d.font_size));
        t.font_size = d.font_size;
    }
    // xterm.js refuses line heights below 1.
    if !(1.0..=2.0).contains(&t.line_height) {
        warnings.push(format!("line_height는 1.0~2.0: {} 대신 {}", t.line_height, d.line_height));
        t.line_height = d.line_height;
    }
    if t.scrollback > 200_000 {
        warnings.push(format!("scrollback은 200000까지: {} 대신 200000", t.scrollback));
        t.scrollback = 200_000;
    }
    if !["copy-paste", "menu"].contains(&t.right_click.as_str()) {
        warnings.push(format!(
            "right_click은 \"copy-paste\" 또는 \"menu\": \"{}\" 대신 \"{}\"",
            t.right_click, d.right_click
        ));
        t.right_click = d.right_click;
    }
    if !["expanded", "always", "never"].contains(&t.status_bar.as_str()) {
        warnings.push(format!(
            "status_bar는 \"expanded\", \"always\", \"never\": \"{}\" 대신 \"{}\"",
            t.status_bar, d.status_bar
        ));
        t.status_bar = d.status_bar.clone();
    }
    if !["always", "success", "never"].contains(&t.close_on_exit.as_str()) {
        warnings.push(format!(
            "close_on_exit은 \"always\", \"success\", \"never\": \"{}\" 대신 \"{}\"",
            t.close_on_exit, d.close_on_exit
        ));
        t.close_on_exit = d.close_on_exit;
    }
    if t.font_family.trim().is_empty() {
        t.font_family = d.font_family;
    }
}

/// The file written on first run: every setting with its default, so it can be edited in place.
/// What a missing settings.toml is written as (`load`, a save into no file): `default_file`, unless the program set its
/// own at start (mine-native's company build: mine's default without the dev pipeline's parts).
static DEFAULT_TEXT: std::sync::OnceLock<fn() -> String> = std::sync::OnceLock::new();

/// Sets what a missing settings.toml is written as; once, before the first read (a later call changes nothing).
pub fn set_default_text(f: fn() -> String) {
    let _ = DEFAULT_TEXT.set(f);
}

fn default_text() -> String {
    DEFAULT_TEXT.get().map_or_else(default_file, |f| f())
}

pub fn default_file() -> String {
    let t = Terminal::default();
    let mut s = String::from("# mine 설정 — 저장하면 바로 적용됩니다.\n\n[terminal]\n");
    s += &format!("font_family = {}\n", toml_str(&t.font_family));
    s += &format!("font_size = {}\n", t.font_size);
    s += &format!("line_height = {:.1}\n", t.line_height);
    s += &format!("scrollback = {}\n", t.scrollback);
    s += &format!("cursor_blink = {}\n", t.cursor_blink);
    s += "# 우클릭: \"copy-paste\"(선택이 있으면 복사, 없으면 붙여넣기) 또는 \"menu\". Shift+우클릭은 반대.\n";
    s += &format!("right_click = {}\n", toml_str(&t.right_click));
    s += "# Ctrl+C: 선택이 있으면 복사, 없으면 중단\n";
    s += &format!("ctrl_c_copies = {}\n", t.ctrl_c_copies);
    s += "# 여러 줄 붙여넣기 전에 묻기\n";
    s += &format!("confirm_multiline_paste = {}\n", t.confirm_multiline_paste);
    s += "# 터미널 안 프로그램(tmux, vim 등)의 클립보드 쓰기 허용 (OSC 52)\n";
    s += &format!("osc52 = {}\n", t.osc52);
    s += "# 셸이 끝나면 칸 닫기: \"always\", \"success\"(종료 코드 0일 때만), \"never\"\n";
    s += &format!("close_on_exit = {}\n", toml_str(&t.close_on_exit));
    s += "# 새 탭이 시작할 폴더 (비우면 사용자 폴더, 예: \"D:\\\\work\")\n";
    s += &format!("start_dir = {}\n", toml_str(&t.start_dir));
    s += "# 글자를 선택하면 바로 복사\n";
    s += &format!("copy_on_select = {}\n", t.copy_on_select);
    s += "# mine이 뒤에 있을 때 벨(예: Claude 작업 끝)이 울리면 작업표시줄 깜빡임\n";
    s += &format!("bell_flash = {}\n", t.bell_flash);
    s += "# 아래 상태줄: \"expanded\"(사이드바 펼칠 때만), \"always\", \"never\"\n";
    s += &format!("status_bar = {}\n", toml_str(&t.status_bar));
    let th = Theme::default();
    s += "\n# 테마 (설정 단추나 Ctrl+Shift+, 로 고르면 여기에 저장됨)\n[theme]\n";
    s += "# 앱 밝기: \"dark\", \"light\", \"system\"(Windows 따라감)\n";
    s += &format!("mode = {}\n", toml_str(&th.mode));
    s += "# 색 테마: azure·tide·phosphor·volt·ember·iris(선명), ocean·forest·sunset·lavender·rose·amber·slate(클래식),\n";
    s += "# mono-white·mono-silver·mono-graphite(흑백), \"#rrggbb\", \"wallpaper\"(배경 그림에서 뽑은 색)\n";
    s += &format!("color = {}\n", toml_str(&th.color));
    s += "# 터미널 밝기: \"match\"(앱 따라감), \"dark\", \"light\"\n";
    s += &format!("term_tone = {}\n", toml_str(&th.term_tone));
    s += "# 재질: \"solid\" 또는 \"glass\"\n";
    s += &format!("material = {}\n", toml_str(&th.material));
    s += "# 유리 판 불투명도 (0.25~1)\n";
    s += &format!("chrome_opacity = {}\n", th.chrome_opacity);
    s += "# 터미널 바탕 불투명도 (0~1, 0이면 배경 그림이 그대로 비침)\n";
    s += &format!("terminal_opacity = {:.1}\n", th.terminal_opacity);
    s += "# 배경 그림 (테마 창에서 고르면 data 폴더에 복사됨, 비우면 없음)\n";
    s += &format!("wallpaper = {}\n", toml_str(&th.wallpaper));
    s += "# 에이전트 아이콘: \"character\"(캐릭터 그림) 또는 \"logo\"\n";
    s += &format!("icons = {}\n", toml_str(&th.icons));
    s += "# 배경 그림에서 뽑은 색 (color = \"wallpaper\"일 때 씀)\n";
    s += &format!("wallpaper_seed = {}\n", toml_str(&th.wallpaper_seed));
    s += "# 배경 그림 위 검정 (0~100 %)\n";
    s += &format!("wallpaper_dim = {}\n", th.wallpaper_dim);
    s += "# 배경 그림 흐림 (0~20 px)\n";
    s += &format!("wallpaper_blur = {}\n", th.wallpaper_blur);
    s += "# 배경 그림 배치: \"cover\"(채움), \"contain\"(맞춤), \"tile\"(반복), \"center\"(가운데)\n";
    s += &format!("wallpaper_fit = {}\n", toml_str(&th.wallpaper_fit));
    s += "\n# 단축키(설정 창의 단축키 탭이나 명령 팔레트에서 Tab으로도 바꿈): 키 하나 \"Ctrl+Shift+T\" 또는 여러 개 [\"Ctrl+Tab\", \"Ctrl+PageDown\"], 끄려면 \"\"\n[keys]\n";
    for (action, spec) in default_keys() {
        let v = match spec {
            Keys::One(k) => toml_str(&k),
            Keys::Many(v) => format!("[{}]", v.iter().map(|k| toml_str(k)).collect::<Vec<_>>().join(", ")),
        };
        s += &format!("{action} = {v}\n");
    }
    let o = Orchestration::default();
    s += "\n# Claude Code가 큰 일을 할 때 기획·코딩·검수를 누가, 어떤 모델로, 얼마나 깊게 (설정 창 → 오케스트레이션)\n[orchestration]\n";
    s += "# 도구: \"claude\", \"codex\", \"agy\", \"opencode\" / 모델: \"\"이면 도구가 고름\n";
    s += "# 추론: \"auto\"(Jev가 정함), \"low\", \"medium\", \"high\", \"xhigh\", \"max\"\n";
    s += "# 기획: \"auto\"(큰 일만), \"always\", \"never\"\n";
    s += &format!("plan_mode = {}\nplan_tool = {}\n", toml_str(&o.plan_mode), toml_str(&o.plan_tool));
    s += &format!("plan_model = {}\nplan_depth = {}\n", toml_str(&o.plan_model), toml_str(&o.plan_depth));
    s += "# 코딩: \"auto\"(작은 일은 Sonnet), \"opus\", \"sonnet\", \"haiku\", \"fable\"\n";
    s += &format!("coder = {}\ncode_effort = {}\n", toml_str(&o.coder), toml_str(&o.code_effort));
    s += "# 검수: \"always\", \"auto\"(큰 변경만), \"never\" / 두 번째 검수(review2)와 사용자 눈으로 점검(critic)은 \"none\"이면 안 함\n";
    s += &format!("review_mode = {}\nreview_tool = {}\n", toml_str(&o.review_mode), toml_str(&o.review_tool));
    s += &format!("review_model = {}\nreview_effort = {}\n", toml_str(&o.review_model), toml_str(&o.review_effort));
    s += &format!("review2_tool = {}\nreview2_model = {}\nreview2_effort = {}\n", toml_str(&o.review2_tool), toml_str(&o.review2_model), toml_str(&o.review2_effort));
    s += &format!("critic_tool = {}\ncritic_model = {}\ncritic_effort = {}\n", toml_str(&o.critic_tool), toml_str(&o.critic_model), toml_str(&o.critic_effort));
    s += "# 검수가 \"auto\"일 때 사소한 건 가벼운 모델(Carbon)에 맡길지 / 고치기 최대 횟수 (1~3)\n";
    s += &format!("allow_carbon = {}\nmax_fix_rounds = {}\n", o.allow_carbon, o.max_fix_rounds);
    s += "# \"auto\"를 Jev가 정할지 (headroom과 OPENCODE_API_KEY가 있을 때) / Jev가 못 정했을 때의 추론\n";
    s += &format!("use_jev = {}\njev_unsure = {}\n", o.use_jev, toml_str(&o.jev_unsure));
    s += "# 한도를 몇 % 쓰면 그 도구를 쉬게 할지 (주간, Codex 주간, 5시간) / 그때: \"other\"(다른 도구), \"claude\", \"ask\"(물어보기)\n";
    s += &format!("max_weekly = {}\nmax_weekly_codex = {}\nmax_five_hour = {}\n", o.max_weekly, o.max_weekly_codex, o.max_five_hour);
    s += &format!("over_limit = {}\n", toml_str(&o.over_limit));
    s += "# 단톡방에서 AI들이 이야기할지 (OpenCode가 연결됐을 때만)\n";
    s += &format!("progress_chat = {}\n", o.progress_chat);
    s += "# 그 말을 쓸 OpenCode 모델: \"\"이면 알아서 고름, 아니면 `opencode models`에 나온 이름\n";
    s += &format!("chat_model = {}\n", toml_str(&o.chat_model));
    s += "# 펼친 사이드바에 어떤 AI가 언제 일했는지 보일지 / 모양: \"today\"(오늘 전체와 최근 15분), \"one\"(한 줄로 모으기)\n";
    s += &format!("show_tracks = {}\ntracks_style = {}\n", o.show_tracks, toml_str(&o.tracks_style));
    s
}

fn toml_str(s: &str) -> String {
    toml::Value::String(s.to_string()).to_string()
}

/// Calls `changed` (from a background thread) whenever `file` is written, renamed in or replaced.
/// Uses a directory change notification, so it costs nothing while idle.
pub fn watch(file: PathBuf, changed: impl Fn() + Send + 'static) {
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
        FindFirstChangeNotificationW, FindNextChangeNotification,
    };
    use windows_sys::Win32::System::Threading::{INFINITE, WaitForSingleObject};
    let Some(dir) = file.parent().map(Path::to_path_buf) else { return };
    let _ = std::thread::Builder::new().name("settings-watch".into()).spawn(move || {
        let wide: Vec<u16> = dir.to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
        let h = unsafe {
            FindFirstChangeNotificationW(
                wide.as_ptr(),
                0,
                FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_SIZE,
            )
        };
        if h.is_null() || h == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
            return;
        }
        let stamp = |f: &Path| std::fs::metadata(f).ok().map(|m| (m.modified().ok(), m.len()));
        let mut last = stamp(&file);
        loop {
            unsafe { WaitForSingleObject(h, INFINITE) };
            // Editors often write in two steps; let them finish.
            std::thread::sleep(std::time::Duration::from_millis(150));
            // Watching again before looking: a save landing while this one is handled signals anew (re-arming after
            // the look would swallow it).
            if unsafe { FindNextChangeNotification(h) } == 0 {
                return;
            }
            let mut now = stamp(&file);
            // Empty: maybe a save halfway through (an editor that empties the file first). Looked at again a moment
            // later; still empty, it is meant (the defaults).
            if now.is_some_and(|(_, len)| len == 0) {
                std::thread::sleep(std::time::Duration::from_millis(400));
                now = stamp(&file);
            }
            if now != last && now.is_some() {
                last = now;
                changed();
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_saved_with_a_byte_order_mark_reads() {
        // Some editors save UTF-8 with a BOM in front.
        let l = parse("\u{feff}[terminal]\nfont_size = 15\n", None);
        assert!(l.fresh, "{:?}", l.warnings);
        assert_eq!(l.config.terminal.font_size, 15.);
        // A save over it changes the value in its [terminal] (no second [terminal] after a header the BOM hid).
        let dir = std::env::temp_dir().join(format!("nook-bom-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("settings.toml");
        std::fs::write(&f, "\u{feff}# mine\n[terminal]\nfont_size = 15\n").unwrap();
        let m = serde_json::json!({"font_size": 16}).as_object().unwrap().clone();
        patch_section(&f, "terminal", &m).unwrap();
        let text = std::fs::read_to_string(&f).unwrap();
        assert_eq!(text.matches("[terminal]").count(), 1, "{text}");
        let l = parse(&text, None);
        assert!(l.fresh && l.config.terminal.font_size == 16., "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unreadable_file_keeps_the_settings_in_force() {
        let dir = std::env::temp_dir().join(format!("nook-config-unreadable-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("settings.toml");
        std::fs::write(&f, b"[terminal]\nconfirm_multiline_paste = true\n\xff").unwrap();
        let mut before = with_defaults();
        before.terminal.confirm_multiline_paste = true;
        before.terminal.osc52 = false;
        let l = load(&f, Some(&before));
        assert_eq!(l.config, before);
        assert!(l.warnings[0].starts_with("설정 파일을 읽지 못해"), "{:?}", l.warnings);
        // Still there, not replaced by the default file.
        assert!(std::fs::read(&f).unwrap().ends_with(b"\xff"));
        std::fs::remove_file(&f).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn theme_defaults_and_bad_values() {
        let l = parse("", None);
        assert_eq!(l.config.theme, Theme::default());
        let l = parse(
            "[theme]\nmode = \"neon\"\ncolor = \"#12345\"\nchrome_opacity = 3\nwallpaper = \"..\\\\x.png\"\nsparkle = 1\n",
            None,
        );
        assert_eq!(l.config.theme, Theme::default());
        assert_eq!(l.warnings.len(), 5, "{:?}", l.warnings);
        let l = parse(
            "[theme]\nmode = \"light\"\ncolor = \"#AbCdEf\"\nterminal_opacity = 0.8\nwallpaper = \"wallpaper.jpg\"\n",
            None,
        );
        assert!(l.warnings.is_empty(), "{:?}", l.warnings);
        assert_eq!(l.config.theme.color, "#AbCdEf");
        assert_eq!(l.config.theme.wallpaper, "wallpaper.jpg");
        // The default file round-trips without warnings.
        assert!(parse(&default_file(), None).warnings.is_empty());
        // An older nook's theme id reads as today's, quietly.
        let l = parse("[theme]\ncolor = \"aynx\"\n", None);
        assert!(l.warnings.is_empty(), "{:?}", l.warnings);
        assert_eq!(l.config.theme.color, "azure");
        // Picture settings: whole numbers in range, a known fit; anything else back to the default with a warning.
        let l = parse("[theme]\nwallpaper_dim = 55.4\nwallpaper_blur = 20\nwallpaper_fit = \"tile\"\n", None);
        assert!(l.warnings.is_empty(), "{:?}", l.warnings);
        assert_eq!(
            (l.config.theme.wallpaper_dim, l.config.theme.wallpaper_blur, l.config.theme.wallpaper_fit.as_str()),
            (55.0, 20.0, "tile")
        );
        let l = parse("[theme]\nwallpaper_dim = -1\nwallpaper_blur = 21\nwallpaper_fit = \"stretch\"\n", None);
        assert_eq!(l.warnings.len(), 3, "{:?}", l.warnings);
        assert_eq!(l.config.theme, Theme::default());
    }

    #[test]
    fn orchestration_defaults_and_bad_values() {
        assert_eq!(Orchestration::default().review, "astra", "the user: review with Astra only");
        let l = parse("[orchestration]\nreview = \"astra+neon\"\nmax_fix_rounds = 3\n", None);
        assert!(l.warnings.is_empty(), "{:?}", l.warnings);
        assert_eq!((l.config.orchestration.review.as_str(), l.config.orchestration.max_fix_rounds), ("astra+neon", 3));
        // A wrong type costs only that value, not the rest of the file.
        let typed = parse("[terminal]\nfont_size = 18\n[orchestration]\nmax_fix_rounds = -1\nprogress_chat = false\nallow_carbon = \"yes\"\n", None);
        assert_eq!(typed.config.terminal.font_size, 18.0);
        assert!(!typed.config.orchestration.progress_chat);
        assert_eq!((typed.config.orchestration.max_fix_rounds, typed.config.orchestration.allow_carbon), (2, false));
        assert_eq!(astra_model_ok("\u{1c}gpt-6.4-astra"), None, "control characters are refused, as in Python");
        assert_eq!(astra_model_ok("  gpt-6.4-astra "), Some("gpt-6.4-astra".into()));
        assert!(!l.config.orchestration.allow_carbon, "Carbon off by default");
        assert_eq!(l.config.orchestration.astra_model, "gpt-6.3-astra");
        let bad = parse(
            "[orchestration]\nplan_mode = \"sometimes\"\nmax_fix_rounds = 4\nastra_model = \"gpt x; rm\"\nnope = 1\n",
            None,
        );
        assert_eq!(bad.config.orchestration, Orchestration::default());
        assert_eq!(bad.warnings.len(), 4, "{:?}", bad.warnings);
        // The reviewer's earlier names mean what they did, and the new ones win.
        let who = |t: &str| {
            let l = parse(&format!("[orchestration]\n{t}"), None);
            assert!(l.warnings.is_empty(), "{t}: {:?}", l.warnings);
            let o = l.config.orchestration;
            [o.review_mode, o.review_tool, o.review_model, o.review_effort, o.review2_tool, o.review2_model, o.review].join(" ")
        };
        assert_eq!(who(""), "always codex gpt-6.3-astra high none  astra");
        assert_eq!(who("review = \"astra\"\nastra_model = \"gpt-7\"\nastra_effort = \"xhigh\"\n"), "always codex gpt-7 xhigh none  astra");
        assert_eq!(who("review = \"astra+neon\"\n"), "always codex gpt-6.3-astra high agy gemini-4-neon astra+neon");
        assert_eq!(who("review = \"neon\"\nastra_effort = \"xhigh\"\n"), "always agy gemini-4-neon high none  neon");
        assert_eq!(who("review = \"auto\"\n"), "auto codex gpt-6.3-astra high none  auto");
        assert_eq!(who("review = \"astra\"\nreview_tool = \"claude\"\n"), "always claude opus high none  astra");
        assert_eq!(who("review_tool = \"opencode\"\nreview_model = \"a/b\"\nreview2_tool = \"codex\"\n"), "always opencode a/b high codex gpt-6.3-astra astra");
        // A model goes into a command: nothing but a name, and one its tool can have.
        for (tool, model) in [("codex", "-x"), ("codex", "a b"), ("agy", "a;b"), ("agy", "$(x)"), ("claude", "gpt-7"), ("opencode", "plain"), ("opencode", "a/b`c`"), ("codex", "a\\nb")] {
            let l = parse(&format!("[orchestration]\nplan_tool = \"{tool}\"\nplan_model = \"{model}\"\n"), None);
            assert_eq!((l.warnings.len(), l.config.orchestration.plan_model.as_str()), (1, default_model(tool)), "{tool} {model}");
        }
        assert!(!Orchestration::default().show_tracks, "off until chosen");
        let t = parse("[orchestration]\nshow_tracks = true\ntracks_style = \"one\"\n", None);
        assert!(t.warnings.is_empty() && t.config.orchestration.show_tracks && t.config.orchestration.tracks_style == "one");
        let t = parse("[orchestration]\nshow_tracks = \"on\"\ntracks_style = \"two\"\n", None);
        assert_eq!((t.warnings.len(), t.config.orchestration), (2, Orchestration::default()));
        let zero = parse("[orchestration]\nmax_fix_rounds = 0\nastra_model = \"\"\n", None);
        assert_eq!((zero.config.orchestration.max_fix_rounds, zero.config.orchestration.astra_model.as_str()), (2, "gpt-6.3-astra"));
    }

    #[test]
    fn patching_orchestration_keeps_comments_and_refuses_bad_values() {
        let dir = std::env::temp_dir().join(format!("mine-orch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("settings.toml");
        std::fs::write(&f, default_file()).unwrap();
        let m = |j: serde_json::Value| j.as_object().unwrap().clone();
        patch_section(&f, "orchestration", &m(serde_json::json!({"allow_carbon": true, "max_fix_rounds": 3, "astra_model": "gpt-6.4-astra"}))).unwrap();
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.contains("# 두 번째") || text.contains("고치기 최대 횟수"), "comments kept");
        assert_eq!(parse(&text, None).config.orchestration.review_model, "gpt-6.4-astra", "an older window's choice counts");
        // A file from before the new names: one of them saved brings the others along, the earlier ones kept in step.
        let old = dir.join("old.toml");
        // The earlier window saves one of its names into a file with only the new ones: the rest stays as it was.
        std::fs::write(&old, "[orchestration]\nreview_mode = \"auto\"\nreview_effort = \"max\"\n").unwrap();
        patch_section(&old, "orchestration", &m(serde_json::json!({"astra_model": "gpt-7"}))).unwrap();
        let o = parse(&std::fs::read_to_string(&old).unwrap(), None).config.orchestration;
        assert_eq!((o.review_mode.as_str(), o.review_model.as_str(), o.review_effort.as_str()), ("auto", "gpt-7", "max"));
        // (Also where a hand left another value under an earlier name.)
        std::fs::write(&old, "[orchestration]\nastra_effort = \"low\"\nreview_effort = \"max\"\n").unwrap();
        patch_section(&old, "orchestration", &m(serde_json::json!({"astra_model": "gpt-7"}))).unwrap();
        assert_eq!(parse(&std::fs::read_to_string(&old).unwrap(), None).config.orchestration.review_effort, "max");
        std::fs::write(&old, "[orchestration]\nreview = \"astra+neon\" # who\nastra_effort = \"xhigh\"\n").unwrap();
        patch_section(&old, "orchestration", &m(serde_json::json!({"review2_tool": "none", "review2_model": ""}))).unwrap();
        let t = std::fs::read_to_string(&old).unwrap();
        assert!(t.contains("review = \"astra\" # who") && t.contains("review_effort = \"xhigh\"") && !t.contains("astra_model"), "{t}");
        patch_section(&old, "orchestration", &m(serde_json::json!({"review_tool": "claude", "review_model": "sonnet"}))).unwrap();
        let o = parse(&std::fs::read_to_string(&old).unwrap(), None).config.orchestration;
        assert_eq!((o.review_tool.as_str(), o.review_model.as_str(), o.review_effort.as_str()), ("claude", "sonnet", "xhigh"));
        assert!(patch_section(&old, "orchestration", &m(serde_json::json!({"review_tool": "opencode"}))).is_err(), "a tool without its model");
        assert!(patch_section(&old, "orchestration", &m(serde_json::json!({"max_weekly": 5}))).is_err());
        assert!(patch_section(&old, "orchestration", &m(serde_json::json!({"plan_model": "x; rm"}))).is_err());
        let o = parse(&text, None).config.orchestration;
        assert_eq!((o.allow_carbon, o.max_fix_rounds, o.astra_model.as_str()), (true, 3, "gpt-6.4-astra"));
        assert!(patch_section(&f, "orchestration", &m(serde_json::json!({"max_fix_rounds": 9}))).is_err());
        assert!(patch_section(&f, "orchestration", &m(serde_json::json!({"review": "carbon"}))).is_err());
        assert!(patch_section(&f, "orchestration", &m(serde_json::json!({"who": "x"}))).is_err());
        assert!(patch_section(&f, "orchestration", &m(serde_json::json!({"allow_carbon": "yes"}))).is_err());
        let arr = dir.join("arr.toml");
        std::fs::write(&arr, "[[orchestration]]\nreview = \"neon\"\n").unwrap();
        assert!(patch_section(&arr, "orchestration", &m(serde_json::json!({"max_fix_rounds": 3}))).is_err(), "an array is not replaced");
        assert_eq!(std::fs::read_to_string(&arr).unwrap(), "[[orchestration]]\nreview = \"neon\"\n");
        assert_eq!(std::fs::read_to_string(&f).unwrap(), text, "refused changes leave the file as it was");
        // A file that already has a bad model: another bad one is still refused.
        let bad = text.replace("astra_model = \"gpt-6.4-astra\"", "astra_model = \"bad model\"");
        std::fs::write(&f, &bad).unwrap();
        assert!(patch_section(&f, "orchestration", &m(serde_json::json!({"astra_model": "another bad model"}))).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn patching_a_section_checks_values() {
        let dir = std::env::temp_dir().join(format!("nook-sect-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("settings.toml");
        std::fs::write(&f, "# note\n[terminal]\nfont_size = 14 # mine\n").unwrap();
        let m = |j: serde_json::Value| j.as_object().unwrap().clone();
        patch_section(&f, "terminal", &m(serde_json::json!({"font_size": 16, "copy_on_select": true}))).unwrap();
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.contains("font_size = 16 # mine"), "{text}");
        assert!(parse(&text, None).config.terminal.copy_on_select);
        // Out of range or unknown: refused, file unchanged.
        assert!(patch_section(&f, "terminal", &m(serde_json::json!({"font_size": 300}))).is_err());
        assert!(patch_section(&f, "terminal", &m(serde_json::json!({"sparkle": 1}))).is_err());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), text);
        patch_section(&f, "keys", &m(serde_json::json!({"find": ["Ctrl+F", "Ctrl+Shift+F"], "copy": ""}))).unwrap();
        let l = parse(&std::fs::read_to_string(&f).unwrap(), None);
        assert_eq!(l.config.keys["find"], Keys::Many(vec!["Ctrl+F".into(), "Ctrl+Shift+F".into()]));
        assert_eq!(l.config.keys["copy"], Keys::One(String::new()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn patching_the_theme_keeps_everything_else() {
        let dir = std::env::temp_dir().join(format!("nook-theme-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("settings.toml");
        let original =
            "# my notes\n[terminal]\nfont_size = 16 # big\n\n[theme]\n# keep me\nmode = \"dark\" # was dark\n";
        std::fs::write(&f, original).unwrap();
        let t = Theme {
            mode: "light".into(),
            chrome_opacity: 0.5,
            wallpaper_dim: 25.0,
            wallpaper_blur: 6.0,
            wallpaper_fit: "center".into(),
            ..Theme::default()
        };
        patch_theme(&f, &t).unwrap();
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.starts_with("# my notes\n[terminal]\nfont_size = 16 # big\n"), "{text}");
        assert!(text.contains("# keep me\nmode = \"light\" # was dark\n"), "{text}");
        assert!(text.contains("chrome_opacity = 0.5\n"), "{text}");
        assert!(text.contains("wallpaper_dim = 25\nwallpaper_blur = 6\nwallpaper_fit = \"center\"\n"), "{text}");
        assert_eq!(parse(&text, None).config.theme, t);
        // An inline table keeps its keys.
        std::fs::write(&f, "theme = { mode = \"light\", color = \"rose\" }\n[terminal]\nfont_size = 15\n").unwrap();
        patch_theme(&f, &Theme { mode: "dark".into(), ..Theme::default() }).unwrap();
        let back = parse(&std::fs::read_to_string(&f).unwrap(), None);
        assert_eq!(back.config.theme.mode, "dark");
        assert_eq!(back.config.terminal.font_size, 15.0);
        // A file nook cannot read as settings (wrong type) is left alone.
        std::fs::write(&f, "[terminal]\nfont_size = \"big\"\n").unwrap();
        assert!(patch_theme(&f, &t).is_err());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "[terminal]\nfont_size = \"big\"\n");
        // A file with a syntax error is left alone.
        std::fs::write(&f, "[terminal\nfont_size = 1").unwrap();
        assert!(patch_theme(&f, &t).is_err());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "[terminal\nfont_size = 1");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn default_file_parses_back_to_the_defaults_without_warnings() {
        let l = parse(&default_file(), None);
        assert!(l.warnings.is_empty(), "{:?}", l.warnings);
        assert_eq!(l.config, with_defaults());
    }

    #[test]
    fn partial_file_keeps_other_defaults_and_overrides_keys() {
        let l =
            parse("[terminal]\nfont_size = 16\n[keys]\nfind = \"\"\nnew-tab = [\"Ctrl+T\", \"Ctrl+Shift+T\"]\n", None);
        assert!(l.warnings.is_empty(), "{:?}", l.warnings);
        assert_eq!(l.config.terminal.font_size, 16.0);
        assert_eq!(l.config.terminal.scrollback, 10_000);
        assert_eq!(l.config.keys["find"], Keys::One(String::new()));
        assert_eq!(l.config.keys["new-tab"], Keys::Many(vec!["Ctrl+T".into(), "Ctrl+Shift+T".into()]));
        assert_eq!(l.config.keys["copy"], default_keys()["copy"]);
    }

    #[test]
    fn bad_values_fall_back_with_warnings() {
        let l = parse(
            "[terminal]\nfont_size = 200\nline_height = 0.9\nright_click = \"x\"\ncolour = 1\n[keys]\nfly = \"Ctrl+F\"\n[extra]\n",
            None,
        );
        assert_eq!(l.config.terminal.font_size, 14.0);
        assert_eq!(l.config.terminal.right_click, "copy-paste");
        assert_eq!(l.config.terminal.line_height, 1.0);
        assert_eq!(l.warnings.len(), 6, "{:?}", l.warnings);
    }

    #[test]
    fn status_bar_choices() {
        for v in ["expanded", "always", "never"] {
            let l = parse(&format!("[terminal]\nstatus_bar = \"{v}\"\n"), None);
            assert!(l.warnings.is_empty(), "{:?}", l.warnings);
            assert_eq!(l.config.terminal.status_bar, v);
        }
        let l = parse("[terminal]\nstatus_bar = \"rail\"\n", None);
        assert_eq!(l.config.terminal.status_bar, "never");
        assert_eq!(l.warnings.len(), 1, "{:?}", l.warnings);
    }

    #[test]
    fn broken_file_keeps_the_previous_settings() {
        let prev = parse("[terminal]\nfont_size = 18\n", None).config;
        let l = parse("[terminal\nfont_size = ", Some(&prev));
        assert_eq!(l.config.terminal.font_size, 18.0);
        assert_eq!(l.warnings.len(), 1);
    }

    #[test]
    fn watcher_reports_a_save() {
        let dir = std::env::temp_dir().join(format!("nook-watch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("settings.toml");
        std::fs::write(&f, "[terminal]\n").unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        watch(f.clone(), move || {
            let _ = tx.send(());
        });
        std::thread::sleep(std::time::Duration::from_millis(150));
        std::fs::write(dir.join("other.txt"), "x").unwrap();
        assert!(rx.recv_timeout(std::time::Duration::from_millis(600)).is_err(), "other files do not count");
        std::fs::write(&f, "[terminal]\nfont_size = 15\n").unwrap();
        assert!(rx.recv_timeout(std::time::Duration::from_secs(3)).is_ok(), "a save is reported");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn first_load_writes_the_default_file() {
        let dir = std::env::temp_dir().join(format!("nook-cfg-{}", std::process::id()));
        let f = dir.join("settings.toml");
        let l = load(&f, None);
        assert!(f.is_file());
        assert!(l.warnings.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_save_never_lays_a_change_over_an_empty_or_missing_read() {
        let dir = std::env::temp_dir().join(format!("nook-cfg-empty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.toml");
        // Empty (an editor halfway through saving): refused, left as it is.
        std::fs::write(&file, "").unwrap();
        let mut v = serde_json::Map::new();
        v.insert("cursor_blink".into(), serde_json::Value::Bool(false));
        assert!(patch_section(&file, "terminal", &v).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "");
        // Not there at all: the default file with the change.
        std::fs::remove_file(&file).unwrap();
        patch_section(&file, "terminal", &v).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("cursor_blink = false"), "{text}");
        // No temp files left behind.
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".tmp")).collect();
        assert!(left.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
