//! Shortcuts from settings.toml's [keys] (mine's ui/keymap.js and its tests): "Ctrl+Shift+T", "Alt+Shift+=",
//! "Ctrl++", several per action, "" for none. Matched on the key, not the character it types, so they work the same
//! with the Korean IME on; modifiers must match exactly.
//!
//! gpui reports Shift with a digit or symbol key as the character it types with Shift taken off (Shift+= is "+",
//! Shift+/ is "?"); `combo_of` puts the key and Shift back (US and Korean layouts).

use std::collections::BTreeMap;

use gpui::Keystroke;
use nook::config::Keys;

use crate::layout::Side;
use crate::workspace::Action;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Combo {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    /// gpui's key name: "t", "3", "f11", "=", "/", "left", "pageup", "space" ...
    pub key: String,
}

/// mine's actions this window has, in mine's order, with mine's labels (the shortcut list).
pub const ACTIONS: &[(&str, &str)] = &[
    ("new-tab", "새 탭"),
    ("close-pane", "칸 닫기"),
    ("next-tab", "다음 탭"),
    ("prev-tab", "이전 탭"),
    ("tab-1", "1번 탭"),
    ("tab-2", "2번 탭"),
    ("tab-3", "3번 탭"),
    ("tab-4", "4번 탭"),
    ("tab-5", "5번 탭"),
    ("tab-6", "6번 탭"),
    ("tab-7", "7번 탭"),
    ("tab-8", "8번 탭"),
    ("tab-9", "마지막 탭"),
    ("split-right", "오른쪽으로 분할"),
    ("split-down", "아래로 분할"),
    ("focus-left", "왼쪽 칸"),
    ("focus-right", "오른쪽 칸"),
    ("focus-up", "위 칸"),
    ("focus-down", "아래 칸"),
    ("resize-left", "칸 왼쪽으로"),
    ("resize-right", "칸 오른쪽으로"),
    ("resize-up", "칸 위로"),
    ("resize-down", "칸 아래로"),
    ("copy", "복사"),
    ("paste", "붙여넣기"),
    ("find", "찾기"),
    ("scroll-page-up", "한 화면 위로"),
    ("scroll-page-down", "한 화면 아래로"),
    ("scroll-top", "맨 위로"),
    ("scroll-bottom", "맨 아래로"),
    ("font-bigger", "글자 크게"),
    ("font-smaller", "글자 작게"),
    ("font-reset", "글자 크기 처음대로"),
    ("reset-terminal", "터미널 초기화"),
    ("shortcuts", "단축키 보기"),
    ("settings", "설정"),
    ("toggle-sidebar", "사이드바 펼치기·접기"),
    ("theme", "테마"),
    ("palette", "명령 팔레트"),
    ("search", "모두 찾기"),
    ("new-claude", "Claude 새 탭"),
    ("new-codex", "Codex 새 탭"),
    ("new-agy", "agy 새 탭"),
    ("new-opencode", "OpenCode 새 탭"),
    ("toggle-chat", "사이드 채팅"),
    ("toggle-pipeline", "파이프라인"),
    ("toggle-tracks", "오케스트레이션 표시"),
    ("home", "홈"),
];

/// The actions this build has, in ACTIONS' order (the company build has no pipeline panel).
pub fn actions() -> impl Iterator<Item = &'static (&'static str, &'static str)> {
    ACTIONS.iter().filter(|(id, _)| !(crate::COMPANY && matches!(*id, "toggle-pipeline" | "toggle-tracks")))
}

/// The action a [keys] name runs here (None: one this window does not have yet, e.g. the palette).
pub fn action_of(name: &str) -> Option<Action> {
    let side = |s: &str| match s {
        "left" => Some(Side::Left),
        "right" => Some(Side::Right),
        "up" => Some(Side::Up),
        "down" => Some(Side::Down),
        _ => None,
    };
    Some(match name {
        "new-tab" => Action::NewTab,
        "close-pane" => Action::ClosePane,
        "next-tab" => Action::NextTab,
        "prev-tab" => Action::PrevTab,
        "split-right" => Action::SplitRight,
        "split-down" => Action::SplitDown,
        "copy" => Action::Copy,
        "paste" => Action::Paste,
        "find" => Action::Find,
        "scroll-page-up" => Action::ScrollPageUp,
        "scroll-page-down" => Action::ScrollPageDown,
        "scroll-top" => Action::ScrollTop,
        "scroll-bottom" => Action::ScrollBottom,
        "font-bigger" => Action::FontBigger,
        "font-smaller" => Action::FontSmaller,
        "font-reset" => Action::FontReset,
        "reset-terminal" => Action::ResetTerminal,
        "shortcuts" => Action::Shortcuts,
        "home" => Action::Home,
        "toggle-sidebar" => Action::ToggleSidebar,
        "new-claude" => Action::NewAgent(nook::agents::Kind::Claude),
        "new-codex" => Action::NewAgent(nook::agents::Kind::Codex),
        "new-agy" => Action::NewAgent(nook::agents::Kind::Agy),
        "new-opencode" => Action::NewAgent(nook::agents::Kind::Opencode),
        "settings" => Action::Settings,
        "theme" => Action::Theme,
        "palette" => Action::Palette(false),
        "toggle-chat" => Action::ToggleChat,
        "toggle-pipeline" if !crate::COMPANY => Action::TogglePipeline,
        "toggle-tracks" if !crate::COMPANY => Action::ToggleTracks,
        "search" => Action::Palette(true),
        _ => {
            if let Some(n) = name.strip_prefix("tab-").and_then(|n| n.parse::<usize>().ok()).filter(|n| (1..=9).contains(n)) {
                Action::Tab(n)
            } else if let Some(s) = name.strip_prefix("focus-").and_then(side) {
                Action::Focus(s)
            } else {
                Action::Resize(name.strip_prefix("resize-").and_then(side)?)
            }
        }
    })
}

/// Whether a combo may be a shortcut: with Ctrl or Alt, a function key, or Shift with Insert/PageUp/PageDown/Home/End
/// (the terminal's paste and scroll keys). Never Ctrl+C (the interrupt, and smart copy) or Ctrl+Space (an IME's
/// switch): taken for a shortcut they would be gone from every pane.
pub fn usable(c: &Combo) -> bool {
    let f_key = c.key.starts_with('f') && c.key[1..].parse::<u8>().is_ok_and(|n| (1..=24).contains(&n));
    let shift_nav = c.shift && ["insert", "pageup", "pagedown", "home", "end"].contains(&c.key.as_str());
    let reserved = c.ctrl && !c.alt && ((c.key == "c" && !c.shift) || c.key == "space");
    (c.ctrl || c.alt || f_key || shift_nav) && !reserved
}

/// "Ctrl+Shift+T" → the combo, or None if it is not a key mine understands.
pub fn parse(s: &str) -> Option<Combo> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let mut parts: Vec<&str> = s.split('+').map(str::trim).collect();
    // "Ctrl++" means Ctrl and the plus key.
    if s.ends_with("++") {
        parts.truncate(parts.len() - 2);
        parts.push("+");
    }
    let mut c = Combo { ctrl: false, shift: false, alt: false, key: String::new() };
    let last = parts.len() - 1;
    for (i, p) in parts.iter().enumerate() {
        let lower = p.to_ascii_lowercase();
        match (i == last, lower.as_str()) {
            (false, "ctrl" | "control") => c.ctrl = true,
            (false, "shift") => c.shift = true,
            (false, "alt") => c.alt = true,
            (true, _) => c.key = key_name(p)?,
            _ => return None,
        }
    }
    Some(c)
}

fn key_name(p: &str) -> Option<String> {
    let lower = p.to_ascii_lowercase();
    let mut chars = lower.chars();
    if let (Some(ch), None) = (chars.next(), chars.next())
        && ch.is_ascii_alphanumeric()
    {
        return Some(lower);
    }
    // F1 to F24 as written (not "F01").
    if let Some(digits) = lower.strip_prefix('f')
        && let Ok(n) = digits.parse::<u32>()
        && (1..=24).contains(&n)
        && n.to_string() == digits
    {
        return Some(lower);
    }
    let named = match lower.as_str() {
        "=" | "+" => "=",
        "-" => "-",
        "[" => "[",
        "]" => "]",
        "/" | "?" => "/",
        "\\" => "\\",
        "," => ",",
        "." => ".",
        ";" => ";",
        "'" => "'",
        "`" => "`",
        "left" | "right" | "up" | "down" | "tab" | "enter" | "space" | "backspace" | "insert" | "delete" | "home" | "end" | "pageup"
        | "pagedown" => lower.as_str(),
        "esc" | "escape" => "escape",
        _ => return None,
    };
    Some(named.to_string())
}

/// The key under a shifted character (US and Korean layouts).
fn unshifted(key: &str) -> Option<&'static str> {
    Some(match key {
        "!" => "1",
        "@" => "2",
        "#" => "3",
        "$" => "4",
        "%" => "5",
        "^" => "6",
        "&" => "7",
        "*" => "8",
        "(" => "9",
        ")" => "0",
        "_" => "-",
        "+" => "=",
        "{" => "[",
        "}" => "]",
        "|" => "\\",
        ":" => ";",
        "\"" => "'",
        "<" => ",",
        ">" => ".",
        "?" => "/",
        "~" => "`",
        _ => return None,
    })
}

/// The key and modifiers of a keystroke, as [keys] writes them. None: the Windows key, or Ctrl+Alt typing a character
/// (AltGr on some layouts: `{` on German AltGr+7 is text, not a shortcut).
pub fn combo_of(k: &Keystroke) -> Option<Combo> {
    let m = &k.modifiers;
    if m.platform || m.function {
        return None;
    }
    let key = k.key.to_ascii_lowercase();
    if m.control && m.alt && k.key_char.as_ref().is_some_and(|c| !c.eq_ignore_ascii_case(&key)) {
        return None;
    }
    let (key, shift) = match unshifted(&key) {
        Some(base) => (base.to_string(), true),
        None => (key, m.shift),
    };
    Some(Combo { ctrl: m.control, shift, alt: m.alt, key })
}

pub struct Keymap {
    list: Vec<(Combo, Action)>,
    shown: BTreeMap<String, Vec<String>>,
    /// Keys that could not be read ("읽을 수 없는 키: copy = Ctrl+Hyper").
    pub problems: Vec<String>,
}

impl Keymap {
    /// From the effective [keys] table (mine's defaults with the file's entries over them).
    pub fn compile(keys: &BTreeMap<String, Keys>) -> Keymap {
        let mut km = Keymap { list: Vec::new(), shown: BTreeMap::new(), problems: Vec::new() };
        // Which action took each key first.
        let mut owners: Vec<(Combo, &str)> = Vec::new();
        for (name, spec) in keys {
            let combos: Vec<&String> = match spec {
                Keys::One(s) => vec![s],
                Keys::Many(v) => v.iter().collect(),
            };
            let action = action_of(name);
            for s in combos.into_iter().filter(|s| !s.is_empty()) {
                match parse(s) {
                    // A key that would be taken from typing (a letter alone, Enter, Ctrl+C): not set.
                    Some(c) if !usable(&c) => km.problems.push(format!("쓸 수 없는 키: {name} = {s}")),
                    Some(c) => {
                        km.shown.entry(name.clone()).or_default().push(s.clone());
                        if let Some(a) = action {
                            // One key for two actions: the first in [keys] order runs; said, so it can be fixed.
                            match owners.iter().find(|(k, _)| *k == c) {
                                Some((_, other)) if *other != name.as_str() => km.problems.push(format!("겹치는 키: {name} = {s} ({other})")),
                                Some(_) => {}
                                None => owners.push((c.clone(), name.as_str())),
                            }
                            km.list.push((c, a));
                        }
                    }
                    None => km.problems.push(format!("읽을 수 없는 키: {name} = {s}")),
                }
            }
        }
        km
    }

    pub fn find(&self, k: &Keystroke) -> Option<Action> {
        let c = combo_of(k)?;
        self.list.iter().find(|(combo, _)| *combo == c).map(|(_, a)| *a)
    }

    /// The keys set for action `name`, as written.
    pub fn shown(&self, name: &str) -> &[String] {
        self.shown.get(name).map_or(&[], Vec::as_slice)
    }

    /// The keys set for `name` that run it (one set for two actions runs the first in [keys] order): what a hint or
    /// the shortcut list may show.
    pub fn working(&self, name: &str) -> Vec<String> {
        let Some(action) = action_of(name) else { return Vec::new() };
        self.shown(name)
            .iter()
            .filter(|s| parse(s).is_some_and(|c| self.list.iter().find(|(k, _)| *k == c).map(|(_, a)| *a) == Some(action)))
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Modifiers;

    fn ks(key: &str, ctrl: bool, alt: bool, shift: bool) -> Keystroke {
        Keystroke { modifiers: Modifiers { control: ctrl, alt, shift, platform: false, function: false }, key: key.into(), key_char: None }
    }

    fn combo(ctrl: bool, shift: bool, alt: bool, key: &str) -> Option<Combo> {
        Some(Combo { ctrl, shift, alt, key: key.into() })
    }

    #[test]
    fn parses_common_combos() {
        assert_eq!(parse("Ctrl+Shift+T"), combo(true, true, false, "t"));
        assert_eq!(parse("Alt+Shift+="), combo(false, true, true, "="));
        assert_eq!(parse("Alt+Shift+-"), combo(false, true, true, "-"));
        assert_eq!(parse("Ctrl++"), combo(true, false, false, "="));
        assert_eq!(parse("Ctrl+Shift+/").unwrap().key, "/");
        assert_eq!(parse("ctrl+alt+3").unwrap().key, "3");
        assert_eq!(parse("Shift+PageUp").unwrap().key, "pageup");
        assert_eq!(parse("Alt+Left").unwrap().key, "left");
        assert_eq!(parse("F11").unwrap().key, "f11");
    }

    #[test]
    fn rejects_nonsense() {
        for s in ["", "Ctrl+", "Ctrl+Hyper+X", "Shift+Ctrl", "Ctrl+Shift+TT", "F25", "F01", "F+1"] {
            assert_eq!(parse(s), None, "{s}");
        }
    }

    #[test]
    fn shifted_characters_are_their_keys_with_shift() {
        // gpui: Alt+Shift+= arrives as "+" without Shift; Ctrl+Shift+/ as "?".
        assert_eq!(combo_of(&ks("+", false, true, false)), parse("Alt+Shift+="));
        assert_eq!(combo_of(&ks("_", false, true, false)), parse("Alt+Shift+-"));
        assert_eq!(combo_of(&ks("?", true, false, false)), parse("Ctrl+Shift+/"));
        assert_eq!(combo_of(&ks("t", true, false, true)), parse("Ctrl+Shift+T"));
        // AltGr+7 typing { (German layout) is text.
        let altgr = Keystroke { key_char: Some("{".into()), ..ks("7", true, true, false) };
        assert_eq!(combo_of(&altgr), None);
        let plain = Keystroke { key_char: Some("7".into()), ..ks("7", true, true, false) };
        assert_eq!(combo_of(&plain), parse("Ctrl+Alt+7"));
    }

    #[test]
    fn mine_default_keys_run_their_actions() {
        let km = Keymap::compile(&nook::config::default_keys());
        assert!(km.problems.is_empty(), "{:?}", km.problems);
        let find = |key: &str, ctrl, alt, shift| km.find(&ks(key, ctrl, alt, shift));
        assert_eq!(find("t", true, false, true), Some(Action::NewTab));
        assert_eq!(find("w", true, false, true), Some(Action::ClosePane));
        assert_eq!(find("tab", true, false, false), Some(Action::NextTab));
        assert_eq!(find("tab", true, false, true), Some(Action::PrevTab));
        assert_eq!(find("pageup", true, false, false), Some(Action::PrevTab));
        assert_eq!(find("9", true, true, false), Some(Action::Tab(9)));
        assert_eq!(find("+", false, true, false), Some(Action::SplitRight));
        assert_eq!(find("_", false, true, false), Some(Action::SplitDown));
        assert_eq!(find("left", false, true, false), Some(Action::Focus(Side::Left)));
        assert_eq!(find("down", false, true, true), Some(Action::Resize(Side::Down)));
        assert_eq!(find("f", true, false, true), Some(Action::Find));
        assert_eq!(find("?", true, false, false), Some(Action::Shortcuts));
        assert_eq!(find("c", true, false, true), Some(Action::Copy));
        assert_eq!(find("v", true, false, false), Some(Action::Paste));
        assert_eq!(find("insert", false, false, true), Some(Action::Paste));
        assert_eq!(find("pageup", false, false, true), Some(Action::ScrollPageUp));
        assert_eq!(find("=", true, false, false), Some(Action::FontBigger));
        assert_eq!(find("0", true, false, false), Some(Action::FontReset));
        // The shell's own keys stay the shell's.
        assert_eq!(find("t", true, false, false), None);
        assert_eq!(find("c", true, false, false), None);
        assert_eq!(find("f", true, false, false), None);
        assert_eq!(find("left", false, false, false), None);
    }

    #[test]
    fn compile_allows_several_keys_and_disabling_and_reports_problems() {
        let one = |s: &str| Keys::One(s.into());
        let mut keys = BTreeMap::new();
        keys.insert("new-tab".to_string(), one("Ctrl+Shift+T"));
        keys.insert("next-tab".to_string(), Keys::Many(vec!["Ctrl+Tab".into(), "Ctrl+PageDown".into()]));
        keys.insert("find".to_string(), one(""));
        keys.insert("copy".to_string(), one("Ctrl+Hyper"));
        // An action this window does not have yet: its key is read, runs nothing.
        keys.insert("no-such-action".to_string(), one("Ctrl+Shift+L"));
        let km = Keymap::compile(&keys);
        assert_eq!(km.find(&ks("t", true, false, true)), Some(Action::NewTab));
        assert_eq!(km.find(&ks("pagedown", true, false, false)), Some(Action::NextTab));
        assert_eq!(km.find(&ks("f", true, false, true)), None);
        assert_eq!(km.find(&ks("l", true, false, true)), None);
        assert_eq!(km.shown("next-tab"), ["Ctrl+Tab", "Ctrl+PageDown"]);
        assert_eq!(km.problems, ["읽을 수 없는 키: copy = Ctrl+Hyper"]);
        // A key set for two actions runs the first (find before new-tab): not shown for the other.
        keys.insert("find".to_string(), one("Ctrl+Shift+Y"));
        keys.insert("new-tab".to_string(), Keys::Many(vec!["Ctrl+Shift+Y".into(), "Ctrl+Shift+U".into()]));
        let km = Keymap::compile(&keys);
        assert_eq!(km.find(&ks("y", true, false, true)), Some(Action::Find));
        assert_eq!(km.working("new-tab"), ["Ctrl+Shift+U"]);
        assert_eq!(km.working("find"), ["Ctrl+Shift+Y"]);
    }

    #[test]
    fn keys_that_would_take_typing_or_a_second_action_are_said() {
        let mut keys = nook::config::default_keys();
        assert!(Keymap::compile(&keys).problems.is_empty(), "{:?}", Keymap::compile(&keys).problems);
        keys.insert("new-tab".into(), Keys::One("Ctrl+C".into()));
        keys.insert("find".into(), Keys::One("Enter".into()));
        keys.insert("copy".into(), Keys::One("Ctrl+Shift+W".into()));
        let km = Keymap::compile(&keys);
        assert!(km.problems.iter().any(|p| p == "쓸 수 없는 키: new-tab = Ctrl+C"), "{:?}", km.problems);
        assert!(km.problems.iter().any(|p| p == "쓸 수 없는 키: find = Enter"), "{:?}", km.problems);
        assert!(km.problems.iter().any(|p| p.starts_with("겹치는 키: ")), "{:?}", km.problems);
        // The terminal's own Shift keys and function keys stay usable.
        for ok in ["Shift+Insert", "Shift+PageUp", "F11", "Ctrl+Shift+C", "Alt+Enter"] {
            assert!(usable(&parse(ok).unwrap()), "{ok}");
        }
        for bad in ["Home", "a", "Ctrl+Space", "Shift+Enter"] {
            assert!(!usable(&parse(bad).unwrap()), "{bad}");
        }
    }
}
