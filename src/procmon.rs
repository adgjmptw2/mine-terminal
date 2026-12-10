//! Per-pane CPU and memory.
//!
//! Each pane's shell starts inside its own job object, so whatever it starts lands in the job too (a program may
//! still ask to break away). The job keeps the total CPU time of all its processes, including ones that already
//! ended (a build's compiler runs), and lists the ones still running; memory is the sum of their private working
//! sets (Task Manager's "Memory" column). A sample is a few small calls per pane, no system-wide process list.
//!
//! The sampler thread runs only while the window is focused and not minimized and some pane is visible; otherwise
//! it sleeps on a condition variable (no wakeups at all, e.g. while a game has the screen).

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};

/// A job object a pane's shell runs in. Closing it (when the pane and the sampler let go) leaves the processes
/// running, as before.
pub struct Job(HANDLE);

// The handle is only used with thread-safe kernel calls.
unsafe impl Send for Job {}
unsafe impl Sync for Job {}

impl Drop for Job {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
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
            let job = Job(h);
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags =
                JOB_OBJECT_LIMIT_BREAKAWAY_OK | if kill_on_close { JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE } else { 0 };
            let ok = SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            (ok != 0).then(|| Arc::new(job))
        }
    }

    pub fn raw(&self) -> HANDLE {
        self.0
    }

    /// User + kernel time of every process that ever ran in the job, 100 ns units.
    pub fn cpu_time(&self) -> Option<i64> {
        use windows_sys::Win32::System::JobObjects::{
            JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JobObjectBasicAccountingInformation, QueryInformationJobObject,
        };
        unsafe {
            let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = std::mem::zeroed();
            let ok = QueryInformationJobObject(
                self.0,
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
        const MAX: usize = 512;
        // JOBOBJECT_BASIC_PROCESS_ID_LIST: two u32 counts, then the ids as usize.
        let mut buf = vec![0usize; 1 + MAX];
        let ok = unsafe {
            QueryInformationJobObject(
                self.0,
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

    /// CPU time so far and memory now.
    pub fn usage(&self) -> Option<(i64, u64)> {
        let cpu = self.cpu_time()?;
        let mem = self.pids().into_iter().filter_map(private_ws).sum();
        Some((cpu, mem))
    }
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
    loop {
        // Sleep (no timer at all) until there is something to watch.
        let (readings, generation) = {
            let mut g = m.lock().unwrap();
            while !g.quit && !(g.active && !g.roots.is_empty()) {
                g = cv.wait(g).unwrap();
            }
            if g.quit {
                return;
            }
            if g.paused {
                sampler.reset();
                g.paused = false;
            }
            // Read under the lock: a closed pane's job is never read after the app let go of it, and no job
            // handle outlives this block in this thread.
            let readings: Vec<(u32, Option<(i64, u64)>)> =
                g.roots.iter().map(|(pane, job)| (*pane, job.usage())).collect();
            (readings, g.generation)
        };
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
    fn own_private_memory_reads() {
        let mine = private_ws(std::process::id()).expect("own process");
        assert!(mine > 0);
        assert_eq!(private_ws(0xFFFF_FFF0), None);
    }
}
