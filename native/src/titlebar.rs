//! The title strip's rules, ported from mine's ui/titlebar.js and ui/panes.js: which stage the strip is drawn in when
//! the tabs do not fit, how wide a tab is, and what a pane's title shows. Drawing is in workspace.rs.
//!
//! Stages (applied only while needed):
//!   0  everything as drawn
//!   1  usage chips without their text (rings only)
//!   2  the chips merged into one
//!   3  tabs shrink evenly (down to MIN_TAB)
//!   4  tabs still do not fit: "▾ N" for the ones out of sight
//! The chips are workspace/usage_chips.rs.

pub const MIN_TAB: f32 = 96.;
pub const MAX_TAB: f32 = 220.;
pub const MIN_NATURAL: f32 = 72.;
/// Going back to a roomier stage needs this much spare, so the strip does not flip at a boundary.
pub const SLACK: f32 = 16.;
/// The empty part of the strip that is always left for dragging the window.
pub const DRAG_MIN: f32 = 48.;
pub const TAB_GAP: f32 = 4.;
/// The active tab's ✕ is part of it (another tab's floats over its name on hover): squeezed, it gets this much more,
/// so its name is not the one cut shortest.
pub const CLOSE_ROOM: f32 = 27.;
pub const TAB_H: f32 = 28.;

/// Measured widths: `avail` is what the tabs and chips share; `tabs_nat` the tabs at their natural widths with gaps.
#[derive(Clone, Copy, Debug)]
pub struct Measure {
    pub avail: f32,
    pub tabs_nat: f32,
    /// The tabs at their least (MIN_TAB, or their natural width when that is less) with gaps.
    pub tabs_min: f32,
    pub chips_full: f32,
    pub chips_ring: f32,
    pub chips_one: f32,
}

pub fn pick_stage(cur: u8, m: &Measure) -> u8 {
    let need = [m.tabs_nat + m.chips_full, m.tabs_nat + m.chips_ring, m.tabs_nat + m.chips_one, m.tabs_min + m.chips_one];
    for (s, need) in need.iter().enumerate() {
        let s = s as u8;
        if need + if s < cur { SLACK } else { 0. } <= m.avail {
            return s;
        }
    }
    4
}

/// A tab's width with its whole title: padding 10 (+ a mark: the dot 6 or an agent's glyph 10, and gap 7) + logo 14 +
/// gap 7 + title + gap 7 + close 20 + padding 5.
pub fn natural_width(title_w: f32, mark: f32) -> f32 {
    let w = 10. + if mark > 0. { mark + 7. } else { 0. } + 14. + 7. + title_w + 7. + 20. + 5.;
    w.ceil().clamp(MIN_NATURAL, MAX_TAB)
}

/// What the active tab (natural width `nat`) takes over MIN_TAB when the strip is squeezed.
pub fn active_extra(nat: f32) -> f32 {
    (nat - MIN_TAB).clamp(0., CLOSE_ROOM)
}

/// How the tabs are laid out for `stage`: each tab's width and the first tab shown. From stage 4 only the tabs that
/// fit are shown, a run that holds the active one (`first` moves as little as possible from `first_was`).
pub fn arrange(stage: u8, naturals: &[f32], avail_tabs: f32, active: Option<usize>, first_was: usize) -> (Vec<f32>, usize, usize) {
    let n = naturals.len();
    if n == 0 {
        return (Vec::new(), 0, 0);
    }
    if stage < 3 {
        return (naturals.to_vec(), 0, n);
    }
    // The active tab's ✕ room comes off the top.
    let extra = active.and_then(|a| naturals.get(a)).map_or(0., |&nat| active_extra(nat));
    let width = |i: usize, w: f32, nat: f32| if Some(i) == active { (w + extra).min(nat) } else { w.min(nat) };
    let even = ((avail_tabs - extra - TAB_GAP * (n as f32 - 1.)) / n as f32).floor();
    if stage == 3 || even >= MIN_TAB {
        // A tab shorter than the even share keeps its own width (not widened to MIN_TAB); what it leaves goes to the
        // longer ones.
        let mut w = even;
        let short: Vec<f32> = naturals.iter().copied().filter(|nat| *nat < even).collect();
        if !short.is_empty() && short.len() < n {
            w = ((avail_tabs - extra - TAB_GAP * (n as f32 - 1.) - short.iter().sum::<f32>()) / (n - short.len()) as f32).floor();
        }
        let w = w.clamp(MIN_TAB, MAX_TAB);
        return (naturals.iter().enumerate().map(|(i, nat)| width(i, w, *nat)).collect(), 0, n);
    }
    // Short tabs keep their own width, so as many fit as the widest of them allows.
    let unit = naturals.iter().map(|nat| nat.min(MIN_TAB)).fold(0f32, f32::max);
    let fit = (((avail_tabs - extra + TAB_GAP) / (unit + TAB_GAP)).floor() as usize).clamp(1, n);
    let mut first = first_was.min(n - fit);
    if let Some(a) = active {
        if a < first {
            first = a;
        } else if a >= first + fit {
            first = a + 1 - fit;
        }
    }
    (naturals.iter().enumerate().map(|(i, nat)| width(i, MIN_TAB, *nat)).collect(), first, fit)
}

const SHELL_NAMES: [(&str, &str); 3] = [("pwsh", "PowerShell"), ("powershell", "Windows PowerShell"), ("cmd", "명령 프롬프트")];

/// A program's own title is often its exe path (maybe after "관리자: "): show a name instead; other titles as given.
pub fn short_title(text: &str) -> String {
    short_title_for(text, None)
}

/// As `short_title`; an agent pane (`agent`: its name) shows the agent's name until the agent sets a title of its
/// own (mine's shortTitle).
pub fn short_title_for(text: &str, agent: Option<&str>) -> String {
    let t = text.trim();
    // A mark alone in front ("✳ Fix it", a spinner frame "⠐ Fix it": Claude Code's): the state shows beside the title
    // already, and the name stays still while it works.
    let mut chars = t.chars();
    let t = match (chars.next(), chars.next()) {
        (Some(m), Some(' ')) if !m.is_alphanumeric() && !m.is_ascii() => chars.as_str().trim(),
        (Some(m), None) if !m.is_alphanumeric() && !m.is_ascii() => "",
        _ => t,
    };
    if t.is_empty() {
        return agent.unwrap_or("PowerShell").into();
    }
    let (admin, rest) = ["관리자: ", "Administrator: "]
        .iter()
        .find_map(|p| t.strip_prefix(p).map(|r| (true, r.trim_start())))
        .unwrap_or((false, t));
    let path = rest.trim_matches('"');
    let b = path.as_bytes();
    let is_path = b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\' && !path.ends_with('\\');
    if !is_path || path.contains('"') {
        return t.into();
    }
    if let Some(a) = agent {
        return a.into();
    }
    let file = path.rsplit('\\').next().unwrap_or(path);
    let cut = file.len().wrapping_sub(4);
    let stem = if file.len() > 4 && file.is_char_boundary(cut) && file[cut..].eq_ignore_ascii_case(".exe") { &file[..cut] } else { file };
    let name = SHELL_NAMES.iter().find(|(k, _)| k.eq_ignore_ascii_case(stem)).map_or(stem, |(_, v)| v);
    if admin { format!("관리자: {name}") } else { name.into() }
}

/// The last part of a folder path (the folder chip).
pub fn folder_name(p: &std::path::Path) -> Option<String> {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).or_else(|| Some(p.to_string_lossy().trim_end_matches('\\').to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(f: impl FnOnce(&mut Measure)) -> Measure {
        let mut x = Measure { avail: 600., tabs_nat: 300., tabs_min: 296., chips_full: 300., chips_ring: 150., chips_one: 34. };
        f(&mut x);
        x
    }

    /// ui/tests/titlebar.test.mjs
    #[test]
    fn the_chips_give_way_first_then_the_tabs_shrink_then_the_overflow_list() {
        assert_eq!(pick_stage(0, &m(|_| {})), 0, "300 + 300 fits 600");
        assert_eq!(pick_stage(0, &m(|x| x.tabs_nat = 400.)), 1, "rings only");
        assert_eq!(pick_stage(0, &m(|x| x.tabs_nat = 500.)), 2, "one chip");
        assert_eq!(pick_stage(0, &m(|x| (x.tabs_nat, x.tabs_min) = (700., 496.))), 3, "5 tabs at MIN_TAB fit");
        assert_eq!(pick_stage(0, &m(|x| (x.tabs_nat, x.tabs_min) = (1200., 796.))), 4, "8 tabs do not fit even shrunk");
    }

    #[test]
    fn going_back_to_a_roomier_stage_needs_spare_room() {
        let edge = m(|x| x.tabs_nat = 450.);
        assert_eq!(pick_stage(0, &edge), 1);
        assert_eq!(pick_stage(2, &edge), 2, "from 2, stage 1 needs 600 + SLACK");
        assert_eq!(pick_stage(2, &m(|x| x.tabs_nat = 450. - SLACK)), 1);
        assert_eq!(pick_stage(4, &m(|x| (x.tabs_nat, x.tabs_min) = (100., 96.))), 0, "one short tab: all the way back");
    }

    #[test]
    fn short_tabs_are_not_widened_or_hidden_early() {
        // Mixed: two short tabs and two long ones shrink in stage 3 without the short ones widened to MIN_TAB.
        let (w, _, shown) = arrange(3, &[72., 72., 180., 180.], 420., None, 0);
        assert_eq!((shown, &w[..]), (4, &[72., 72., 132., 132.][..]));
        // Eight 72 px tabs one pixel short: the list, with as many in sight as fit at 72 px (not at MIN_TAB).
        let (w, _, shown) = arrange(4, &[72.; 8], 641. - 38. - 44., None, 0);
        assert_eq!((shown, w[0]), (7, 72.));
        let (w, _, _) = arrange(4, &[72., 150.], 50., None, 0);
        assert_eq!(w, [72., MIN_TAB]);
    }

    #[test]
    fn arrange_keeps_the_active_tab_in_sight() {
        let nat = vec![150.; 10];
        let (w, first, shown) = arrange(4, &nat, 400., Some(9), 0);
        assert_eq!(shown, 3, "(400 - 27 + 4) / (96 + 4) = 3 tabs (the active one has its ✕ room)");
        assert_eq!(first, 7);
        assert!(w.iter().take(9).all(|&x| x == MIN_TAB) && w[9] == MIN_TAB + CLOSE_ROOM, "{w:?}");
        let (_, first, _) = arrange(4, &nat, 400., Some(7), 6);
        assert_eq!(first, 6, "still in sight: the run does not move");
        let (w, _, shown) = arrange(3, &nat[..3], 360., Some(0), 0);
        assert_eq!((shown, &w[..]), (3, &[135., 108., 108.][..]), "(360 - 27 - 8) / 3, floored; the active one + 27");
        assert!(w.iter().sum::<f32>() + 2. * TAB_GAP <= 360.);
        // No active tab (home in front): all even; a short active tab keeps its own width.
        let (w, _, _) = arrange(3, &nat[..3], 360., None, 0);
        assert_eq!(w, [117.; 3]);
        assert_eq!(active_extra(100.), 4.);
        assert_eq!(active_extra(80.), 0.);
    }

    #[test]
    fn short_titles() {
        assert_eq!(short_title(r"C:\Program Files\PowerShell\7\pwsh.exe"), "PowerShell");
        assert_eq!(short_title(r"관리자: C:\WINDOWS\system32\cmd.exe"), "관리자: 명령 프롬프트");
        assert_eq!(short_title(r#""C:\tools\vim.exe""#), "vim");
        assert_eq!(short_title("npm run dev"), "npm run dev");
        assert_eq!(short_title("  "), "PowerShell");
        // Not ASCII: no slicing inside a character (Astra 12/13).
        assert_eq!(short_title(r"C:\한글"), "한글");
        assert_eq!(short_title(r"C:\도구\편집기.exe"), "편집기");
        // Claude Code's mark or spinner frame in front goes; the agent's name when nothing is left.
        assert_eq!(short_title_for("✳ Fix the login bug", Some("Claude")), "Fix the login bug");
        assert_eq!(short_title_for("⠐ 로그인 고치기", Some("Claude")), "로그인 고치기");
        assert_eq!(short_title_for("✳", Some("Claude")), "Claude");
        // ASCII in front is the title's own ("* notes", "> run").
        assert_eq!(short_title("* notes"), "* notes");
    }

    #[test]
    fn natural_widths_are_bounded() {
        assert_eq!(natural_width(0., 0.), MIN_NATURAL);
        assert_eq!(natural_width(500., 0.), MAX_TAB);
        assert_eq!(natural_width(60., 6.), 136.);
        assert_eq!(natural_width(60., 10.), 140.);
    }
}
