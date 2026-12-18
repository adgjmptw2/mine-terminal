//! Text rules for what goes into the shell from outside the keyboard (mine's ui/text.js, same tests).

/// Clipboard text as it may be pasted: no escape sequences at all. Removing only "ESC[201~" can be undone by nesting
/// ("ESC[20ESC[201~1~"), and 8-bit CSI (U+009B) is another way in.
pub fn sanitize_paste(text: &str) -> String {
    text.chars().filter(|&c| c != '\x1b' && c != '\u{9b}').collect()
}

/// True if pasting `text` would make the shell run something (any line break, a trailing one included).
pub fn runs_on_paste(text: &str) -> bool {
    text.contains(['\r', '\n'])
}

/// A dropped file path, quoted for PowerShell when needed. In PowerShell the typographic single quotes (‘ ’ ‚ ‛) end
/// a single-quoted string too, so every kind is doubled.
pub fn quote_path(p: &str) -> String {
    let special = |c: char| c.is_whitespace() || "'\"`$&(){};,@#‘’‚‛“”".contains(c);
    if !p.chars().any(special) {
        return p.to_string();
    }
    let mut out = String::with_capacity(p.len() + 2);
    out.push('\'');
    for c in p.chars() {
        out.push(c);
        if "'‘’‚‛".contains(c) {
            out.push(c);
        }
    }
    out.push('\'');
    out
}

/// The question box's look at a multi-line paste: how many lines, and the first three (80 characters each).
pub fn paste_preview(text: &str) -> (usize, String) {
    let unified = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = unified.trim_end_matches('\n').split('\n').collect();
    let cut = |l: &str| if l.chars().count() > 80 { format!("{}…", l.chars().take(80).collect::<String>()) } else { l.to_string() };
    let mut head: Vec<String> = lines.iter().take(3).map(|l| cut(l)).collect();
    if lines.len() > 3 {
        head.push("…".into());
    }
    (lines.len(), head.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasted_text_loses_every_escape_including_nested_and_8_bit_ones() {
        assert_eq!(sanitize_paste("\x1b[20\x1b[201~1~calc.exe\r"), "[20[201~1~calc.exe\r");
        assert!(!sanitize_paste("a\u{9b}201~b").contains('\u{9b}'));
        assert_eq!(sanitize_paste("plain 한글"), "plain 한글");
    }

    #[test]
    fn any_line_break_counts_trailing_too() {
        assert!(runs_on_paste("ls\r"));
        assert!(runs_on_paste("a\nb"));
        assert!(!runs_on_paste("one line"));
    }

    #[test]
    fn paths_are_single_quoted_for_powershell_with_every_apostrophe_doubled() {
        assert_eq!(quote_path("C:\\x\\a.txt"), "C:\\x\\a.txt");
        assert_eq!(quote_path("C:\\My Files\\a.txt"), "'C:\\My Files\\a.txt'");
        assert_eq!(quote_path("D:\\tmp\\a’ ; calc.exe #.txt"), "'D:\\tmp\\a’’ ; calc.exe #.txt'");
        assert_eq!(quote_path("D:\\Don't.txt"), "'D:\\Don''t.txt'");
        assert_eq!(quote_path("D:\\$env.txt"), "'D:\\$env.txt'");
    }

    #[test]
    fn preview_shows_three_lines() {
        assert_eq!(paste_preview("a\r\nb\r\n"), (2, "a\nb".to_string()));
        let (n, head) = paste_preview(&format!("{}\n2\n3\n4", "x".repeat(90)));
        assert_eq!(n, 4);
        assert_eq!(head, format!("{}…\n2\n3\n…", "x".repeat(80)));
    }
}
