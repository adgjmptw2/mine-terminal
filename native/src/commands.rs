//! The palette's commands (mine's ui/commands.js): every shortcut action plus a few without keys, with English and
//! Korean words to search by, a fuzzy matcher that also takes Korean initial consonants ("ㅂㅎ" finds "분할"), and
//! shortcut recording (a key press as "Ctrl+Shift+K", a clash with another action). No gpui here (unit tests).

use crate::keymap::{self, ACTIONS, actions};
use std::collections::BTreeMap;

/// Extra words (English, other Korean) per action, so "split" or "탭 닫기" both find things.
fn words(id: &str) -> &'static str {
    match id {
        "new-tab" => "new tab open shell powershell 새 셸",
        "close-pane" => "close pane kill exit 닫기 끄기",
        "next-tab" => "next tab 다음",
        "prev-tab" => "previous tab 이전",
        "split-right" => "split right vertical pane 세로 나누기",
        "split-down" => "split down horizontal pane 가로 나누기",
        "focus-left" => "focus move pane left 이동",
        "focus-right" => "focus move pane right 이동",
        "focus-up" => "focus move pane up 이동",
        "focus-down" => "focus move pane down 이동",
        "resize-left" | "resize-right" | "resize-up" | "resize-down" => "resize pane 크기",
        "copy" => "copy clipboard 클립보드",
        "paste" => "paste clipboard 클립보드",
        "find" => "find search 검색",
        "font-bigger" => "font zoom in bigger 확대",
        "font-smaller" => "font zoom out smaller 축소",
        "font-reset" => "font zoom reset 원래",
        "reset-terminal" => "reset clear terminal 지우기",
        "shortcuts" => "shortcuts keys keybindings 키",
        "settings" => "settings preferences options 옵션",
        "toggle-sidebar" => "sidebar rail expand collapse 레일",
        "theme" => "theme color colour dark light glass 색 어둡게 밝게 유리",
        "palette" => "command palette 명령",
        "search" => "search everything 찾기 검색",
        "new-claude" => "claude code agent ai 에이전트 클로드",
        "new-codex" => "codex openai agent ai 에이전트 코덱스",
        "new-agy" => "agy antigravity gemini agent ai 에이전트",
        "new-opencode" => "opencode go agent ai 에이전트 오픈코드",
        "toggle-chat" => "side chat claude codex ai talk 채팅 대화 사이드",
        "toggle-pipeline" => "pipeline agents jev neon astra carbon review plan orchestration 파이프라인 에이전트 검수 계획 대화",
        "toggle-tracks" => "orchestration tracks timeline jev neon astra effort 오케스트레이션 트랙 추론 수준 사이드바",
        "home" => "home start 시작 첫 화면",
        _ => "",
    }
}

/// Commands without a shortcut of their own (run from the palette only).
pub const EXTRA: [(&str, &str, &str); 8] = [
    ("settings-file", "settings.toml 열기", "settings file toml edit 파일"),
    ("add-workspace", "작업 공간 추가", "workspace folder add 폴더"),
    ("toggle-status-bar", "아래 상태줄 보이기·숨기기", "status bar footer bottom 상태줄 하단"),
    ("programs", "이 칸의 프로그램 보기", "programs process task manager port memory kill 프로세스 작업 관리자 포트 메모리 끝내기"),
    ("split-claude", "Claude 오른쪽 분할로", "claude agent split 에이전트 클로드"),
    ("split-codex", "Codex 오른쪽 분할로", "codex agent split 에이전트 코덱스"),
    ("split-agy", "agy 오른쪽 분할로", "agy agent split 에이전트"),
    ("split-opencode", "OpenCode 오른쪽 분할로", "opencode agent split 에이전트 오픈코드"),
];

#[derive(Clone, Debug, PartialEq)]
pub struct Command {
    pub id: &'static str,
    pub label: &'static str,
    pub words: &'static str,
}

/// Every command in the order the key list shows them (the numbered tabs left out).
pub fn command_list() -> Vec<Command> {
    let numbered = |id: &str| id.strip_prefix("tab-").is_some_and(|n| n.len() == 1 && ('1'..='8').contains(&n.chars().next().unwrap_or('0')));
    actions()
        .filter(|(id, _)| !numbered(id))
        .map(|(id, label)| Command { id, label, words: words(id) })
        .chain(EXTRA.iter().map(|(id, label, words)| Command { id, label, words }))
        .collect()
}

const CHO: [char; 19] = ['ㄱ', 'ㄲ', 'ㄴ', 'ㄷ', 'ㄸ', 'ㄹ', 'ㅁ', 'ㅂ', 'ㅃ', 'ㅅ', 'ㅆ', 'ㅇ', 'ㅈ', 'ㅉ', 'ㅊ', 'ㅋ', 'ㅌ', 'ㅍ', 'ㅎ'];

/// The initial consonant of a Hangul syllable, or the character itself.
pub fn cho(ch: char) -> char {
    let c = ch as u32;
    if (0xac00..=0xd7a3).contains(&c) { CHO[((c - 0xac00) / 588) as usize] } else { ch }
}

fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// Does query character `q` match text character `t`? Case-insensitive; a lone consonant matches its syllables.
fn same(q: char, t: char) -> bool {
    q == t || lower(q) == lower(t) || (CHO.contains(&q) && cho(t) == q)
}

fn boundary(t: &[char], i: usize) -> bool {
    i == 0 || matches!(t[i - 1], ' ' | '\t' | '-' | '_' | '/' | '·' | '—' | '(' | '.')
}

/// Fuzzy match: every query character in order; (score, hit indices in characters) or None. Earlier, consecutive and
/// word-start matches score higher; a plain substring scores highest (mine's fuzzy, same numbers).
pub fn fuzzy(query: &str, text: &str) -> Option<(i32, Vec<usize>)> {
    let q: Vec<char> = query.chars().filter(|c| !c.is_whitespace()).collect();
    if q.is_empty() {
        return Some((0, Vec::new()));
    }
    let t: Vec<char> = text.chars().collect();
    let tq = query.trim();
    if !tq.is_empty() {
        let tl: Vec<char> = t.iter().map(|c| lower(*c)).collect();
        let ql: Vec<char> = tq.chars().map(lower).collect();
        if let Some(sub) = (0..=tl.len().saturating_sub(ql.len())).find(|&i| tl.len() >= ql.len() && tl[i..i + ql.len()] == ql[..]) {
            let hits = (sub..sub + ql.len()).collect();
            return Some((100 + if boundary(&t, sub) { 20 } else { 0 } - sub as i32, hits));
        }
    }
    let (mut hits, mut score, mut ti) = (Vec::<usize>::new(), 0i32, 0usize);
    for qc in q {
        let mut found = None;
        for i in ti..t.len() {
            if !same(qc, t[i]) {
                continue;
            }
            if found.is_none() {
                found = Some(i);
            }
            if boundary(&t, i) {
                found = Some(i);
                break;
            }
        }
        let found = found?;
        score += 10 + if boundary(&t, found) { 8 } else { 0 } + if hits.last().is_some_and(|l| *l + 1 == found) { 6 } else { 0 } - (found - ti).min(5) as i32;
        hits.push(found);
        ti = found + 1;
    }
    Some((score, hits))
}

/// `items` (label, words) that match `query`, best first, as (index, label hits, score). A match only in the words
/// ranks below label matches and lights nothing (mine's search; ties keep the list's order).
pub fn search(query: &str, items: &[(String, String)]) -> Vec<(usize, Vec<usize>, i32)> {
    if query.trim().is_empty() {
        return (0..items.len()).map(|i| (i, Vec::new(), 0)).collect();
    }
    let mut out = Vec::new();
    for (i, (label, words)) in items.iter().enumerate() {
        if let Some((s, hits)) = fuzzy(query, label) {
            out.push((i, hits, s + 50));
        } else if !words.is_empty()
            && let Some((s, _)) = fuzzy(query, words)
        {
            out.push((i, Vec::new(), s));
        }
    }
    out.sort_by_key(|r| std::cmp::Reverse(r.2));
    out
}

/// A key press as a shortcut string ("Ctrl+Shift+K"), or None for a bare modifier, a key mine does not name, or one
/// without Ctrl or Alt (it would steal typing; function keys and Insert/PageUp/PageDown/Home/End may stand alone).
pub fn combo_text(key: &str, ctrl: bool, shift: bool, alt: bool) -> Option<String> {
    let name = match key {
        k if k.len() == 1 && k.chars().all(|c| c.is_ascii_alphanumeric()) => k.to_ascii_uppercase(),
        k if k.starts_with('f') && k[1..].parse::<u8>().is_ok_and(|n| (1..=24).contains(&n)) => k.to_ascii_uppercase(),
        "=" | "-" | "[" | "]" | "/" | "\\" | "," | "." | ";" | "'" | "`" => key.to_string(),
        "left" => "Left".into(),
        "right" => "Right".into(),
        "up" => "Up".into(),
        "down" => "Down".into(),
        "tab" => "Tab".into(),
        "enter" => "Enter".into(),
        "space" => "Space".into(),
        "escape" => "Esc".into(),
        "backspace" => "Backspace".into(),
        "insert" => "Insert".into(),
        "delete" => "Delete".into(),
        "home" => "Home".into(),
        "end" => "End".into(),
        "pageup" => "PageUp".into(),
        "pagedown" => "PageDown".into(),
        _ => return None,
    };
    let alone = (name.starts_with('F') && name.len() > 1) || (shift && ["Insert", "PageUp", "PageDown", "Home", "End"].contains(&name.as_str()));
    if !ctrl && !alt && !alone {
        return None;
    }
    // Never Ctrl+C or Ctrl+Space (keymap::usable).
    if ctrl && !alt && ((name == "C" && !shift) || name == "Space") {
        return None;
    }
    let mut parts = Vec::new();
    if ctrl {
        parts.push("Ctrl".to_string());
    }
    if shift {
        parts.push("Shift".to_string());
    }
    if alt {
        parts.push("Alt".to_string());
    }
    parts.push(name);
    Some(parts.join("+"))
}

/// The other action already using `combo` in the effective [keys] table, or None (compared as keys: "Shift+Alt+="
/// and "alt+shift+=" are one).
pub fn conflict(keys: &BTreeMap<String, nook::config::Keys>, action: &str, combo: &str) -> Option<String> {
    let want = keymap::parse(combo)?;
    let known = |a: &str| actions().any(|(id, _)| *id == a);
    keys.iter().filter(|(a, _)| a.as_str() != action && known(a)).find_map(|(a, spec)| {
        let list: Vec<&String> = match spec {
            nook::config::Keys::One(s) => vec![s],
            nook::config::Keys::Many(v) => v.iter().collect(),
        };
        list.into_iter().any(|s| keymap::parse(s).as_ref() == Some(&want)).then(|| a.clone())
    })
}

/// The label of action `id` (the palette's "… 에서 씀").
pub fn label_of(id: &str) -> Option<&'static str> {
    ACTIONS.iter().find(|(a, _)| *a == id).map(|(_, l)| *l).or_else(|| EXTRA.iter().find(|(a, _, _)| *a == id).map(|(_, l, _)| *l))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nook::config::Keys;

    fn items() -> Vec<(String, String)> {
        command_list().iter().map(|c| (c.label.to_string(), c.words.to_string())).collect()
    }

    fn ids(q: &str) -> Vec<&'static str> {
        let list = command_list();
        search(q, &items()).iter().map(|r| list[r.0].id).collect()
    }

    #[test]
    fn initial_consonants() {
        assert_eq!(cho('분'), 'ㅂ');
        assert_eq!(cho('할'), 'ㅎ');
        assert_eq!(cho('A'), 'A');
    }

    #[test]
    fn korean_initial_consonants_find_commands() {
        let mut top = ids("ㅂㅎ")[..2].to_vec();
        top.sort();
        assert_eq!(top, ["split-down", "split-right"]);
        assert_eq!(fuzzy("ㅂㅎ", "오른쪽으로 분할").unwrap().1, [6, 7]);
    }

    #[test]
    fn english_words_and_substrings() {
        assert_eq!(ids("split right")[0], "split-right");
        assert_eq!(ids("새 탭")[0], "new-tab");
        assert_eq!(ids("theme")[0], "theme");
        assert_eq!(fuzzy("xyz", "새 탭"), None);
        assert_eq!(fuzzy("", "abc"), Some((0, Vec::new())));
    }

    #[test]
    fn a_substring_outranks_a_scattered_match() {
        let s = search("탭", &[("다음 탭".into(), String::new()), ("탭 닫기 아님".into(), String::new())]);
        assert_eq!(s[0].0, 1);
    }

    #[test]
    fn key_presses_become_shortcut_strings_the_key_map_reads_back() {
        for (k, ctrl, shift, alt, want) in [("k", true, true, false, "Ctrl+Shift+K"), ("=", false, true, true, "Shift+Alt+="), ("left", false, false, true, "Alt+Left"), ("f5", false, false, false, "F5"), (",", true, false, false, "Ctrl+,")] {
            let s = combo_text(k, ctrl, shift, alt).unwrap();
            assert_eq!(s, want);
            assert!(keymap::parse(&s).is_some(), "{s}");
        }
        assert_eq!(combo_text("a", false, false, false), None, "a bare letter is typing, not a shortcut");
        assert_eq!(combo_text("shift", false, true, false), None);
    }

    #[test]
    fn conflicts() {
        let keys: BTreeMap<String, Keys> = [("new-tab".to_string(), Keys::One("Ctrl+Shift+T".into())), ("copy".to_string(), Keys::Many(vec!["Ctrl+Shift+C".into(), "Ctrl+Insert".into()]))].into();
        assert_eq!(conflict(&keys, "find", "ctrl+shift+t").as_deref(), Some("new-tab"));
        assert_eq!(conflict(&keys, "find", "Ctrl+Insert").as_deref(), Some("copy"));
        assert_eq!(conflict(&keys, "new-tab", "Ctrl+Shift+T"), None);
        assert_eq!(conflict(&keys, "find", "Ctrl+Shift+X"), None);
        let keys: BTreeMap<String, Keys> = [("split-right".to_string(), Keys::One("Alt+Shift+=".into()))].into();
        assert_eq!(conflict(&keys, "find", "Shift+Alt+=").as_deref(), Some("split-right"));
        assert_eq!(conflict(&keys, "find", "Shift+Alt++").as_deref(), Some("split-right"));
    }
}
