//! Windows' own file dialog: a folder picker for adding a workspace, an image picker for the background.

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog,
    IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
};
use windows::core::{HSTRING, PCWSTR};

/// Shows the picker over `owner` (modal) starting at `initial`; the chosen folder, or None if cancelled.
/// Must run on the window's (COM-initialized) thread.
pub fn pick_folder(owner: isize, initial: Option<&Path>, title: &str) -> Option<PathBuf> {
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let opts = dialog.GetOptions().ok()?;
        dialog.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST).ok()?;
        let _ = dialog.SetTitle(&HSTRING::from(title));
        if let Some(dir) = initial.filter(|d| d.is_dir()) {
            let wide = HSTRING::from(dir.as_os_str());
            if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(wide.as_ptr()), None) {
                let _ = dialog.SetFolder(&item);
            }
        }
        dialog.Show(Some(HWND(owner as *mut core::ffi::c_void))).ok()?;
        let item = dialog.GetResult().ok()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as *const core::ffi::c_void));
        path.map(PathBuf::from)
    }
}

/// The folder picker for a caller whose own thread must keep running its window loop (mine-native: gpui's): call it
/// on a thread of its own; COM is set up there (apartment-threaded) for the dialog.
pub fn pick_folder_on_own_thread(owner: isize, initial: Option<&Path>, title: &str) -> Option<PathBuf> {
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let path = pick_folder(owner, initial, title);
        if com {
            CoUninitialize();
        }
        path
    }
}

/// `pick_image` for a caller whose own thread must keep running its window loop (mine-native: gpui's), on a thread
/// of its own as `pick_folder_on_own_thread`.
pub fn pick_image_on_own_thread(owner: isize, title: &str) -> Option<PathBuf> {
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let path = pick_image(owner, title);
        if com {
            CoUninitialize();
        }
        path
    }
}

/// A PNG, JPEG or WebP file chosen over `owner` (modal), or None if cancelled.
pub fn pick_image(owner: isize, title: &str) -> Option<PathBuf> {
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let opts = dialog.GetOptions().ok()?;
        dialog.SetOptions(opts | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST | FOS_FILEMUSTEXIST).ok()?;
        let _ = dialog.SetTitle(&HSTRING::from(title));
        let name = HSTRING::from("그림 (PNG, JPEG, WebP)");
        let spec = HSTRING::from("*.png;*.jpg;*.jpeg;*.webp");
        let filters = [COMDLG_FILTERSPEC { pszName: PCWSTR(name.as_ptr()), pszSpec: PCWSTR(spec.as_ptr()) }];
        let _ = dialog.SetFileTypes(&filters);
        dialog.Show(Some(HWND(owner as *mut core::ffi::c_void))).ok()?;
        let item = dialog.GetResult().ok()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as *const core::ffi::c_void));
        path.map(PathBuf::from)
    }
}

/// Windows' colour dialog over `owner`, starting at `initial` (0xrrggbb); the colour chosen, or None if cancelled.
/// Modal: call it on a thread of its own from a window loop that must keep running (mine-native).
pub fn pick_color(owner: isize, initial: u32) -> Option<u32> {
    use windows_sys::Win32::UI::Controls::Dialogs::{CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW, ChooseColorW};
    // COLORREF is 0x00bbggrr.
    let swap = |c: u32| ((c & 0xff) << 16) | (c & 0xff00) | ((c >> 16) & 0xff);
    let mut custom = [0u32; 16];
    let mut cc: CHOOSECOLORW = unsafe { std::mem::zeroed() };
    cc.lStructSize = std::mem::size_of::<CHOOSECOLORW>() as u32;
    cc.hwndOwner = owner as _;
    cc.rgbResult = swap(initial);
    cc.lpCustColors = custom.as_mut_ptr();
    cc.Flags = CC_RGBINIT | CC_FULLOPEN;
    (unsafe { ChooseColorW(&mut cc) } != 0).then(|| swap(cc.rgbResult))
}
