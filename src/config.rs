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
            status_bar: "expanded".into(),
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
    /// How opaque the terminal background is, 0.5–1.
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
    if !(0.5..=1.0).contains(&t.terminal_opacity) {
        warnings.push(format!("theme.terminal_opacity는 0.5~1: {} 대신 {}", t.terminal_opacity, d.terminal_opacity));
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
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(_) if !file.exists() => default_file(),
        Err(e) => return Err(e.to_string()),
    };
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
    write_atomic(file, &doc.to_string())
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

fn write_atomic(file: &Path, text: &str) -> Result<(), String> {
    let tmp = file.with_extension("toml.tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, file).map_err(|e| e.to_string())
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
        _ => return Err(format!("모르는 설정 묶음: {section}")),
    };
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(_) if !file.exists() => default_file(),
        Err(e) => return Err(e.to_string()),
    };
    let mut doc: DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| {
        format!("settings.toml에 문법 오류가 있어 저장하지 않았습니다: {}", e.to_string().lines().next().unwrap_or(""))
    })?;
    refuse_unreadable(&text)?;
    to_table(&mut doc, section);
    let table = doc[section].as_table_mut().ok_or("table")?;
    for (key, v) in values {
        if !known.contains(key) {
            return Err(format!("모르는 설정: {section}.{key}"));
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
    let new_text = doc.to_string();
    let before = parse(&text, None).warnings;
    if let Some(w) = parse(&new_text, None).warnings.into_iter().find(|w| !before.contains(w)) {
        return Err(w);
    }
    write_atomic(file, &new_text)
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
}

pub fn path() -> PathBuf {
    crate::paths::data_dir().join("settings.toml")
}

/// Reads `file`, writing the default file first if there is none. On a parse error, `previous` stays in force.
pub fn load(file: &Path, previous: Option<&Config>) -> Loaded {
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(_) => {
            if !file.exists() {
                if let Some(dir) = file.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = std::fs::write(file, default_file());
            }
            default_file()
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
            return Loaded { config: previous.cloned().unwrap_or_else(with_defaults), warnings };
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
    Loaded { config, warnings }
}

fn with_defaults() -> Config {
    Config { terminal: Terminal::default(), theme: Theme::default(), keys: default_keys() }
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
    s += "# 터미널 바탕 불투명도 (0.5~1)\n";
    s += &format!("terminal_opacity = {:.1}\n", th.terminal_opacity);
    s += "# 배경 그림 (테마 창에서 고르거나 랜덤으로 받으면 data 폴더에 복사됨, 비우면 없음)\n";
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
            let now = stamp(&file);
            if now != last && now.is_some() {
                last = now;
                changed();
            }
            if unsafe { FindNextChangeNotification(h) } == 0 {
                return;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(l.config.terminal.status_bar, "expanded");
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
}
