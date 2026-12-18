//! The Windows IME, for mine-native's text boxes and panes.

/// A box let go of the syllable it was composing (it keeps it, or sent it): the IME drops its copy too, or it would
/// type it again into whatever has the keyboard next (gpui's boxes all share one window, so Windows sees no focus
/// change). Messages the IME sends back meanwhile find the app busy and are dropped; any that come later carry no text.
pub fn drop_composition() {
    use windows_sys::Win32::UI::Input::Ime::{CPS_CANCEL, ImmGetContext, ImmNotifyIME, ImmReleaseContext, NI_COMPOSITIONSTR};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus;
    unsafe {
        let hwnd = GetFocus();
        if hwnd.is_null() {
            return;
        }
        let himc = ImmGetContext(hwnd);
        if himc.is_null() {
            return;
        }
        ImmNotifyIME(himc, NI_COMPOSITIONSTR, CPS_CANCEL, 0);
        ImmReleaseContext(hwnd, himc);
    }
}
