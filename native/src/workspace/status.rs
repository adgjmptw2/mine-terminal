//! The status bar at the bottom (mine's #status): the focused pane's accounts (a button for the account menu, with
//! "→ 새 탭 …" when new tabs would use others), ⚠ API 키 when a key variable overrides the folder logins, and the
//! ConPTY in use. Shown per settings' status_bar: "expanded" (with the wide sidebar), "always" or "never". The
//! usage bars and GPT resets come from the usage readings (usage.rs, usage_chips.rs).

use super::*;
use gpui::AnyElement;

/// The bar's height (notices sit above it).
pub(super) const STATUS_H: f32 = 30.;

impl Workspace {
    pub fn status_bar_shown(&self) -> bool {
        match self.config.terminal.status_bar.as_str() {
            "always" => true,
            "never" => false,
            _ => self.sidebar_wide,
        }
    }

    pub(super) fn render_status(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.status_bar_shown() {
            return None;
        }
        let conpty = nook::pty::conpty::version().map_or_else(|| "내장 ConPTY".to_string(), |v| format!("ConPTY {v}"));
        let keys = !self.overriding.is_empty();
        Some(
            div()
                .flex_none()
                .h(px(STATUS_H))
                .overflow_hidden()
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(12.))
                .font_family(ui_font())
                .text_size(px(12.))
                .text_color(hex(c().muted))
                .child(
                    div()
                        .id("acct-btn")
                        .tooltip(hint("계정"))
                        .flex_shrink(1.)
                        .min_w_0()
                        .h(px(22.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .rounded(px(7.))
                        .overflow_hidden()
                        .text_color(hex(c().fg2))
                        .hover(|s| s.bg(ink(0.08)).text_color(hex(c().fg)))
                        // The text in a block of its own: gpui puts the … only there (not on a flex row's text).
                        .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(self.account_text()))
                        .on_mouse_down(MouseButton::Left, cx.listener(|ws, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            // Upward from the bar (gpui flips a menu that would leave the window).
                            ws.account_menu(None, ev.position, cx);
                        })),
                )
                // The warning before the usage (a narrow bar cuts from the right: the ConPTY version goes first).
                .when(keys, |d| d.child(div().flex_none().text_color(hex(c().warn)).child("⚠ API 키")))
                .children(self.status_usage())
                .child(div().flex_1())
                .child(div().flex_none().child(conpty))
                .into_any_element(),
        )
    }
}
