//! Opening and closing a pseudoconsole many times must not leave handles behind in nook's process.
//! (A shell is started and closed 20 times; all PTY threads must end and the handle count must come back.)

use nook::pty::{Pty, SpawnSpec, live_threads};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn handle_count() -> u32 {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};
    let mut n = 0u32;
    unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut n) };
    n
}

fn wait_threads_idle() {
    let deadline = Instant::now() + Duration::from_secs(10);
    while live_threads() != [0, 0, 0, 0] && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(live_threads(), [0, 0, 0, 0], "PTY threads still running");
}

fn one_round() {
    let system = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let spec = SpawnSpec {
        command_line: format!(r"{system}\System32\cmd.exe /k"),
        cwd: None,
        env: None,
        cols: 80,
        rows: 24,
        kill_tree: false,
    };
    let pty = Pty::spawn(&spec, Arc::new(|_| {})).expect("spawn cmd");
    std::thread::sleep(Duration::from_millis(150));
    drop(pty);
    wait_threads_idle();
}

/// The console host alone, no shell: create and close a pseudoconsole 20 times.
#[test]
#[ignore = "diagnostic: measures the system's ConPTY itself"]
fn bare_pseudoconsole_handles() {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::Console::COORD;
    use windows_sys::Win32::System::Pipes::CreatePipe;
    let api = nook::pty::conpty::api();
    let round = || unsafe {
        let (mut ir, mut iw, mut or, mut ow): (HANDLE, HANDLE, HANDLE, HANDLE) =
            (null_mut(), null_mut(), null_mut(), null_mut());
        CreatePipe(&mut ir, &mut iw, null(), 0);
        CreatePipe(&mut or, &mut ow, null(), 0);
        let mut hpc = 0isize;
        (api.create)(COORD { X: 80, Y: 24 }, ir, ow, 0, &mut hpc);
        CloseHandle(ir);
        CloseHandle(ow);
        // Drain while closing (Windows 10 waits for the output to be read).
        let or2 = or as usize;
        let t = std::thread::spawn(move || {
            let mut b = [0u8; 4096];
            let mut n = 0u32;
            while windows_sys::Win32::Storage::FileSystem::ReadFile(
                or2 as HANDLE,
                b.as_mut_ptr(),
                4096,
                &mut n,
                null_mut(),
            ) != 0
                && n > 0
            {}
        });
        (api.close)(hpc);
        t.join().unwrap();
        CloseHandle(or);
        CloseHandle(iw);
    };
    round();
    std::thread::sleep(Duration::from_millis(300));
    let before = handle_count();
    for _ in 0..20 {
        round();
    }
    std::thread::sleep(Duration::from_millis(500));
    eprintln!("bare pseudoconsole (sideloaded={}): handles before {before}, after {}", api.sideloaded, handle_count());
}

#[test]
fn no_handles_left_after_twenty_shells() {
    // Warm up once (the console API and thread pool allocate on first use).
    one_round();
    std::thread::sleep(Duration::from_millis(300));
    let before = handle_count();
    for _ in 0..20 {
        one_round();
    }
    std::thread::sleep(Duration::from_millis(500));
    let after = handle_count();
    eprintln!("handles before {before}, after {after}");
    // Windows 10's own ConPTY (kernel32) keeps one handle per pseudoconsole after ClosePseudoConsole: measured
    // with no shell at all (`bare_pseudoconsole_handles`, 12/08: +20 over 20). Everything nook opens itself must
    // still come back.
    let system_leak = if nook::pty::conpty::api().sideloaded { 0 } else { 20 };
    assert!(after <= before + system_leak + 5, "handles grew from {before} to {after} over 20 shells");
}
