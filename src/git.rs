//! The current branch of a folder, read from `.git/HEAD` without running git.
//!
//! Walks up from the folder to the first `.git`, which is either the repository folder or a file holding
//! `gitdir: <path>` (worktrees, submodules). `HEAD` names `ref: refs/heads/<branch>`, or a commit when detached
//! (shown as its first 7 characters). During a rebase, HEAD is detached and the branch being rebased is shown.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// The git folder for `dir` (searching its parents), if any. One look per level.
pub fn git_dir(dir: &Path) -> Option<PathBuf> {
    let mut cur = Some(dir);
    while let Some(d) = cur {
        let dot = d.join(".git");
        match std::fs::metadata(&dot) {
            Ok(m) if m.is_dir() => return Some(dot),
            Ok(m) if m.is_file() => {
                let text = read_small(&dot)?;
                let rest = text.trim().strip_prefix("gitdir:")?.trim();
                let p = PathBuf::from(rest);
                let p = if p.is_relative() { d.join(p) } else { p };
                return p.is_dir().then_some(p);
            }
            _ => {}
        }
        cur = d.parent();
    }
    None
}

/// The branch name, a short commit for a detached HEAD, or None outside a repository.
pub fn branch(dir: &Path) -> Option<String> {
    branch_in(&git_dir(dir)?)
}

/// The branch of the repository whose git folder is `gd`; None when its HEAD cannot be read.
pub fn branch_in(gd: &Path) -> Option<String> {
    let head = read_small(&gd.join("HEAD"))?;
    let head = head.trim();
    if let Some(r) = head.strip_prefix("ref:") {
        let r = r.trim();
        return Some(r.strip_prefix("refs/heads/").unwrap_or(r).to_string());
    }
    // Detached: a rebase in progress still knows which branch it is working on.
    for f in ["rebase-merge/head-name", "rebase-apply/head-name"] {
        if let Some(name) = read_small(&gd.join(f)) {
            let name = name.trim();
            return Some(name.strip_prefix("refs/heads/").unwrap_or(name).to_string());
        }
    }
    let hex: String = head.chars().take_while(|c| c.is_ascii_hexdigit()).take(7).collect();
    (hex.len() == 7).then_some(hex)
}

/// Files here are tiny; anything larger than 1 KB is not a HEAD file. One open.
fn read_small(p: &Path) -> Option<String> {
    use std::io::Read;
    let mut text = String::new();
    std::fs::File::open(p).ok()?.take(1025).read_to_string(&mut text).ok()?;
    (text.len() <= 1024).then_some(text)
}

/// How often branches are read again while nook is in front.
pub const INTERVAL: Duration = Duration::from_secs(3);

/// Reads each pane folder's branch again every few seconds while nook is in front (a `git switch` typed in a pane
/// or done by an agent shows without leaving the window), on its own thread so a folder on a slow or vanished
/// drive never holds up the window. No timer at all while inactive or without panes; becoming active reads at once.
pub struct Watcher {
    shared: Arc<(Mutex<Watched>, Condvar)>,
}

#[derive(Default)]
struct Watched {
    active: bool,
    quit: bool,
    /// Each pane's starting folder and the branch last shown for it.
    panes: HashMap<u32, (PathBuf, Option<String>)>,
    /// Bumped when `active` turns on, so a wait ends early.
    generation: u64,
    /// The last round's length, for the stats message.
    last_round: Duration,
}

impl Watcher {
    /// `send` gets the panes whose branch changed; false stops the thread (the event loop is gone).
    pub fn start<F>(send: F) -> Watcher
    where
        F: Fn(Vec<(u32, Option<String>)>) -> bool + Send + 'static,
    {
        let shared: Arc<(Mutex<Watched>, Condvar)> = Arc::default();
        let s = Arc::clone(&shared);
        let _ = std::thread::Builder::new().name("branches".into()).spawn(move || watch(&s, send));
        Watcher { shared }
    }

    fn update(&self, f: impl FnOnce(&mut Watched)) {
        let (m, cv) = &*self.shared;
        f(&mut m.lock().unwrap());
        cv.notify_all();
    }

    /// A new pane in `dir`, whose branch was just shown as `branch`.
    pub fn add(&self, id: u32, dir: PathBuf, branch: Option<String>) {
        self.update(|w| {
            w.panes.insert(id, (dir, branch));
        });
    }

    pub fn remove(&self, id: u32) {
        self.update(|w| {
            w.panes.remove(&id);
        });
    }

    /// Focused and not minimized. Turning on reads every folder right away.
    pub fn set_active(&self, active: bool) {
        let (m, _) = &*self.shared;
        if m.lock().unwrap().active == active {
            return;
        }
        self.update(|w| {
            w.active = active;
            w.generation += 1;
        });
    }

    /// How long the last round of reads took.
    pub fn last_round(&self) -> Duration {
        self.shared.0.lock().unwrap().last_round
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.update(|w| w.quit = true);
    }
}

fn watch<F>(shared: &(Mutex<Watched>, Condvar), send: F)
where
    F: Fn(Vec<(u32, Option<String>)>) -> bool,
{
    let (m, cv) = shared;
    let mut found: HashMap<PathBuf, PathBuf> = HashMap::new();
    loop {
        // Sleep (no timer) until active with something to read.
        let (dirs, generation) = {
            let mut g = m.lock().unwrap();
            while !g.quit && !(g.active && !g.panes.is_empty()) {
                g = cv.wait(g).unwrap();
            }
            if g.quit {
                return;
            }
            let mut dirs: Vec<PathBuf> = g.panes.values().map(|(d, _)| d.clone()).collect();
            dirs.sort_unstable();
            dirs.dedup();
            (dirs, g.generation)
        };
        // Outside the lock: a slow drive delays only this thread. Panes sharing a folder read it once; a folder's
        // git folder is found once and then only its HEAD is read (found again when that fails: moved, deleted).
        let t0 = Instant::now();
        let now: HashMap<PathBuf, Option<String>> = dirs
            .into_iter()
            .map(|d| {
                let cached = found.get(&d).and_then(|gd| branch_in(gd));
                let b = cached.or_else(|| {
                    found.remove(&d);
                    let gd = git_dir(&d)?;
                    let b = branch_in(&gd);
                    found.insert(d.clone(), gd);
                    b
                });
                (d, b)
            })
            .collect();
        found.retain(|d, _| now.contains_key(d));
        let took = t0.elapsed();
        let changed: Vec<(u32, Option<String>)> = {
            let mut g = m.lock().unwrap();
            g.last_round = took;
            let mut out = Vec::new();
            for (id, (dir, last)) in g.panes.iter_mut() {
                if let Some(b) = now.get(dir)
                    && b != last
                {
                    last.clone_from(b);
                    out.push((*id, b.clone()));
                }
            }
            out
        };
        if !changed.is_empty() && !send(changed) {
            return;
        }
        let until = Instant::now() + INTERVAL;
        let mut g = m.lock().unwrap();
        loop {
            if g.quit {
                return;
            }
            // Inactive: back to the top, which waits without a timer. Turned on again: read now.
            if !g.active || g.generation != generation {
                break;
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            g = cv.wait_timeout(g, left).unwrap().0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tmp(PathBuf);
    impl Tmp {
        fn new(tag: &str) -> Tmp {
            let p = std::env::temp_dir().join(format!("nook-git-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Tmp(p)
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn branch_from_a_nested_folder() {
        let t = Tmp::new("a");
        std::fs::create_dir_all(t.0.join(".git")).unwrap();
        std::fs::create_dir_all(t.0.join("src/deep")).unwrap();
        std::fs::write(t.0.join(".git/HEAD"), "ref: refs/heads/feature/x\n").unwrap();
        assert_eq!(branch(&t.0.join("src/deep")).as_deref(), Some("feature/x"));
    }

    #[test]
    fn worktree_gitdir_file_is_followed() {
        let t = Tmp::new("b");
        let real = t.0.join("main/.git/worktrees/wt");
        std::fs::create_dir_all(&real).unwrap();
        std::fs::write(real.join("HEAD"), "ref: refs/heads/wt-branch\n").unwrap();
        std::fs::create_dir_all(t.0.join("wt")).unwrap();
        std::fs::write(t.0.join("wt/.git"), "gitdir: ../main/.git/worktrees/wt\n").unwrap();
        assert_eq!(branch(&t.0.join("wt")).as_deref(), Some("wt-branch"));
    }

    #[test]
    fn detached_and_rebasing() {
        let t = Tmp::new("c");
        std::fs::create_dir_all(t.0.join(".git")).unwrap();
        std::fs::write(t.0.join(".git/HEAD"), "0123456789abcdef0123456789abcdef01234567\n").unwrap();
        assert_eq!(branch(&t.0).as_deref(), Some("0123456"));
        std::fs::create_dir_all(t.0.join(".git/rebase-merge")).unwrap();
        std::fs::write(t.0.join(".git/rebase-merge/head-name"), "refs/heads/topic\n").unwrap();
        assert_eq!(branch(&t.0).as_deref(), Some("topic"));
    }

    #[test]
    fn watcher_reads_again_only_while_active() {
        use std::sync::mpsc;
        let t = Tmp::new("w");
        std::fs::create_dir_all(t.0.join(".git")).unwrap();
        std::fs::write(t.0.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        let (tx, rx) = mpsc::channel();
        let w = Watcher::start(move |list| tx.send(list).is_ok());
        w.add(1, t.0.clone(), Some("main".into()));
        w.add(2, t.0.clone(), Some("main".into()));
        std::fs::write(t.0.join(".git/HEAD"), "ref: refs/heads/topic\n").unwrap();
        // Inactive: nothing is read.
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
        // Turning on reads at once; both panes in the folder change.
        w.set_active(true);
        let mut got = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        got.sort();
        assert_eq!(got, vec![(1, Some("topic".into())), (2, Some("topic".into()))]);
        // Unchanged: no message on the next round.
        assert!(rx.recv_timeout(INTERVAL + Duration::from_millis(500)).is_err());
        // A change while active shows within one interval; a removed pane is not reported.
        w.remove(2);
        std::fs::write(t.0.join(".git/HEAD"), "ref: refs/heads/fix\n").unwrap();
        let got = rx.recv_timeout(INTERVAL + Duration::from_secs(1)).unwrap();
        assert_eq!(got, vec![(1, Some("fix".into()))]);
        assert!(w.last_round() < Duration::from_millis(200));
        // Inactive again: a change waits for the next activation.
        w.set_active(false);
        std::fs::write(t.0.join(".git/HEAD"), "ref: refs/heads/later\n").unwrap();
        assert!(rx.recv_timeout(INTERVAL + Duration::from_millis(500)).is_err());
        w.set_active(true);
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), vec![(1, Some("later".into()))]);
    }

    /// Cost of one round for 1, 5 and 20 panes (`cargo test --lib git::tests::round_cost -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn round_cost() {
        let t = Tmp::new("cost");
        for i in 0..20 {
            let d = t.0.join(format!("r{i}/src/deep"));
            std::fs::create_dir_all(&d).unwrap();
            std::fs::create_dir_all(t.0.join(format!("r{i}/.git"))).unwrap();
            std::fs::write(t.0.join(format!("r{i}/.git/HEAD")), "ref: refs/heads/main\n").unwrap();
        }
        for n in [1usize, 5, 20] {
            let dirs: Vec<PathBuf> = (0..n).map(|i| t.0.join(format!("r{i}/src/deep"))).collect();
            let gds: Vec<PathBuf> = dirs.iter().map(|d| git_dir(d).unwrap()).collect();
            let time = |f: &dyn Fn()| {
                let mut times: Vec<Duration> = (0..50)
                    .map(|_| {
                        let t0 = Instant::now();
                        f();
                        t0.elapsed()
                    })
                    .collect();
                times.sort();
                (times[25].as_micros(), times[49].as_micros())
            };
            let walk = time(&|| dirs.iter().for_each(|d| _ = std::hint::black_box(branch(d))));
            let cached = time(&|| gds.iter().for_each(|g| _ = std::hint::black_box(branch_in(g))));
            println!(
                "{n} folders: first round (3 levels up) median {} µs max {}; later rounds median {} µs max {}",
                walk.0, walk.1, cached.0, cached.1
            );
        }
    }

    #[test]
    fn no_repository_no_branch() {
        let t = Tmp::new("d");
        // The temp folder itself is not inside a repository on a normal machine; a folder with a bad .git file isn't.
        std::fs::write(t.0.join(".git"), "not a gitdir line").unwrap();
        assert_eq!(branch(&t.0), None);
    }
}
