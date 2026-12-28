//! Per-pane CPU and memory.
//!
//! Each pane's shell starts inside its own job object, so whatever it starts lands in the job too (a program may
//! still ask to break away). The job keeps the total CPU time of all its processes, including ones that already
//! ended (a build's compiler runs), and lists the ones still running; memory is the sum of their private working
//! sets (Task Manager's "Memory" column). What broke away (agy does, with 200 MB) is found by who started it, from a
//! list of the PC's processes read again only when one started or ended, and counted too; the job remembers it after
//! its starter ended.
//!
//! The sampler thread runs only while the window is focused and not minimized and some pane is visible; otherwise
//! it sleeps on a condition variable (no wakeups at all, e.g. while a game has the screen).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};

/// A job object a pane's shell runs in. Closing it (when the pane and the sampler let go) leaves the processes
/// running, as before.
pub struct Job {
    handle: HANDLE,
    strays: Mutex<Strays>,
}

/// The programs a pane started that broke away from its job, by pid and start.
#[derive(Default)]
struct Strays {
    /// Their CPU time when last read.
    seen: HashMap<(u32, u64), i64>,
    /// The CPU time they used since they were first seen, those that ended too.
    used: i64,
}

/// A program of a pane: with its start, `pid` names one process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Member {
    pub pid: u32,
    pub started: u64,
    /// The pid of what started it (which may have ended).
    pub parent: u32,
    /// Outside the pane's job.
    pub stray: bool,
}

struct Looked {
    member: Member,
    cpu: i64,
    in_job: bool,
}

/// Every running process's parent and exe file name (`process_table`).
pub type Table = HashMap<u32, (u32, String)>;
/// A pane's programs looked at, at most.
const MOST: usize = 512;

// The handle is only used with thread-safe kernel calls.
unsafe impl Send for Job {}
unsafe impl Sync for Job {}

impl Drop for Job {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.handle) };
    }
}

impl Job {
    /// A new job whose processes may break away when they ask to (installers and updaters do). With
    /// `kill_on_close`, closing the job (the pane went away) ends every process still in it: an agent's helpers
    /// (a batch shim's node, MCP servers) do not outlive its pane. A shell's job does not, so programs started
    /// from a shell keep running as they always did.
    pub fn new(kill_on_close: bool) -> Option<Arc<Job>> {
        use windows_sys::Win32::System::JobObjects::{
            CreateJobObjectW, JOB_OBJECT_LIMIT_BREAKAWAY_OK, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
        };
        unsafe {
            let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if h.is_null() {
                return None;
            }
            let job = Job { handle: h, strays: Mutex::default() };
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags =
                JOB_OBJECT_LIMIT_BREAKAWAY_OK | if kill_on_close { JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE } else { 0 };
            let ok = SetInformationJobObject(
                job.handle,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            (ok != 0).then(|| Arc::new(job))
        }
    }

    pub fn raw(&self) -> HANDLE {
        self.handle
    }

    /// Starts `cmd` in the job: held still until it is in, so nothing it starts is left out. `flags`: its creation
    /// flags. An error, and no program left, when it cannot be put in.
    pub fn start(&self, cmd: &mut std::process::Command, flags: u32) -> std::io::Result<std::process::Child> {
        use std::os::windows::{io::AsRawHandle, process::CommandExt};
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
        };
        use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
        use windows_sys::Win32::System::Threading::{CREATE_SUSPENDED, OpenThread, ResumeThread, THREAD_SUSPEND_RESUME};
        let mut child = cmd.creation_flags(flags | CREATE_SUSPENDED).spawn()?;
        let mut going = false;
        unsafe {
            if AssignProcessToJobObject(self.handle, child.as_raw_handle() as _) != 0 {
                let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
                if snap != INVALID_HANDLE_VALUE {
                    let mut t: THREADENTRY32 = std::mem::zeroed();
                    t.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
                    let mut more = Thread32First(snap, &mut t) != 0;
                    while more {
                        if t.th32OwnerProcessID == child.id() {
                            let h = OpenThread(THREAD_SUSPEND_RESUME, 0, t.th32ThreadID);
                            if !h.is_null() {
                                going |= ResumeThread(h) != u32::MAX;
                                CloseHandle(h);
                            }
                        }
                        more = Thread32Next(snap, &mut t) != 0;
                    }
                    CloseHandle(snap);
                }
            }
        }
        if !going {
            let e = std::io::Error::last_os_error();
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        Ok(child)
    }

    /// Ends every process still in the job.
    pub fn terminate(&self) {
        use windows_sys::Win32::System::JobObjects::TerminateJobObject;
        unsafe { TerminateJobObject(self.handle, 1) };
    }

    /// User + kernel time of every process that ever ran in the job, 100 ns units.
    pub fn cpu_time(&self) -> Option<i64> {
        use windows_sys::Win32::System::JobObjects::{
            JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JobObjectBasicAccountingInformation, QueryInformationJobObject,
        };
        unsafe {
            let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = std::mem::zeroed();
            let ok = QueryInformationJobObject(
                self.handle,
                JobObjectBasicAccountingInformation,
                (&mut info as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                std::ptr::null_mut(),
            );
            (ok != 0).then(|| info.TotalUserTime.saturating_add(info.TotalKernelTime))
        }
    }

    /// The job's running processes (at most 512).
    pub fn pids(&self) -> Vec<u32> {
        use windows_sys::Win32::System::JobObjects::{JobObjectBasicProcessIdList, QueryInformationJobObject};
        const MAX: usize = MOST;
        // JOBOBJECT_BASIC_PROCESS_ID_LIST: two u32 counts, then the ids as usize.
        let mut buf = vec![0usize; 1 + MAX];
        let ok = unsafe {
            QueryInformationJobObject(
                self.handle,
                JobObjectBasicProcessIdList,
                buf.as_mut_ptr().cast(),
                (buf.len() * std::mem::size_of::<usize>()) as u32,
                std::ptr::null_mut(),
            )
        };
        // More than MAX processes fails with ERROR_MORE_DATA but still fills the list.
        let listed = (buf[0] >> 32) as usize;
        if ok == 0 && listed == 0 {
            return Vec::new();
        }
        buf[1..=listed.min(MAX)].iter().map(|&p| p as u32).collect()
    }

    /// The pane's running programs: those in the job, then what they started that broke away from it, and what broke
    /// away earlier and still runs though its starter ended. `table`: `process_table()` just now; None: nothing on the
    /// PC started since the last one, so there is nothing new to find.
    ///
    /// The lists give pids only, and a pid may belong to another program by the time it is looked at: each is taken
    /// only for what the process itself says (in this job; started by that one, which still runs).
    pub fn members(&self, table: Option<&Table>) -> Vec<Member> {
        let pids = self.pids();
        let mut have: HashSet<u32> = pids.iter().copied().collect();
        let mut all: Vec<Member> = pids.into_iter().filter_map(|pid| self.look_at(pid)).filter(|l| l.in_job).map(|l| l.member).collect();
        let mut strays = self.strays.lock().unwrap();
        strays.seen.retain(|&(pid, at), _| match self.look_at(pid).filter(|l| l.member.started == at) {
            Some(l) => {
                if have.insert(pid) {
                    all.push(Member { stray: true, ..l.member });
                }
                true
            }
            None => false,
        });
        let Some(table) = table else { return all };
        let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
        for (&pid, (parent, _)) in table {
            if !have.contains(&pid) {
                children.entry(*parent).or_default().push(pid);
            }
        }
        let mut i = 0;
        while i < all.len() && all.len() < MOST {
            let parent = all[i];
            i += 1;
            for kid in children.remove(&parent.pid).unwrap_or_default() {
                let Some(l) = self.look_at(kid) else { continue };
                // Started by this very parent: it was there before, and is there still.
                let of_it = l.member.parent == parent.pid && l.member.started >= parent.started && started_at(parent.pid) == Some(parent.started);
                if of_it {
                    if !l.in_job {
                        strays.seen.insert((kid, l.member.started), l.cpu);
                    }
                    all.push(Member { stray: !l.in_job, ..l.member });
                }
            }
        }
        all
    }

    /// Process `pid` as it is now, all of it read through one handle.
    fn look_at(&self, pid: u32) -> Option<Looked> {
        use windows_sys::Win32::System::JobObjects::IsProcessInJob;
        use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return None;
            }
            let mut inside = 0;
            let in_job = IsProcessInJob(h, self.handle, &mut inside) != 0 && inside != 0;
            let parent = parent_of(h);
            let times = times_of(h);
            CloseHandle(h);
            let (started, cpu) = times?;
            Some(Looked { member: Member { pid, started, parent: parent?, stray: false }, cpu, in_job })
        }
    }

    /// CPU time so far and memory now.
    pub fn usage(&self, table: Option<&Table>) -> Option<(i64, u64)> {
        let cpu = self.cpu_time()?;
        let mem = self.members(table).into_iter().filter_map(|m| private_ws(m.pid)).sum();
        let mut strays = self.strays.lock().unwrap();
        let mut more = 0;
        for (&(pid, at), before) in strays.seen.iter_mut() {
            if let Some((_, now)) = times(pid).filter(|t| t.0 == at) {
                more += (now - *before).max(0);
                *before = now;
            }
        }
        strays.used += more;
        Some((cpu + strays.used, mem))
    }
}

/// The parent of process `pid`, if it is still listed.
pub fn parent_pid(pid: u32) -> Option<u32> {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut found = None;
        let mut ok = Process32FirstW(snap, &mut e);
        while ok != 0 {
            if e.th32ProcessID == pid {
                found = Some(e.th32ParentProcessID);
                break;
            }
            ok = Process32NextW(snap, &mut e);
        }
        CloseHandle(snap);
        found
    }
}

/// The running processes' pids, in the system's order (some microseconds; `process_table` takes milliseconds).
fn running() -> Vec<u32> {
    use windows_sys::Win32::System::ProcessStatus::K32EnumProcesses;
    let mut buf = vec![0u32; 1024];
    loop {
        let mut bytes = 0u32;
        let size = (buf.len() * 4) as u32;
        if unsafe { K32EnumProcesses(buf.as_mut_ptr(), size, &mut bytes) } == 0 {
            return Vec::new();
        }
        if bytes < size {
            buf.truncate(bytes as usize / 4);
            return buf;
        }
        // Full: there may be more.
        buf = vec![0; buf.len() * 2];
    }
}

/// Every running process's parent and exe file name, from one snapshot.
pub fn process_table() -> Table {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    let mut out = HashMap::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut e);
        while ok != 0 {
            let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            out.insert(e.th32ProcessID, (e.th32ParentProcessID, String::from_utf16_lossy(&e.szExeFile[..len])));
            ok = Process32NextW(snap, &mut e);
        }
        CloseHandle(snap);
    }
    out
}

/// The file name of a process's exe ("pwsh.exe"), if it can be read.
pub fn image_name(pid: u32) -> Option<String> {
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        if ok == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        path.rsplit('\\').next().map(str::to_string)
    }
}

/// When process `pid` started (FILETIME: 100 ns since 1601) while it still runs; None once it ended or when it cannot
/// be opened. With the pid it names one process (a pid alone may be reused).
pub fn started_at(pid: u32) -> Option<u64> {
    times(pid).map(|t| t.0)
}

/// When process `pid` started, and the CPU time it used so far (100 ns units); as `started_at`.
fn times(pid: u32) -> Option<(u64, i64)> {
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let t = times_of(h);
        CloseHandle(h);
        t
    }
}

/// The pid of what started an open process.
///
/// # Safety
/// `h` is a process handle with PROCESS_QUERY_LIMITED_INFORMATION.
unsafe fn parent_of(h: HANDLE) -> Option<u32> {
    use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, ProcessBasicInformation};
    // PROCESS_BASIC_INFORMATION, each field a pointer wide on 64-bit: the last is the parent's pid.
    let mut info = [0usize; 6];
    let mut n = 0u32;
    let ok = unsafe { NtQueryInformationProcess(h, ProcessBasicInformation, info.as_mut_ptr().cast(), size_of_val(&info) as u32, &mut n) };
    (ok >= 0 && n as usize == size_of_val(&info)).then_some(info[5] as u32)
}

/// `times` of an open process.
///
/// # Safety
/// `h` is a process handle with PROCESS_QUERY_LIMITED_INFORMATION.
pub(crate) unsafe fn times_of(h: HANDLE) -> Option<(u64, i64)> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, GetProcessTimes};
    const STILL_ACTIVE: u32 = 259;
    let zero = || FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let whole = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64;
    let (mut created, mut exited, mut kernel, mut user) = (zero(), zero(), zero(), zero());
    let mut code = 0u32;
    let ok = unsafe { GetProcessTimes(h, &mut created, &mut exited, &mut kernel, &mut user) != 0 && GetExitCodeProcess(h, &mut code) != 0 };
    (ok && code == STILL_ACTIVE).then(|| (whole(created), (whole(kernel) + whole(user)) as i64))
}

/// A process's private working set in bytes (Task Manager's "Memory"), if it can be read.
pub fn private_ws(pid: u32) -> Option<u64> {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX2};
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        // Query-limited is enough for the memory counters (no VM read access), so more processes can be read.
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut c: PROCESS_MEMORY_COUNTERS_EX2 = std::mem::zeroed();
        c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32;
        let ok = K32GetProcessMemoryInfo(h, (&mut c as *mut PROCESS_MEMORY_COUNTERS_EX2).cast(), c.cb);
        CloseHandle(h);
        (ok != 0).then_some(c.PrivateWorkingSetSize as u64)
    }
}

/// What a pane shows: CPU as a share of the whole machine (Task Manager's scale) once there is a previous
/// sample, and private memory.
#[derive(Debug, Clone, PartialEq)]
pub struct Usage {
    pub cpu_pct: Option<f64>,
    pub mem: u64,
}

/// Turns CPU times into rates. Keyed by pane; a pane that leaves the screen loses its baseline.
pub struct Sampler {
    prev: HashMap<u32, (Instant, i64)>,
    cpus: u32,
}

impl Sampler {
    pub fn new(cpus: u32) -> Sampler {
        Sampler { prev: HashMap::new(), cpus: cpus.max(1) }
    }

    /// Forget every baseline (after a pause).
    pub fn reset(&mut self) {
        self.prev.clear();
    }

    /// `readings` are `(pane, Some((cpu time, memory)))`, or `None` where the job could not be read.
    pub fn sample(&mut self, readings: &[(u32, Option<(i64, u64)>)], now: Instant) -> Vec<(u32, Option<Usage>)> {
        let mut next = HashMap::with_capacity(readings.len());
        let out = readings
            .iter()
            .map(|&(pane, r)| {
                let usage = r.map(|(cpu, mem)| {
                    let cpu_pct = self.prev.get(&pane).and_then(|&(t, before)| {
                        let wall_100ns = (now.saturating_duration_since(t).as_nanos() / 100) as f64;
                        (wall_100ns >= 1.0).then(|| {
                            ((cpu - before).max(0) as f64 / (wall_100ns * self.cpus as f64) * 100.0).clamp(0.0, 100.0)
                        })
                    });
                    next.insert(pane, (now, cpu));
                    Usage { cpu_pct, mem }
                });
                (pane, usage)
            })
            .collect();
        self.prev = next;
        out
    }
}

/// "0%", "0.4%", "12%".
pub fn fmt_cpu(pct: f64) -> String {
    if pct < 0.05 {
        "0%".into()
    } else if pct < 10.0 {
        format!("{pct:.1}%")
    } else {
        format!("{pct:.0}%")
    }
}

/// "64MB", "1.2GB".
pub fn fmt_mem(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb >= 1024.0 { format!("{:.1}GB", mb / 1024.0) } else { format!("{mb:.0}MB") }
}

fn logical_cpus() -> u32 {
    use windows_sys::Win32::System::Threading::GetActiveProcessorCount;
    // ALL_PROCESSOR_GROUPS
    unsafe { GetActiveProcessorCount(0xffff) }.max(1)
}

// ---- the thread ---------------------------------------------------------------------------------------------

/// What the page shows for a pane: CPU (`None` until there is a previous sample) and memory; `None` = no numbers.
pub type Shown = Option<(Option<String>, String)>;

#[derive(Default)]
struct Shared {
    roots: Vec<(u32, Arc<Job>)>,
    active: bool,
    /// Set when sampling pauses (unfocused, minimized); the next sample starts from a new baseline, so CPU is
    /// never averaged over the paused time.
    paused: bool,
    quit: bool,
    /// Bumped on every change so a waiting thread knows to look again.
    generation: u64,
}

/// Samples the visible panes every 3 s while active and hands the ones whose text changed to `send`. `send`
/// returning false stops the thread.
pub struct Monitor {
    shared: Arc<(Mutex<Shared>, Condvar)>,
}

pub const INTERVAL: Duration = Duration::from_secs(3);
/// The soonest the sampler looks again after a change in the visible panes.
const THROTTLE: Duration = Duration::from_millis(500);

fn same_roots(a: &[(u32, Arc<Job>)], b: &[(u32, Arc<Job>)]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|((x, j), (y, k))| x == y && Arc::ptr_eq(j, k))
}

impl Monitor {
    pub fn start<F>(send: F) -> Monitor
    where
        F: Fn(Vec<(u32, Shown)>) -> bool + Send + 'static,
    {
        let shared: Arc<(Mutex<Shared>, Condvar)> = Arc::default();
        let s = Arc::clone(&shared);
        let _ = std::thread::Builder::new().name("procmon".into()).spawn(move || run(&s, send));
        Monitor { shared }
    }

    fn update(&self, f: impl FnOnce(&mut Shared)) {
        let (m, cv) = &*self.shared;
        let mut g = m.lock().unwrap();
        f(&mut g);
        g.generation += 1;
        cv.notify_all();
    }

    /// The panes on screen with their jobs.
    pub fn set_roots(&self, mut roots: Vec<(u32, Arc<Job>)>) {
        roots.sort_unstable_by_key(|r| r.0);
        let (m, _) = &*self.shared;
        if same_roots(&m.lock().unwrap().roots, &roots) {
            return;
        }
        // No visible panes pauses sampling like losing focus does: the next CPU rate starts from a new baseline.
        self.update(|s| {
            s.paused |= roots.is_empty();
            s.roots = roots;
        });
    }

    /// Focused and not minimized.
    pub fn set_active(&self, active: bool) {
        let (m, _) = &*self.shared;
        if m.lock().unwrap().active == active {
            return;
        }
        self.update(|s| {
            s.active = active;
            s.paused |= !active;
        });
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        self.update(|s| s.quit = true);
    }
}

fn run<F>(shared: &(Mutex<Shared>, Condvar), send: F)
where
    F: Fn(Vec<(u32, Shown)>) -> bool,
{
    let (m, cv) = shared;
    let mut sampler = Sampler::new(logical_cpus());
    let mut shown: HashMap<u32, Shown> = HashMap::new();
    // The panes and the processes the last table was read for.
    let mut looked: (u64, Vec<u32>) = (u64::MAX, Vec::new());
    loop {
        // Sleep (no timer at all) until there is something to watch.
        {
            let mut g = m.lock().unwrap();
            while !g.quit && !(g.active && !g.roots.is_empty()) {
                g = cv.wait(g).unwrap();
            }
        }
        // Not under the lock (the window's thread takes it too).
        let pids = running();
        let watched = m.lock().unwrap().generation;
        let table = (pids.is_empty() || looked.0 != watched || looked.1 != pids).then(process_table);
        let (roots, generation) = {
            let mut g = m.lock().unwrap();
            if g.quit {
                return;
            }
            if !g.active || g.roots.is_empty() {
                continue;
            }
            if g.paused {
                sampler.reset();
                g.paused = false;
            }
            (g.roots.clone(), g.generation)
        };
        // Not under the lock either: each program of the panes is opened. A pane closed meanwhile keeps its job a
        // moment longer here (an agent's is ended by name; pty).
        let readings: Vec<(u32, Option<(i64, u64)>)> = roots.iter().map(|(pane, job)| (*pane, job.usage(table.as_ref()))).collect();
        drop(roots);
        looked = (watched, pids);
        let res = sampler.sample(&readings, Instant::now());
        let mut changed = Vec::new();
        let mut waiting_for_cpu = false;
        for (pane, u) in res {
            waiting_for_cpu |= u.as_ref().is_some_and(|u| u.cpu_pct.is_none());
            // Right after a pause there is no CPU rate yet: keep showing the last one instead of blinking it off.
            let last_cpu = shown.get(&pane).and_then(|s| s.as_ref()).and_then(|(c, _)| c.clone());
            // A shell that is only starting has no memory to speak of yet: show nothing rather than "0MB".
            let text: Shown =
                u.filter(|u| u.mem >= 1 << 20).map(|u| (u.cpu_pct.map(fmt_cpu).or(last_cpu), fmt_mem(u.mem)));
            if shown.get(&pane) != Some(&text) {
                shown.insert(pane, text.clone());
                changed.push((pane, text));
            }
        }
        // Hidden panes keep their last text, so a tab shown again keeps its numbers until the next sample
        // (the page keeps showing them too). Bounded: panes that are long gone are dropped now and then.
        if shown.len() > 256 {
            shown.retain(|p, _| readings.iter().any(|(r, _)| r == p));
        }
        if !changed.is_empty() && !send(changed) {
            return;
        }
        // A pane that just appeared gets its CPU a second later; otherwise every 3 s. A change in the visible
        // panes cuts the wait short, at most twice a second.
        let sampled = Instant::now();
        let deadline = sampled + if waiting_for_cpu { Duration::from_secs(1) } else { INTERVAL };
        let mut g = m.lock().unwrap();
        loop {
            if g.quit {
                return;
            }
            // Paused or nothing to watch: back to the top, which waits without any timer.
            if !g.active || g.roots.is_empty() {
                break;
            }
            let until = if g.generation != generation { (sampled + THROTTLE).min(deadline) } else { deadline };
            let now = Instant::now();
            if now >= until {
                break;
            }
            g = cv.wait_timeout(g, until - now).unwrap().0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_is_a_share_of_the_whole_machine() {
        let t0 = Instant::now();
        let mut s = Sampler::new(4);
        let first = s.sample(&[(1, Some((1_000_000, 64 << 20))), (2, None)], t0);
        assert_eq!(first, vec![(1, Some(Usage { cpu_pct: None, mem: 64 << 20 })), (2, None)]);
        // 1 s later the job used 1 s more CPU: on 4 CPUs that is 25 % of the machine.
        let r = s.sample(&[(1, Some((11_000_000, 80 << 20)))], t0 + Duration::from_secs(1));
        let u = r[0].1.clone().unwrap();
        assert!((u.cpu_pct.unwrap() - 25.0).abs() < 0.01, "{:?}", u.cpu_pct);
        assert_eq!(u.mem, 80 << 20);
    }

    #[test]
    fn a_pane_that_left_the_screen_starts_over() {
        let t0 = Instant::now();
        let mut s = Sampler::new(1);
        s.sample(&[(1, Some((0, 0)))], t0);
        s.sample(&[(2, Some((0, 0)))], t0 + Duration::from_secs(3));
        // Pane 1 is back after a while: no average over the time it was hidden.
        let r = s.sample(&[(1, Some((90_000_000, 0)))], t0 + Duration::from_secs(60));
        assert_eq!(r[0].1.clone().unwrap().cpu_pct, None);
    }

    #[test]
    fn formats() {
        assert_eq!(fmt_cpu(0.0), "0%");
        assert_eq!(fmt_cpu(0.42), "0.4%");
        assert_eq!(fmt_cpu(12.4), "12%");
        assert_eq!(fmt_mem(64 << 20), "64MB");
        assert_eq!(fmt_mem(1288 << 20), "1.3GB");
    }

    #[test]
    fn a_process_names_its_parent() {
        let mut child = std::process::Command::new("ping.exe").args(["-n", "5", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        let job = Job::new(false).unwrap();
        let l = job.look_at(child.id()).unwrap();
        assert_eq!((l.member.parent, l.in_job), (std::process::id(), false));
        assert_eq!(Some(l.member.started), started_at(child.id()));
        let _ = child.kill();
        let _ = child.wait();
        assert!(job.look_at(child.id()).is_none());
    }

    #[test]
    fn running_lists_this_process_as_the_table_does() {
        let pids = running();
        assert!(pids.contains(&std::process::id()));
        let table = process_table();
        // All but a few that started or ended in between.
        assert!(pids.iter().filter(|p| !table.contains_key(p)).count() < 20, "{} of {}", pids.len(), table.len());
    }

    #[test]
    fn own_private_memory_reads() {
        let mine = private_ws(std::process::id()).expect("own process");
        assert!(mine > 0);
        assert_eq!(private_ws(0xFFFF_FFF0), None);
    }
}
