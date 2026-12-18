//! Keys → bytes for the shell, the way xterm.js sends them (mine today): cursor keys follow the application
//! cursor mode, Ctrl+letter is the control code, Alt prefixes ESC. Plain text (and the IME's) is not encoded here:
//! it arrives through the view's input handler.

use gpui::Keystroke;

pub fn encode(k: &Keystroke, app_cursor: bool) -> Option<Vec<u8>> {
    let m = &k.modifiers;
    let csi = |c: char| -> Vec<u8> {
        let p = 1 + (m.shift as u8) + 2 * (m.alt as u8) + 4 * (m.control as u8);
        if p > 1 {
            format!("\x1b[1;{p}{c}").into_bytes()
        } else if app_cursor {
            format!("\x1bO{c}").into_bytes()
        } else {
            format!("\x1b[{c}").into_bytes()
        }
    };
    let tilde = |n: u8| -> Vec<u8> {
        let p = 1 + (m.shift as u8) + 2 * (m.alt as u8) + 4 * (m.control as u8);
        if p > 1 { format!("\x1b[{n};{p}~").into_bytes() } else { format!("\x1b[{n}~").into_bytes() }
    };
    // F1-F4: ESC O P alone, ESC [ 1 ; <mods> P with modifiers (xterm, as mine's xterm.js sends).
    let ss3_or_csi = |c: char| -> Vec<u8> {
        let p = 1 + (m.shift as u8) + 2 * (m.alt as u8) + 4 * (m.control as u8);
        if p > 1 { format!("\x1b[1;{p}{c}").into_bytes() } else { format!("\x1bO{c}").into_bytes() }
    };
    let bytes = match k.key.as_str() {
        "enter" => b"\r".to_vec(),
        "backspace" => if m.control { b"\x08".to_vec() } else { b"\x7f".to_vec() },
        "tab" => if m.shift { b"\x1b[Z".to_vec() } else { b"\t".to_vec() },
        "escape" => b"\x1b".to_vec(),
        "up" => csi('A'),
        "down" => csi('B'),
        "right" => csi('C'),
        "left" => csi('D'),
        "home" => csi('H'),
        "end" => csi('F'),
        "insert" => tilde(2),
        "delete" => tilde(3),
        "pageup" => tilde(5),
        "pagedown" => tilde(6),
        "f1" => ss3_or_csi('P'),
        "f2" => ss3_or_csi('Q'),
        "f3" => ss3_or_csi('R'),
        "f4" => ss3_or_csi('S'),
        "f5" => tilde(15),
        "f6" => tilde(17),
        "f7" => tilde(18),
        "f8" => tilde(19),
        "f9" => tilde(20),
        "f10" => tilde(21),
        "f11" => tilde(23),
        "f12" => tilde(24),
        "space" if m.control => vec![0],
        // AltGr is Ctrl+Alt on Windows: when it makes a character (ctrl-alt-q -> @), that character is text and
        // comes through the input handler, not a control code.
        key if m.control && m.alt && k.key_char.is_some() && key.len() == 1 => return None,
        key if m.control && key.len() == 1 => {
            let b = key.as_bytes()[0].to_ascii_lowercase();
            match b {
                b'a'..=b'z' => vec![b - b'a' + 1],
                b'[' | b'3' => vec![0x1b],
                b'\\' | b'4' => vec![0x1c],
                b']' | b'5' => vec![0x1d],
                // Windows names Ctrl+Shift+2/6/- by the shifted character (@, ^, _): the same codes.
                b'2' | b'@' => vec![0],
                b'6' | b'^' => vec![0x1e],
                b'7' | b'/' | b'_' => vec![0x1f],
                b'8' => vec![0x7f],
                _ => return None,
            }
        }
        // Plain text comes through the input handler (the IME's path): only Alt+text is ours (ESC + text).
        _ => {
            if m.control || !m.alt {
                return None;
            }
            let mut text = k.key_char.clone().unwrap_or_else(|| k.key.clone());
            if text.chars().count() != 1 {
                return None;
            }
            // Alt+Shift+letter arrives as the small letter with Shift held: the capital (ESC B, not ESC b).
            if m.shift && k.key_char.is_none() && text.chars().all(|c| c.is_ascii_lowercase()) {
                text = text.to_ascii_uppercase();
            }
            [b"\x1b".as_slice(), text.as_bytes()].concat()
        }
    };
    let bytes = if m.alt && !bytes.starts_with(b"\x1b") && k.key_char.is_none() {
        [b"\x1b".as_slice(), &bytes].concat()
    } else {
        bytes
    };
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ks(s: &'static str) -> Keystroke {
        Keystroke::parse(s).unwrap()
    }

    #[test]
    fn cursor_keys_follow_the_mode() {
        assert_eq!(encode(&ks("up"), false).unwrap(), b"\x1b[A");
        assert_eq!(encode(&ks("up"), true).unwrap(), b"\x1bOA");
        assert_eq!(encode(&ks("ctrl-left"), false).unwrap(), b"\x1b[1;5D");
    }

    #[test]
    fn control_codes() {
        assert_eq!(encode(&ks("ctrl-c"), false).unwrap(), b"\x03");
        assert_eq!(encode(&ks("enter"), false).unwrap(), b"\r");
        assert_eq!(encode(&ks("delete"), false).unwrap(), b"\x1b[3~");
        assert_eq!(encode(&ks("shift-tab"), false).unwrap(), b"\x1b[Z");
    }

    #[test]
    fn function_keys_digits_and_altgr() {
        assert_eq!(encode(&ks("f1"), false).unwrap(), b"\x1bOP");
        assert_eq!(encode(&ks("ctrl-f1"), false).unwrap(), b"\x1b[1;5P");
        assert_eq!(encode(&ks("ctrl-3"), false).unwrap(), b"\x1b");
        assert_eq!(encode(&ks("ctrl-2"), false).unwrap(), b"\x00");
        assert_eq!(encode(&ks("ctrl-alt-q->@"), false), None, "AltGr text goes through the input handler");
    }

    #[test]
    fn plain_text_is_left_to_the_input_handler() {
        assert_eq!(encode(&ks("a"), false), None);
        assert_eq!(encode(&ks("space"), false), None);
        assert_eq!(encode(&ks("alt-b"), false).unwrap(), b"\x1bb");
    }

    #[test]
    fn shifted_control_symbols_and_alt_shift_letters() {
        // Windows names Ctrl+Shift+-, 6, 2 by the shifted character.
        assert_eq!(encode(&ks("ctrl-_"), false).unwrap(), b"\x1f");
        assert_eq!(encode(&ks("ctrl-^"), false).unwrap(), b"\x1e");
        assert_eq!(encode(&ks("ctrl-@"), false).unwrap(), b"\x00");
        // Alt+Shift+B: the capital after ESC.
        let mut k = ks("alt-shift-b");
        k.key_char = None;
        assert_eq!(encode(&k, false).unwrap(), b"\x1bB");
        let mut k = ks("alt-b");
        k.key_char = None;
        assert_eq!(encode(&k, false).unwrap(), b"\x1bb");
    }
}
