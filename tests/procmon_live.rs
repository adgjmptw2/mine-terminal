//! The sampler on real processes: what a job's process starts later is counted, a busy job shows CPU, memory
//! matches the process's own counters, and reading a job opens nothing that stays open.

use std::os::windows::io::AsRawHandle;
use std::process::{Child, Command};
use std::sync::Arc;
use std::time::{Duration, Instant};

use nook::procmon::{Job, Sampler, private_ws};

fn handle_count() -> u32 {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};
    let mut n = 0;
    unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut n) };
    n
}

fn in_job(mut cmd: Command) -> (Arc<Job>, Child) {
    use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
    let job = Job::new(false).expect("job");
    let child = cmd.spawn().unwrap();
    assert_ne!(unsafe { AssignProcessToJobObject(job.raw(), child.as_raw_handle()) }, 0);
    (job, child)
}

#[test]
fn jobs_count_children_cpu_and_memory() {
    // cmd starts a second ping a second after it was put in the job: that ping is in the job too.
    let mut c = Command::new("cmd.exe");
    c.args(["/d", "/c", "ping -n 2 127.0.0.1 >nul & ping -n 5 127.0.0.1 >nul"]);
    let (idle_job, mut idle) = in_job(c);
    // A busy PowerShell loop for ~4 s.
    let mut b = Command::new("powershell.exe");
    b.args(["-NoProfile", "-Command", "$e=[DateTime]::Now.AddSeconds(4); while([DateTime]::Now -lt $e){}"]);
    let (busy_job, mut busy) = in_job(b);
    std::thread::sleep(Duration::from_millis(1800));

    let pids = idle_job.pids();
    assert!(pids.contains(&idle.id()), "cmd in its job: {pids:?}");
    assert_eq!(pids.len(), 2, "cmd and the ping it started later: {pids:?}");

    let cpus = unsafe { windows_sys::Win32::System::Threading::GetActiveProcessorCount(0xffff) };
    let mut s = Sampler::new(cpus);
    let read = |s: &mut Sampler| s.sample(&[(1, busy_job.usage()), (2, idle_job.usage())], Instant::now());
    read(&mut s);
    std::thread::sleep(Duration::from_millis(1000));
    let res = read(&mut s);
    let busy_u = res[0].1.clone().expect("busy job");
    let idle_u = res[1].1.clone().expect("idle job");
    // One core busy: about 100/cpus percent of the machine.
    let busy_pct = busy_u.cpu_pct.unwrap();
    assert!(busy_pct > 100.0 / cpus as f64 * 0.3, "busy cpu {busy_pct}");
    assert!(idle_u.cpu_pct.unwrap() < 5.0, "idle cpu {:?}", idle_u.cpu_pct);
    // Memory is the processes' private working sets.
    let ps = private_ws(busy.id()).unwrap();
    assert!(busy_u.mem >= ps / 2 && busy_u.mem <= ps * 2, "job {} vs process {}", busy_u.mem, ps);
    assert!(busy_u.mem > 10 << 20, "powershell private memory {}", busy_u.mem);

    // Reading jobs leaves no handles behind; time one pane's read.
    let before = handle_count();
    let t = Instant::now();
    for _ in 0..200 {
        let _ = busy_job.usage();
    }
    let per_read = t.elapsed() / 200;
    let after = handle_count();
    assert!(after <= before, "handles {before} -> {after}");
    println!("one pane read: {per_read:?}");
    assert!(per_read < Duration::from_millis(2), "{per_read:?}");

    let _ = busy.wait();
    let _ = idle.kill();
    let _ = idle.wait();
}

/// A job made to kill its tree ends a batch shim's grandchild when the job closes (an agent pane closing).
#[test]
fn kill_on_close_ends_the_tree() {
    let (job, mut child) = {
        use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
        let job = Job::new(true).expect("job");
        let child = Command::new("cmd.exe").args(["/d", "/c", "ping -n 30 127.0.0.1 >nul"]).spawn().unwrap();
        assert_ne!(unsafe { AssignProcessToJobObject(job.raw(), child.as_raw_handle()) }, 0);
        (job, child)
    };
    std::thread::sleep(Duration::from_millis(800));
    let pids = job.pids();
    assert!(pids.len() >= 2, "cmd and ping: {pids:?}");
    drop(job);
    std::thread::sleep(Duration::from_millis(500));
    assert!(child.try_wait().unwrap().is_some(), "cmd ended with its job");
    for pid in pids {
        assert!(!alive(pid), "process {pid} still running");
    }
}

/// Still running (an exited process can still be opened while someone holds a handle to it).
fn alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
    unsafe {
        let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if h.is_null() {
            return false;
        }
        let running = WaitForSingleObject(h, 0) == WAIT_TIMEOUT;
        CloseHandle(h);
        running
    }
}
