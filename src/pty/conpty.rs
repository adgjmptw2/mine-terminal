//! The ConPTY entry points, from a `conpty.dll` placed next to nook.exe if there is one (Microsoft's newer
//! console host, the way Windows Terminal and WezTerm ship it), otherwise from the system's kernel32.

use std::sync::OnceLock;
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::System::Console::{COORD, HPCON};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW};
use windows_sys::core::HRESULT;

type CreateFn = unsafe extern "system" fn(COORD, HANDLE, HANDLE, u32, *mut HPCON) -> HRESULT;
type ResizeFn = unsafe extern "system" fn(HPCON, COORD) -> HRESULT;
type CloseFn = unsafe extern "system" fn(HPCON);

pub struct Api {
    pub create: CreateFn,
    pub resize: ResizeFn,
    pub close: CloseFn,
    /// True when the functions come from a conpty.dll next to the program.
    pub sideloaded: bool,
}

pub fn api() -> &'static Api {
    static API: OnceLock<Api> = OnceLock::new();
    API.get_or_init(|| {
        let local = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("conpty.dll")));
        if let Some(path) = local.filter(|p| p.is_file())
            && let Some(api) = load(&wide(&path.to_string_lossy()), true)
        {
            return api;
        }
        load(&wide("kernel32.dll"), false).expect("kernel32 exports the ConPTY functions on Windows 10 1809+")
    })
}

fn load(name: &[u16], sideloaded: bool) -> Option<Api> {
    unsafe {
        let lib = LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH);
        if lib.is_null() {
            return None;
        }
        let create = GetProcAddress(lib, c"CreatePseudoConsole".as_ptr().cast())?;
        let resize = GetProcAddress(lib, c"ResizePseudoConsole".as_ptr().cast())?;
        let close = GetProcAddress(lib, c"ClosePseudoConsole".as_ptr().cast())?;
        Some(Api {
            create: std::mem::transmute::<unsafe extern "system" fn() -> isize, CreateFn>(create),
            resize: std::mem::transmute::<unsafe extern "system" fn() -> isize, ResizeFn>(resize),
            close: std::mem::transmute::<unsafe extern "system" fn() -> isize, CloseFn>(close),
            sideloaded,
        })
    }
}

/// "1.25" for a sideloaded conpty.dll (its file version, major.minor), None for the system's own.
pub fn version() -> Option<String> {
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW,
    };
    if !api().sideloaded {
        return None;
    }
    let path = std::env::current_exe().ok()?.parent()?.join("conpty.dll");
    let name = wide(&path.to_string_lossy());
    unsafe {
        let size = GetFileVersionInfoSizeW(name.as_ptr(), std::ptr::null_mut());
        if size == 0 {
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        if GetFileVersionInfoW(name.as_ptr(), 0, size, buf.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let mut info: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut len = 0u32;
        let root = wide("\\");
        if VerQueryValueW(buf.as_ptr().cast(), root.as_ptr(), &mut info, &mut len) == 0 || info.is_null() {
            return None;
        }
        let fixed = &*(info as *const VS_FIXEDFILEINFO);
        Some(format!("{}.{}", fixed.dwFileVersionMS >> 16, fixed.dwFileVersionMS & 0xffff))
    }
}

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
