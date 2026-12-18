//! One shell in a Windows pseudoconsole (ConPTY): a reader thread for its output, a writer thread for input,
//! and a waiter thread that reports when the process ends.

pub mod conpty;
pub mod output;

use std::ffi::c_void;
use std::io;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE};
use windows_sys::Win32::Storage::FileSystem::{ReadFile, WriteFile};
use windows_sys::Win32::System::Console::{COORD, HPCON};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::{
    CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT,
    GetExitCodeProcess, INFINITE, InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
    PROC_THREAD_ATTRIBUTE_JOB_LIST, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, PROCESS_INFORMATION, STARTF_USESTDHANDLES,
    STARTUPINFOEXW, UpdateProcThreadAttribute, WaitForSingleObject,
};

use conpty::wide;
pub use output::Output;

/// What to start and how big the console is at first.
#[derive(Clone, Debug)]
pub struct SpawnSpec {
    /// Full command line, program quoted if needed.
    pub command_line: String,
    pub cwd: Option<PathBuf>,
    /// The child's whole environment; `None` inherits nook's.
    pub env: Option<Vec<(String, String)>>,
    pub cols: u16,
    pub rows: u16,
    /// End every process the program started when the pane closes (agents; not shells).
    pub kill_tree: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PtyEvent {
    /// New output (or end of output) is ready to take.
    Output,
    /// The shell process ended with this exit code. Output may still be draining.
    Exited(u32),
}

pub type Notify = Arc<dyn Fn(PtyEvent) + Send + Sync>;

/// PTY threads still running, by kind (reader, writer, waiter, closer) — leak checks read these.
static LIVE: [AtomicUsize; 4] = [AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0)];

pub fn live_threads() -> [usize; 4] {
    [0, 1, 2, 3].map(|i| LIVE[i].load(Ordering::Acquire))
}

/// Counts a thread of kind `i` while it lives.
struct Alive(usize);
impl Alive {
    fn new(i: usize) -> Alive {
        LIVE[i].fetch_add(1, Ordering::AcqRel);
        Alive(i)
    }
}
impl Drop for Alive {
    fn drop(&mut self) {
        LIVE[self.0].fetch_sub(1, Ordering::AcqRel);
    }
}

/// A raw handle that closes itself and may cross threads.
struct Owned(HANDLE);
unsafe impl Send for Owned {}
impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CloseHandle(self.0) };
        }
    }
}

/// Input waiting for a console host that does not read (a hung or suspended program) is capped here; anything past
/// it is dropped rather than held in memory.
pub const MAX_QUEUED_INPUT: usize = 16 * 1024 * 1024;

pub struct Pty {
    hpc: Mutex<Option<HPCON>>,
    input: Mutex<Option<Sender<Vec<u8>>>>,
    queued: Arc<AtomicUsize>,
    pub output: Arc<Output>,
    pub pid: u32,
    /// The job the shell and everything it starts run in (for the pane's CPU and memory); `None` if Windows
    /// would not start the shell in one.
    pub job: Option<Arc<crate::procmon::Job>>,
    /// Its whole tree ends with it (an agent's pane), once.
    kill_tree: bool,
    ended_tree: std::sync::atomic::AtomicBool,
}

impl Pty {
    pub fn spawn(spec: &SpawnSpec, notify: Notify) -> io::Result<Pty> {
        let api = conpty::api();
        let (mut in_r, mut in_w, mut out_r, mut out_w): (HANDLE, HANDLE, HANDLE, HANDLE) =
            (null_mut(), null_mut(), null_mut(), null_mut());
        unsafe {
            if CreatePipe(&mut in_r, &mut in_w, null(), 0) == 0 {
                return Err(io::Error::last_os_error());
            }
            let (in_r, in_w) = (Owned(in_r), Owned(in_w));
            if CreatePipe(&mut out_r, &mut out_w, null(), 0) == 0 {
                return Err(io::Error::last_os_error());
            }
            let (out_r, out_w) = (Owned(out_r), Owned(out_w));

            let mut hpc: HPCON = 0;
            let size = COORD { X: spec.cols.max(2) as i16, Y: spec.rows.max(1) as i16 };
            let hr = (api.create)(size, in_r.0, out_w.0, 0, &mut hpc);
            if hr < 0 {
                return Err(io::Error::other(format!("CreatePseudoConsole failed: 0x{hr:08x}")));
            }
            // The console host holds its own copies now.
            drop(in_r);
            drop(out_w);

            // Start the shell in a job of its own; if that fails (nook itself in a job that forbids it), without.
            let mut job = crate::procmon::Job::new(spec.kill_tree);
            let started = match &job {
                Some(j) => start_process(spec, hpc, Some(j.raw())).or_else(|_| {
                    job = None;
                    start_process(spec, hpc, None)
                }),
                None => start_process(spec, hpc, None),
            };
            match started {
                Ok(pi) => {
                    CloseHandle(pi.hThread);
                    let output = Arc::new(Output::default());
                    spawn_reader(out_r, Arc::clone(&output), Arc::clone(&notify));
                    let queued = Arc::new(AtomicUsize::new(0));
                    let input = spawn_writer(in_w, Arc::clone(&queued));
                    spawn_waiter(Owned(pi.hProcess), notify);
                    Ok(Pty {
                        hpc: Mutex::new(Some(hpc)),
                        input: Mutex::new(Some(input)),
                        queued,
                        output,
                        pid: pi.dwProcessId,
                        job,
                        kill_tree: spec.kill_tree,
                        ended_tree: std::sync::atomic::AtomicBool::new(false),
                    })
                }
                Err(e) => {
                    (api.close)(hpc);
                    Err(e)
                }
            }
        }
    }

    /// Queue keystrokes or pasted text for the shell. Never blocks; returns false if it was dropped because the
    /// shell has not been reading (see `MAX_QUEUED_INPUT`).
    pub fn write(&self, bytes: Vec<u8>) -> bool {
        let n = bytes.len();
        if self.queued.load(Ordering::Acquire) + n > MAX_QUEUED_INPUT {
            return false;
        }
        if let Some(tx) = self.input.lock().unwrap().as_ref() {
            self.queued.fetch_add(n, Ordering::AcqRel);
            if tx.send(bytes).is_err() {
                self.queued.fetch_sub(n, Ordering::AcqRel);
                return false;
            }
            return true;
        }
        false
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        if let Some(hpc) = *self.hpc.lock().unwrap() {
            let size = COORD { X: cols.max(2) as i16, Y: rows.max(1) as i16 };
            unsafe { (conpty::api().resize)(hpc, size) };
        }
    }

    /// The shell ended: close the console so the reader sees the end of the output, keeping what is still
    /// buffered for the page.
    pub fn close_console(&self) {
        self.input.lock().unwrap().take();
        if let Some(hpc) = self.hpc.lock().unwrap().take() {
            // On Windows 10 this waits until the console host has written everything out; the reader keeps
            // draining meanwhile, so it must not run on the UI thread.
            let alive = Alive::new(3);
            let started = std::thread::Builder::new().name("pty-close".into()).spawn(move || {
                let _alive = alive;
                unsafe { (conpty::api().close)(hpc) }
            });
            if started.is_err() {
                // No thread to spare: close here rather than leak the console.
                unsafe { (conpty::api().close)(hpc) };
            }
        }
    }

    /// The tab is going away: drop pending output and close the console (attached console programs get the
    /// close signal, the way closing a Windows Terminal tab works).
    pub fn shutdown(&self) {
        self.output.discard();
        self.close_console();
        // An agent's pane: what is still running in its job a moment after the close signal is ended (a program that
        // ignores it, or a helper outside the console, would otherwise live on while anything holds this Pty).
        if self.kill_tree
            && let Some(job) = self.job.clone()
            && !self.ended_tree.swap(true, Ordering::AcqRel)
        {
            let _ = std::thread::Builder::new().name("pty-end-tree".into()).spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(3));
                job.terminate();
            });
        }
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        self.shutdown();
    }
}

unsafe fn start_process(spec: &SpawnSpec, hpc: HPCON, job: Option<HANDLE>) -> io::Result<PROCESS_INFORMATION> {
    unsafe {
        let count = if job.is_some() { 2 } else { 1 };
        let mut size = 0usize;
        InitializeProcThreadAttributeList(null_mut(), count, 0, &mut size);
        // usize-aligned.
        let mut list_buf = vec![0usize; size.div_ceil(std::mem::size_of::<usize>())];
        let list = list_buf.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST;
        if InitializeProcThreadAttributeList(list, count, 0, &mut size) == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut ok = UpdateProcThreadAttribute(
            list,
            0,
            PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
            hpc as *const c_void,
            std::mem::size_of::<HPCON>(),
            null_mut(),
            null(),
        );
        // The attribute points at this array until CreateProcessW returns.
        let jobs: [HANDLE; 1] = [job.unwrap_or(null_mut())];
        if ok != 0 && job.is_some() {
            ok = UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_JOB_LIST as usize,
                jobs.as_ptr() as *const c_void,
                std::mem::size_of::<HANDLE>(),
                null_mut(),
                null(),
            );
        }
        if ok == 0 {
            let e = io::Error::last_os_error();
            DeleteProcThreadAttributeList(list);
            return Err(e);
        }
        let mut si: STARTUPINFOEXW = std::mem::zeroed();
        si.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
        si.lpAttributeList = list;
        // Without this the child takes nook's own (redirected or absent) stdio instead of the pseudoconsole.
        si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;

        let mut cmd = wide(&spec.command_line);
        let cwd = spec.cwd.as_ref().map(|p| wide(&p.to_string_lossy()));
        let env = spec.env.as_ref().map(|v| env_block(v));
        let mut flags = EXTENDED_STARTUPINFO_PRESENT;
        if env.is_some() {
            flags |= CREATE_UNICODE_ENVIRONMENT;
        }
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        let ok = CreateProcessW(
            null(),
            cmd.as_mut_ptr(),
            null(),
            null(),
            0,
            flags,
            env.as_ref().map_or(null(), |e| e.as_ptr() as *const c_void),
            cwd.as_ref().map_or(null(), |c| c.as_ptr()),
            &si.StartupInfo,
            &mut pi,
        );
        let err = GetLastError();
        DeleteProcThreadAttributeList(list);
        if ok == 0 {
            return Err(io::Error::from_raw_os_error(err as i32));
        }
        Ok(pi)
    }
}

/// `NAME=value\0...\0\0` in UTF-16, sorted case-insensitively by name as Windows expects.
pub fn env_block(vars: &[(String, String)]) -> Vec<u16> {
    let mut v: Vec<&(String, String)> = vars.iter().filter(|(k, _)| !k.is_empty() && !k.contains('=')).collect();
    v.sort_by_key(|(k, _)| k.to_uppercase());
    let mut out = Vec::new();
    for (k, val) in v {
        out.extend(k.encode_utf16());
        out.push('=' as u16);
        out.extend(val.encode_utf16());
        out.push(0);
    }
    if out.is_empty() {
        out.push(0);
    }
    out.push(0);
    out
}

fn spawn_reader(pipe: Owned, output: Arc<Output>, notify: Notify) {
    let alive = Alive::new(0);
    std::thread::Builder::new()
        .name("pty-read".into())
        .spawn(move || {
            // Declared first so it is dropped last: the count drops only after the handle is closed.
            let _alive = alive;
            // Move the whole handle in (edition 2024 would otherwise capture only the raw pointer field).
            let pipe = pipe;
            let mut buf = vec![0u8; 16 * 1024];
            loop {
                let mut n = 0u32;
                let ok = unsafe { ReadFile(pipe.0, buf.as_mut_ptr(), buf.len() as u32, &mut n, null_mut()) };
                if ok == 0 || n == 0 {
                    break;
                }
                if output.push(&buf[..n as usize]) {
                    notify(PtyEvent::Output);
                }
            }
            if output.finish() {
                notify(PtyEvent::Output);
            }
        })
        .expect("start the PTY reader thread");
}

fn spawn_writer(pipe: Owned, queued: Arc<AtomicUsize>) -> Sender<Vec<u8>> {
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    let alive = Alive::new(1);
    std::thread::Builder::new()
        .name("pty-write".into())
        .spawn(move || {
            // Declared first so it is dropped last: the count drops only after the handle is closed.
            let _alive = alive;
            // Move the whole handle in (edition 2024 would otherwise capture only the raw pointer field).
            let pipe = pipe;
            for bytes in rx {
                let _done = Done(&queued, bytes.len());
                let mut rest = &bytes[..];
                while !rest.is_empty() {
                    let mut n = 0u32;
                    let ok = unsafe { WriteFile(pipe.0, rest.as_ptr(), rest.len() as u32, &mut n, null_mut()) };
                    if ok == 0 || n == 0 {
                        return;
                    }
                    rest = &rest[n as usize..];
                }
            }
        })
        .expect("start the PTY writer thread");
    tx
}

/// Takes a written (or abandoned) buffer off the queued-input count when it goes out of scope.
struct Done<'a>(&'a AtomicUsize, usize);
impl Drop for Done<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(self.1, Ordering::AcqRel);
    }
}

fn spawn_waiter(process: Owned, notify: Notify) {
    let alive = Alive::new(2);
    std::thread::Builder::new()
        .name("pty-wait".into())
        .spawn(move || {
            // Declared first so it is dropped last: the count drops only after the handle is closed.
            let _alive = alive;
            // Move the whole handle in (edition 2024 would otherwise capture only the raw pointer field).
            let process = process;
            let mut code = 0u32;
            unsafe {
                WaitForSingleObject(process.0, INFINITE);
                GetExitCodeProcess(process.0, &mut code);
            }
            notify(PtyEvent::Exited(code));
        })
        .expect("start the PTY waiter thread");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(b: &[u16]) -> Vec<String> {
        String::from_utf16(b).unwrap().split('\0').filter(|s| !s.is_empty()).map(str::to_string).collect()
    }

    #[test]
    fn env_block_is_sorted_and_double_terminated() {
        let b = env_block(&[("b".into(), "2".into()), ("A".into(), "1".into()), ("bad=name".into(), "x".into())]);
        assert_eq!(&b[b.len() - 2..], &[0, 0]);
        assert_eq!(decode(&b), vec!["A=1", "b=2"]);
    }

    #[test]
    fn empty_env_block_is_two_nuls() {
        assert_eq!(env_block(&[]), vec![0, 0]);
    }
}
