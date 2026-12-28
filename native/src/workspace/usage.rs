//! Usage readings in the background (mine's src/app.rs usage and resets threads, ui/app.js showUsage, statusbar.js
//! resets): Headroom's numbers for every account (and OpenCode Go's) once a minute, GPT resets per Codex account
//! through Codex's own app server every 15 minutes (and when a Codex usage card opens, at most once a minute),
//! nothing while the window is minimized. Using a GPT reset asks first; Claude's reset is its own /limit-reset,
//! typed into a new Claude tab once it shows its input.
//!
//! Test runs read nothing unless their runner set fakes: NOOK_SMOKE_USAGE (a usage list), NOOK_SMOKE_RESETS=1
//! with NOOK_CODEX_APP_SERVER (a fake app server); Headroom and the real Codex never run in a test. Measuring runs
//! (NOOK_NO_READERS) read nothing.

use super::*;
use crate::agent_state::{Seen, classify};
use crate::resets_model::{self, merge_usage, put_reads};
use nook::accounts::{Account, Vendor};
use serde_json::{Value, json};
use std::sync::Mutex;
use std::sync::atomic::AtomicIsize;
use std::time::{Duration, Instant};

/// How long a reset attempt that got no answer is retried under its own key.
const RETRY_SAME_KEY: Duration = Duration::from_secs(10 * 60);

/// What the reader threads send.
pub(super) enum Reading {
    /// Headroom's and OpenCode's numbers; which of the two answered this time.
    Usage { list: Value, headroom: bool, opencode: bool },
    /// Reads of Codex accounts (each replaces that account's last one).
    Resets(Value),
    /// What using a GPT reset came to: {name, outcome} or {name, error}.
    ResetUsed(Value),
}

/// The readers' side: the account list they read for, the line back.
pub(super) struct Readers {
    pub accounts: Arc<Mutex<Vec<Account>>>,
    pub tx: futures::channel::mpsc::UnboundedSender<Reading>,
    /// Asks the resets thread for a read now (None when it does not run).
    /// A read now: `true` after a reset was used (past the once-a-minute limit), `false` a card opened.
    pub wake: Option<std::sync::mpsc::Sender<bool>>,
    /// Whether OpenCode Go's usage can be asked (mine's NOOK.opencodeKey; the key itself stays in the thread).
    pub opencode_key: bool,
}

fn shown(hwnd: &AtomicIsize) -> bool {
    !nook::instance::is_minimized(hwnd.load(Ordering::Relaxed))
}

/// A test run's fake Codex app server: asked for (NOOK_SMOKE_RESETS=1) and named (NOOK_CODEX_APP_SERVER exactly
/// `node <path>\fake-codex-app-server.mjs`, nothing cmd.exe would run besides it).
fn fake_app_server() -> bool {
    let named = nook::paths::env("NOOK_CODEX_APP_SERVER").is_some_and(|c| {
        let c = c.to_string_lossy();
        // Two words: node and the fixture file itself (no option for node, nothing else for cmd.exe).
        let words: Vec<&str> = c.split_whitespace().collect();
        let plain = !c.contains(['&', '|', '<', '>', '^', '%', '"', '(', ')', '\n', '\r']);
        plain
            && words.len() == 2
            && words[0] == "node"
            && words[1].ends_with("\\fake-codex-app-server.mjs")
            && !words[1].starts_with('-')
            && std::path::Path::new(words[1]).is_file()
    });
    nook::paths::env("NOOK_SMOKE_RESETS").is_some_and(|v| v == "1") && named
}

/// Reads and resets in the order they began: a read started before another (or before a reset was used) never
/// replaces it, whenever it arrives.
static READ_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// One account's read as the page gets it (nook::resets::to_json), with its folder and order.
fn read_json(a: &Account, r: Result<&nook::resets::Read, &str>, seq: u64) -> Value {
    let mut v = nook::resets::to_json(a, r, nook::resets::now_s());
    v["dir"] = Value::from(a.dir.to_string_lossy().into_owned());
    v["seq"] = Value::from(seq);
    v
}

/// Whether Codex's app server may be started: for real (the user's own choice); in a test run only the fake one.
fn app_server_allowed() -> bool {
    crate::smoke::name().is_none() || fake_app_server()
}

/// Headroom's numbers for every account, and OpenCode Go's when its key is there: soon after start, then once a
/// minute while the window is not minimized. Nothing at all without either.
fn start_usage_thread(tx: futures::channel::mpsc::UnboundedSender<Reading>, list: Arc<Mutex<Vec<Account>>>, hwnd: Arc<AtomicIsize>, key: Option<String>) {
    let exe = nook::usage::headroom_exe();
    if exe.is_none() && key.is_none() {
        return;
    }
    let _ = std::thread::Builder::new().name("usage".into()).spawn(move || {
        std::thread::sleep(Duration::from_secs(3));
        loop {
            if shown(&hwnd) {
                let status = exe.as_ref().and_then(nook::usage::run_status);
                // Headroom answered (an empty list too: the old numbers go), or OpenCode did; each source's numbers
                // are replaced only by its own answer.
                let headroom = status.is_some();
                let mut answered = headroom;
                let mut v = match status {
                    Some(status) => {
                        let accts = list.lock().unwrap().clone();
                        nook::usage::for_accounts(&accts, &status, &nook::usage::active_logins())
                    }
                    None => json!([]),
                };
                // (Minimized meanwhile: no request more.)
                let mut opencode = false;
                if !crate::COMPANY
                    && let (Some(k), Some(arr), true) = (key.as_deref(), v.as_array_mut(), shown(&hwnd))
                    && let Some(e) = nook::usage::opencode_usage(k)
                {
                    arr.push(e);
                    (answered, opencode) = (true, true);
                }
                if answered && tx.unbounded_send(Reading::Usage { list: v, headroom, opencode }).is_err() {
                    return;
                }
            }
            std::thread::sleep(Duration::from_secs(60));
        }
    });
}

/// Every Codex account's resets: soon after start, every 15 minutes, and when asked (a Codex usage card), at most
/// once a minute; nothing while minimized (then it looks again each minute). Returns the wake-up line.
fn start_resets_thread(tx: futures::channel::mpsc::UnboundedSender<Reading>, list: Arc<Mutex<Vec<Account>>>, hwnd: Arc<AtomicIsize>) -> std::sync::mpsc::Sender<bool> {
    use std::sync::mpsc::RecvTimeoutError;
    const EVERY: Duration = Duration::from_secs(15 * 60);
    const GAP: Duration = Duration::from_secs(60);
    let (wake, rx) = std::sync::mpsc::channel::<bool>();
    let _ = std::thread::Builder::new().name("resets".into()).spawn(move || {
        std::thread::sleep(Duration::from_secs(5));
        let mut last: Option<Instant> = None;
        // A round cut short by minimizing: the rest is read once the window is back.
        let mut unfinished = true;
        // When each account (by folder) was read last: never twice within a minute, the least recent first.
        let mut read_at: std::collections::HashMap<std::path::PathBuf, Instant> = Default::default();
        // A reset was just used: every account is read now, however recently.
        let mut forced = false;
        loop {
            if shown(&hwnd) {
                let mut codex: Vec<Account> = list.lock().unwrap().iter().filter(|a| a.vendor == Vendor::Codex).cloned().collect();
                codex.sort_by_key(|a| read_at.get(&a.dir).copied());
                let mut out = Vec::new();
                unfinished = false;
                for a in &codex {
                    // Each read starts a Codex process: none while minimized.
                    if !shown(&hwnd) {
                        unfinished = true;
                        break;
                    }
                    if !forced && read_at.get(&a.dir).is_some_and(|t| t.elapsed() < GAP) {
                        continue;
                    }
                    let seq = READ_SEQ.fetch_add(1, Ordering::Relaxed);
                    let r = nook::resets::read(a);
                    read_at.insert(a.dir.clone(), Instant::now());
                    out.push(read_json(a, r.as_ref().map_err(String::as_str), seq));
                }
                if !unfinished {
                    last = Some(Instant::now());
                    forced = false;
                }
                if (!out.is_empty() || !unfinished) && tx.unbounded_send(Reading::Resets(Value::Array(out))).is_err() {
                    return;
                }
            }
            // Until the next regular read; an ask in between counts once the last read is a minute old. Minimized
            // (or never read yet): a look each minute, never a busy wait.
            loop {
                let due = if unfinished { Duration::ZERO } else { last.map_or(GAP, |t| EVERY.saturating_sub(t.elapsed())) };
                let due = if shown(&hwnd) { due } else { due.max(GAP) };
                match rx.recv_timeout(due) {
                    Ok(true) => {
                        forced = true;
                        break;
                    }
                    Ok(false) if last.is_some_and(|t| t.elapsed() < GAP) => continue,
                    Ok(false) | Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        }
    });
    wake
}

impl Workspace {
    /// The readers for a new workspace; their readings come back to `on_reading`.
    pub(super) fn start_readers(window: &Window, accounts: &[Account], cx: &mut Context<Self>) -> Readers {
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<Reading>();
        cx.spawn(async move |ws: WeakEntity<Workspace>, cx: &mut AsyncApp| {
            while let Some(r) = rx.next().await {
                if ws.update(cx, |ws, cx| ws.on_reading(r, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        let hwnd = Arc::new(AtomicIsize::new(crate::hwnd_of(window).map_or(0, |h| h as isize)));
        let list = Arc::new(Mutex::new(accounts.to_vec()));
        // NOOK_NO_READERS: measuring runs (scripts/measure.ps1) read nothing at all.
        let off = nook::paths::env("NOOK_NO_READERS").is_some();
        let smoke = crate::smoke::name().is_some();
        let real = !smoke && !off;
        // (In a test run the key is not even looked for: it may sit in the user's OpenCode login file.)
        let key = if real && !crate::COMPANY { nook::usage::opencode_key() } else { None };
        let opencode_key = key.is_some();
        if real {
            start_usage_thread(tx.clone(), Arc::clone(&list), Arc::clone(&hwnd), key);
        }
        let resets = real || (smoke && !off && fake_app_server());
        let wake = resets.then(|| start_resets_thread(tx.clone(), Arc::clone(&list), Arc::clone(&hwnd)));
        Readers { accounts: list, tx, wake, opencode_key }
    }

    /// The readers' account list follows the workspace's (Headroom's file read again).
    /// The readers' list follows the workspace's, and the numbers shown follow it too (an account whose folder
    /// changed shows nothing read from the old folder).
    pub(super) fn share_accounts(&mut self, cx: &mut Context<Self>) {
        let changed = {
            let mut list = self.readers.accounts.lock().unwrap();
            let changed = *list != self.accounts;
            if changed {
                *list = self.accounts.clone();
            }
            changed
        };
        if changed {
            self.show_usage(cx);
        }
    }

    /// The reads that belong to the accounts as listed now (a read of a folder an account no longer uses is not its).
    fn current_reads(&self) -> Vec<Value> {
        self.resets
            .iter()
            .filter(|r| {
                let name = r.get("name").and_then(Value::as_str);
                let dir = r.get("dir").and_then(Value::as_str);
                self.accounts.iter().any(|a| a.vendor == Vendor::Codex && Some(a.name.as_str()) == name && dir.is_none_or(|d| std::path::Path::new(d) == a.dir))
            })
            .cloned()
            .collect()
    }

    fn on_reading(&mut self, r: Reading, cx: &mut Context<Self>) {
        match r {
            Reading::Usage { list, headroom, opencode } => {
                // A source that did not answer this time keeps its last numbers.
                let is_oc = |e: &Value| e.get("vendor").and_then(Value::as_str) == Some("opencode");
                let new = list.as_array().cloned().unwrap_or_default();
                let mut kept: Vec<Value> = self.headroom_usage.iter().filter(|e| if is_oc(e) { !opencode } else { !headroom }).cloned().collect();
                kept.extend(new.into_iter().filter(|e| if is_oc(e) { opencode } else { headroom }));
                self.headroom_usage = kept;
                self.show_usage(cx);
            }
            Reading::Resets(v) => {
                // Counts show apart from the numbers (card, menu, status bar): a new count redraws by itself.
                if put_reads(&mut self.resets, v.as_array().map_or(&[][..], Vec::as_slice)) {
                    cx.notify();
                }
                self.show_usage(cx);
            }
            Reading::ResetUsed(m) => {
                self.resetting = None;
                // An answer came: that attempt is over (a new one gets a new key).
                if m.get("outcome").is_some()
                    && let Some(d) = m.get("dir").and_then(Value::as_str)
                {
                    self.reset_keys.remove(std::path::Path::new(d));
                }
                let warn = m.get("error").is_some() || m.get("outcome").and_then(Value::as_str) == Some("noCredit");
                let kind = if warn { overlays::ToastKind::Warn } else { overlays::ToastKind::Plain };
                self.notice_as(resets_model::outcome_text(&m), kind, cx);
                cx.notify();
            }
        }
    }

    /// Headroom's list with the fresher Codex reads (mine's showUsage); redrawn only when it changed.
    pub(super) fn show_usage(&mut self, cx: &mut Context<Self>) {
        let now = resets_model::now_s();
        let reads = self.current_reads();
        let merged = merge_usage(&self.headroom_usage, &reads, now * 1000);
        if merged != self.usage {
            self.usage = merged;
            cx.notify();
        }
        // A Codex window whose reset time comes before the next read reads 0 then: merged again at that time.
        let next = reads
            .iter()
            .filter_map(|r| r.get("windows").and_then(Value::as_object))
            .flat_map(|w| w.values())
            .filter_map(|w| w.get("resets_at").and_then(Value::as_f64))
            .map(|s| s as i64)
            .filter(|s| *s > now)
            .min();
        if next == self.usage_due {
            return;
        }
        self.usage_due = next;
        self.usage_timer = next.map(|at| {
            cx.spawn(async move |ws: WeakEntity<Workspace>, cx: &mut AsyncApp| {
                cx.background_executor().timer(Duration::from_secs((at - now).max(0) as u64 + 1)).await;
                let _ = ws.update(cx, |ws, cx| {
                    ws.usage_due = None;
                    ws.show_usage(cx);
                });
            })
        });
    }

    /// The last read of Codex account `name`.
    pub(super) fn reset_of(&self, name: &str) -> Option<&Value> {
        let dir = self.accounts.iter().find(|a| a.vendor == Vendor::Codex && a.name == name).map(|a| a.dir.as_path())?;
        self.resets.iter().find(|r| {
            r.get("vendor").and_then(Value::as_str) == Some("codex")
                && r.get("name").and_then(Value::as_str) == Some(name)
                && r.get("dir").and_then(Value::as_str).is_none_or(|d| std::path::Path::new(d) == dir)
        })
    }

    /// A read now (a Codex usage card opened; the thread keeps it to one a minute).
    pub(super) fn resets_waker(&self) -> Option<std::sync::mpsc::Sender<bool>> {
        self.readers.wake.clone()
    }

    /// The account menu's reset row for `vendor`'s account `name` (mine's resetItem).
    pub(super) fn reset_row(&self, vendor: Vendor, name: &str) -> overlays::MenuItem {
        if vendor == Vendor::Claude {
            return overlays::MenuItem::ClaudeReset("한도 초기화 · 새 탭에서 /limit-reset".into(), name.to_string());
        }
        let r = self.reset_of(name);
        if self.resetting.is_some() {
            return overlays::MenuItem::UseReset("초기화권 쓰는 중…".into(), name.to_string(), false);
        }
        if r.and_then(|r| r.get("count")).and_then(Value::as_f64) == Some(0.) {
            return overlays::MenuItem::UseReset("초기화권 없음".into(), name.to_string(), false);
        }
        let text = resets_model::credit_text(r, resets_model::local_offset());
        let rest = if text.is_empty() { String::new() } else { format!(" · {}", text.replacen("초기화권 ", "", 1)) };
        overlays::MenuItem::UseReset(format!("초기화권 쓰기{rest}"), name.to_string(), true)
    }

    /// Asks, then uses one of Codex account `name`'s GPT resets (mine's useGptReset).
    pub(super) fn ask_use_reset(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        // The menu was drawn earlier: one running, or none left by now (a read came meanwhile), asks nothing.
        if crate::COMPANY || self.resetting.is_some() {
            return;
        }
        if self.reset_of(name).and_then(|r| r.get("count")).and_then(Value::as_f64) == Some(0.) {
            self.on_reading(Reading::ResetUsed(json!({"name": name, "outcome": "noCredit"})), cx);
            return;
        }
        let r = self.reset_of(name);
        // Always which account (기본 too): a reset used on another account than meant is gone for good.
        let who = format!(" ({})", accounts::display_name(name));
        let lines: Vec<String> = [r.and_then(|r| r.get("title")).and_then(Value::as_str).map(str::to_string), Some(resets_model::credit_text(r, resets_model::local_offset()))]
            .into_iter()
            .flatten()
            .filter(|s| !s.is_empty())
            .collect();
        let detail = (!lines.is_empty()).then(|| lines.join("\n"));
        // The account as asked about: its folder too (the list may change while the question is open).
        let Some(dir) = self.accounts.iter().find(|a| a.vendor == Vendor::Codex && a.name == name).map(|a| a.dir.clone()) else {
            self.on_reading(Reading::ResetUsed(json!({"name": name, "error": "그 Codex 계정이 없습니다"})), cx);
            return;
        };
        self.open_modal(overlays::Modal::Confirm { text: format!("GPT 한도를 초기화할까요?{who}"), detail, ok: "초기화", also: None, then: overlays::Then::UseReset(name.to_string(), dir) }, window, cx);
    }

    /// Uses one of `name`'s GPT resets in the background; the result comes back as a notice, the new count and
    /// numbers as a read (mine's use_reset). One at a time.
    pub(super) fn use_reset(&mut self, name: String, dir: std::path::PathBuf, cx: &mut Context<Self>) {
        if crate::COMPANY || self.resetting.is_some() {
            return;
        }
        self.reload_accounts(cx);
        // Still the account the question was about (same name, same folder), or nothing is used.
        let Some(account) = self.accounts.iter().find(|a| a.vendor == Vendor::Codex && a.name == name && a.dir == dir).cloned() else {
            self.on_reading(Reading::ResetUsed(json!({"name": name, "error": "그 Codex 계정이 없습니다"})), cx);
            return;
        };
        // A test run never uses a real reset: only its fake app server.
        if !app_server_allowed() {
            crate::log("reset refused: a test run without a fake app server");
            return;
        }
        self.resetting = Some(name);
        // The same key as an earlier attempt on this folder that got no answer a short while ago (the backend counts
        // it once); later, a new attempt (that one is settled by now, its result seen in the counts).
        let key = match self.reset_keys.get(&account.dir) {
            Some((k, at)) if at.elapsed() < RETRY_SAME_KEY => k.clone(),
            _ => {
                let k = nook::resets::new_key();
                self.reset_keys.insert(account.dir.clone(), (k.clone(), Instant::now()));
                k
            }
        };
        cx.notify();
        let (tx, wake) = (self.readers.tx.clone(), self.readers.wake.clone());
        std::thread::spawn(move || {
            let dir = account.dir.display().to_string();
            let msg = match nook::resets::consume_with(&account, &key) {
                Ok((outcome, after)) => {
                    crate::log(&format!("reset used for codex {}: {outcome}", account.name));
                    // Ordered after every read begun before the reset finished.
                    let seq = READ_SEQ.fetch_add(1, Ordering::Relaxed);
                    match &after {
                        Some(r) => {
                            let _ = tx.unbounded_send(Reading::Resets(json!([read_json(&account, Ok(r), seq)])));
                        }
                        // Used, but the numbers did not come: a read now (not in 15 minutes).
                        None => {
                            if let Some(w) = &wake {
                                let _ = w.send(true);
                            }
                        }
                    }
                    json!({"name": account.name, "dir": dir, "outcome": outcome})
                }
                Err(e) => {
                    // Maybe used, maybe not: the counts read again now; a retry keeps the key.
                    if let Some(w) = &wake {
                        let _ = w.send(true);
                    }
                    json!({"name": account.name, "dir": dir, "error": e})
                }
            };
            let _ = tx.unbounded_send(Reading::ResetUsed(msg));
        });
    }

    /// Claude keeps its resets to itself (no count anywhere mine may read): a new Claude tab with the account new
    /// tabs use, and once it shows its input, `/limit-reset` typed there. A question on screen (trusting the folder)
    /// is left to the user; if they type first, the tab ends or nothing is ready within a minute, nothing is typed.
    pub(super) fn claude_limit_reset(&mut self, account: &str, window: &mut Window, cx: &mut Context<Self>) {
        if crate::COMPANY {
            return;
        }
        // That account's own tab (the menu's: a chip's account, not only the one picked for new tabs); one taken off
        // the list since: nothing (never another account's reset).
        self.reload_accounts(cx);
        if !self.accounts.iter().any(|a| a.vendor == Vendor::Claude && a.name == account) {
            self.notice(format!("{} 계정이 목록에 없어요", accounts::display_name(account)), cx);
            return;
        }
        self.launch_account = Some((Vendor::Claude, account.to_string()));
        let id = self.new_tab_kind(Kind::Claude, window, cx);
        self.launch_account = None;
        let Some(id) = id else { return };
        let until = Instant::now() + Duration::from_secs(60);
        // Anything the user types into the tab (Enter too) stops it.
        let typed = move |ws: &Workspace| ws.panes.get(&id).and_then(|p| p.agent.as_ref()).map(AgentState::inputs);
        let start = typed(self);
        cx.spawn_in(window, async move |ws: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
            let timer = |ms: u64, cx: &AsyncWindowContext| cx.background_executor().timer(Duration::from_millis(ms));
            // None: stop (gone, ended, typed into); Some(ready).
            let look = |cx: &mut AsyncWindowContext| {
                ws.update(cx, |ws, _| {
                    let p = ws.panes.get(&id)?;
                    if p.ended.is_some() || typed(ws) != start {
                        return None;
                    }
                    let e = ws.engine(id)?;
                    Some(classify(Kind::Claude, &e.tail_lines(16)) == Some(Seen::Ready))
                })
                .ok()
                .flatten()
            };
            // Still there, not ended, not typed into, no syllable being composed, not leaving for another account, no
            // question on screen now, and nothing but these keys sent to it since `writes`: checked before every key.
            let fine = |cx: &mut AsyncWindowContext, writes: u64| {
                ws.update(cx, |ws, cx| {
                    ws.panes.get(&id).is_some_and(|p| {
                        p.ended.is_none()
                            && !p.view.read(cx).is_composing()
                            && p.engine.writes.load(Ordering::SeqCst) == writes
                            && classify(Kind::Claude, &p.engine.tail_lines(16)) != Some(Seen::Waiting)
                    }) && typed(ws) == start
                        && !ws.switch_moving(id)
                })
                .unwrap_or(false)
            };
            let writes_now = |cx: &mut AsyncWindowContext| ws.update(cx, |ws, _| ws.engine(id).map(|e| e.writes.load(Ordering::SeqCst))).ok().flatten();
            timer(500, cx).await;
            loop {
                let seen = look(cx);
                if Instant::now() >= until {
                    return;
                }
                match seen {
                    None => return,
                    Some(true) => break,
                    Some(false) => timer(300, cx).await,
                }
            }
            // Key by key, as typed: one chunk could read as a paste. The engine is looked up for each key, never kept
            // across a wait (a closing window must be able to drop it).
            let key = |cx: &mut AsyncWindowContext, bytes: &[u8]| {
                let _ = ws.update(cx, |ws, _| ws.engine(id).map(|e| e.write(bytes)));
            };
            let Some(mut writes) = writes_now(cx) else { return };
            for ch in "/limit-reset".chars() {
                if !fine(cx, writes) {
                    return;
                }
                key(cx, ch.to_string().as_bytes());
                writes += 1;
                timer(15, cx).await;
            }
            timer(300, cx).await;
            if fine(cx, writes) {
                key(cx, b"\r");
            }
        })
        .detach();
    }

    /// The last read of Codex account `name` and its usage entry. For smokes.
    pub fn resets_state(&self, name: &str) -> (Option<Value>, Option<Value>) {
        let usage = self.usage.iter().find(|u| u.get("vendor").and_then(Value::as_str) == Some("codex") && u.get("name").and_then(Value::as_str) == Some(name)).cloned();
        (self.reset_of(name).cloned(), usage)
    }

    /// A GPT reset is being used. For smokes.
    pub fn resetting(&self) -> bool {
        self.resetting.is_some()
    }
}
