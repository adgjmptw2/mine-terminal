//! One nook per data folder: starting it again brings the running window to the front instead of opening a second
//! one (two would each save workspaces.json over the other). Keyed by the data folder, so test runs with their own
//! NOOK_HOME stay separate. The lock is machine-wide (Global\), so another session or account using the same folder
//! counts too.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, WAIT_ABANDONED,
    WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetPropW, IsIconic, IsWindowVisible, RemovePropW, SW_RESTORE, SetForegroundWindow, SetPropW,
    ShowWindow,
};

const PROP: &str = "nook.instance";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// FNV-1a of the data folder, resolved (junctions, `..`, short names) and lower-cased (Windows paths ignore case), so
/// two spellings of one folder share a key. Never 0 (0 means "no property").
fn key() -> u64 {
    static KEY: OnceLock<u64> = OnceLock::new();
    *KEY.get_or_init(|| {
        let dir = crate::paths::data_dir();
        let _ = std::fs::create_dir_all(&dir); // resolving needs it to exist
        let path = std::fs::canonicalize(&dir).unwrap_or(dir).to_string_lossy().to_lowercase();
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in path.bytes() {
            h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
        }
        h.max(1)
    })
}

pub enum Start {
    /// This process is the one for its data folder (it holds the lock until it exits).
    First,
    /// Another nook has it: its window was brought to the front, or it could not be reached in time.
    Handed,
}

/// Takes the data folder's lock, or hands over to the nook that has it. While that one is still closing (window
/// gone, lock held) this waits for it, up to 5 s.
pub fn claim() -> Start {
    let k = key();
    let name = wide(&format!("Global\\nook-{k:016x}"));
    let lock = unsafe { CreateMutexW(std::ptr::null(), 1, name.as_ptr()) };
    if lock.is_null() {
        if unsafe { GetLastError() } == ERROR_ACCESS_DENIED {
            // It exists but belongs to another account: that one is using this folder.
            crate::app::log("data folder in use by another account");
            return Start::Handed;
        }
        return Start::First; // cannot tell: better to open than to do nothing
    }
    if unsafe { GetLastError() } != ERROR_ALREADY_EXISTS {
        // The handle stays open (and the lock owned) until the process exits.
        return Start::First;
    }
    let started = Instant::now();
    let until = started + Duration::from_secs(5);
    loop {
        if let Some(w) = find(k) {
            let found = started.elapsed().as_millis();
            unsafe {
                if IsIconic(w) != 0 {
                    ShowWindow(w, SW_RESTORE);
                }
                SetForegroundWindow(w);
            }
            // Still marked after that: it was not closing (quit() unmarks first), so it stays open.
            if marked(w, k) {
                unsafe { CloseHandle(lock) };
                crate::app::log(&format!("handed over to the running nook after {found} ms"));
                return Start::Handed;
            }
        }
        let r = unsafe { WaitForSingleObject(lock, 250) };
        if r == WAIT_OBJECT_0 || r == WAIT_ABANDONED {
            return Start::First;
        }
        if Instant::now() > until {
            unsafe { CloseHandle(lock) };
            return Start::Handed;
        }
    }
}

/// A shown top-level window marked with this data folder's key (on this desktop).
fn find(k: u64) -> Option<HWND> {
    struct Search {
        key: u64,
        found: Option<HWND>,
    }
    unsafe extern "system" fn each(w: HWND, l: LPARAM) -> i32 {
        let s = unsafe { &mut *(l as *mut Search) };
        // Not shown yet means it is still starting: wait for it rather than show a window without its page.
        if unsafe { IsWindowVisible(w) } != 0 && marked(w, s.key) {
            s.found = Some(w);
            return 0;
        }
        1
    }
    let mut s = Search { key: k, found: None };
    unsafe { EnumWindows(Some(each), &mut s as *mut Search as LPARAM) };
    s.found
}

fn marked(w: HWND, k: u64) -> bool {
    let prop = wide(PROP);
    unsafe { GetPropW(w, prop.as_ptr()) as usize as u64 == k }
}

/// Marks the window so a second start can find it.
#[allow(clippy::not_unsafe_ptr_arg_deref)] // a window handle, passed to Windows as is
pub fn mark(w: HWND) {
    let prop = wide(PROP);
    unsafe { SetPropW(w, prop.as_ptr(), key() as usize as HANDLE) };
}

/// Before the window goes.
#[allow(clippy::not_unsafe_ptr_arg_deref)] // a window handle, passed to Windows as is
pub fn unmark(w: HWND) {
    let prop = wide(PROP);
    unsafe { RemovePropW(w, prop.as_ptr()) };
}
