//! GPT (Codex) usage-limit resets, through Codex's own app server (`codex app-server`, JSON lines on stdin/stdout):
//! `account/rateLimits/read` gives the resets an account holds (and fresh 5-hour/weekly numbers), and
//! `account/rateLimitResetCredit/consume` uses one. Codex signs in by itself (its folder via CODEX_HOME); nook
//! never reads its login files. Runs hidden, one short-lived process per call.
//!
//! `NOOK_CODEX_APP_SERVER` replaces the command (tests use a fake server).

use crate::accounts::Account;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// One call: start, sign-in check and the backend read take about a second; a slow network gets more.
const LIMIT: Duration = Duration::from_secs(20);

/// What a read gives for one account (sent to the page as is).
#[derive(Debug, Clone, PartialEq)]
pub struct Read {
    /// Resets the account holds; None when Codex did not say.
    pub count: Option<i64>,
    /// The earliest expiry among the available ones (Unix seconds), and its title from the backend.
    pub expires_at: Option<i64>,
    pub title: Option<String>,
    /// `{five_hour|weekly: {pct, resets_at}}`, resets_at in Unix seconds.
    pub windows: serde_json::Map<String, Value>,
}

/// The app server for `account` (CODEX_HOME set for a non-default folder, removed for the default one).
fn command(account: &Account) -> Result<Command, String> {
    use std::os::windows::process::CommandExt;
    let mut cmd = match crate::paths::env("NOOK_CODEX_APP_SERVER") {
        Some(line) => {
            let mut c = Command::new(crate::agents::comspec());
            c.raw_arg(format!("/d /s /c \"{}\"", line.to_string_lossy()));
            c
        }
        None => {
            let path = crate::agents::locate(crate::agents::Kind::Codex)?;
            let shown = path.to_string_lossy().into_owned();
            if crate::agents::is_batch(&shown) {
                let mut c = Command::new(crate::agents::comspec());
                c.raw_arg(format!("/d /s /c \"\"{shown}\" app-server\""));
                c
            } else {
                let mut c = Command::new(path);
                c.arg("app-server");
                c
            }
        }
    };
    cmd.env_clear()
        .envs(crate::accounts::launch_env(std::env::vars(), &[account]))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    Ok(cmd)
}

/// A running app server: requests out, responses back by id (notifications are skipped).
struct Server {
    child: Child,
    // Closing the job ends a batch shim's node and codex.exe along with it.
    _job: Option<std::sync::Arc<crate::procmon::Job>>,
    lines: mpsc::Receiver<Value>,
    next: i64,
    until: Instant,
}

impl Server {
    fn start(account: &Account) -> Result<Server, String> {
        let mut child = command(account)?.spawn().map_err(|e| format!("Codex를 시작하지 못했습니다: {e}"))?;
        let job = crate::procmon::Job::new(true);
        if let Some(j) = &job {
            use std::os::windows::io::AsRawHandle;
            unsafe {
                windows_sys::Win32::System::JobObjects::AssignProcessToJobObject(j.raw(), child.as_raw_handle() as _);
            }
        }
        let out = child.stdout.take().ok_or("no stdout")?;
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines() {
                let Ok(line) = line else { break };
                if let Ok(v) = serde_json::from_str::<Value>(&line)
                    && tx.send(v).is_err()
                {
                    break;
                }
            }
        });
        let mut s = Server { child, _job: job, lines, next: 0, until: Instant::now() + LIMIT };
        s.call("initialize", json!({"clientInfo": {"name": "mine", "version": env!("CARGO_PKG_VERSION")}}))?;
        s.send(&json!({"method": "initialized"}))?;
        Ok(s)
    }

    fn send(&mut self, v: &Value) -> Result<(), String> {
        let stdin = self.child.stdin.as_mut().ok_or("no stdin")?;
        writeln!(stdin, "{v}").and_then(|_| stdin.flush()).map_err(|_| "Codex가 응답하지 않습니다".to_string())
    }

    /// The result of one request, or its error message. Each request gets the whole time limit of its own.
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next;
        self.next += 1;
        self.until = Instant::now() + LIMIT;
        self.send(&json!({"id": id, "method": method, "params": params}))?;
        loop {
            let left = self.until.saturating_duration_since(Instant::now());
            let v = self.lines.recv_timeout(left).map_err(|_| "Codex가 응답하지 않습니다".to_string())?;
            // The server's own requests and notifications carry a method (one may reuse a small id): not the answer.
            if v.get("method").is_some() || v.get("id").and_then(Value::as_i64) != Some(id) {
                continue;
            }
            if let Some(e) = v.get("error").filter(|e| !e.is_null()) {
                let msg = e.get("message").and_then(Value::as_str).unwrap_or("알 수 없는 오류");
                return Err(msg.to_string());
            }
            return Ok(v.get("result").cloned().unwrap_or(Value::Null));
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // End of input ends the server; the job closing after this catches anything still running.
        drop(self.child.stdin.take());
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The resets and windows in an `account/rateLimits/read` result.
pub fn parse_read(r: &Value) -> Read {
    let summary = r.get("rateLimitResetCredits").filter(|v| !v.is_null());
    let count = summary.and_then(|s| s.get("availableCount")).and_then(Value::as_i64);
    let first = summary
        .and_then(|s| s.get("credits"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|c| c.get("status").and_then(Value::as_str) == Some("available"))
        .min_by_key(|c| c.get("expiresAt").and_then(Value::as_i64).unwrap_or(i64::MAX));
    let mut windows = serde_json::Map::new();
    if let Some(rl) = r.get("rateLimits") {
        for (key, fallback) in [("primary", "five_hour"), ("secondary", "weekly")] {
            let Some(w) = rl.get(key).filter(|w| !w.is_null()) else { continue };
            let Some(pct) = w.get("usedPercent").and_then(Value::as_f64) else { continue };
            // Named by its length when Codex says it; primary/secondary are 5 hours/a week otherwise.
            let name = match w.get("windowDurationMins").and_then(Value::as_i64) {
                Some(300) => "five_hour",
                Some(10080) => "weekly",
                Some(_) => continue,
                None => fallback,
            };
            windows.insert(
                name.into(),
                json!({"pct": pct, "resets_at": w.get("resetsAt").cloned().unwrap_or(Value::Null)}),
            );
        }
    }
    Read {
        count,
        expires_at: first.and_then(|c| c.get("expiresAt")).and_then(Value::as_i64),
        title: first.and_then(|c| c.get("title")).and_then(Value::as_str).map(str::to_string),
        windows,
    }
}

pub fn read(account: &Account) -> Result<Read, String> {
    let mut s = Server::start(account)?;
    Ok(parse_read(&s.call("account/rateLimits/read", Value::Null)?))
}

/// Uses one reset: "reset", "nothingToReset", "noCredit" or "alreadyRedeemed"; then reads again.
pub fn consume(account: &Account) -> Result<(String, Option<Read>), String> {
    consume_with(account, &new_key())
}

/// `consume` with the attempt's own key: an attempt whose answer never came is tried again with the same key, so
/// the backend counts it once ("alreadyRedeemed") rather than using a second reset.
pub fn consume_with(account: &Account, key: &str) -> Result<(String, Option<Read>), String> {
    let mut s = Server::start(account)?;
    let r = s.call("account/rateLimitResetCredit/consume", json!({"idempotencyKey": key}))?;
    let outcome = r.get("outcome").and_then(Value::as_str).unwrap_or("unknown").to_string();
    let after = s.call("account/rateLimits/read", Value::Null).ok().map(|v| parse_read(&v));
    Ok((outcome, after))
}

/// A random UUID (v4 form) for one reset attempt.
pub fn new_key() -> String {
    use std::hash::{BuildHasher, Hasher};
    let half = || {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos());
        h.finish()
    };
    let (a, b) = (half(), half());
    let b = (b & 0x3fff_ffff_ffff_ffff) | 0x8000_0000_0000_0000;
    let a = (a & 0xffff_ffff_ffff_0fff) | 0x0000_0000_0000_4000;
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        a >> 32,
        (a >> 16) & 0xffff,
        a & 0xffff,
        b >> 48,
        b & 0xffff_ffff_ffff
    )
}

/// One account's read as the page gets it.
pub fn to_json(account: &Account, r: Result<&Read, &str>, measured_at: i64) -> Value {
    match r {
        Ok(r) => json!({
            "vendor": "codex", "name": account.name, "count": r.count, "expires_at": r.expires_at,
            "title": r.title, "windows": r.windows, "measured_at": measured_at,
        }),
        Err(e) => json!({"vendor": "codex", "name": account.name, "error": e, "measured_at": measured_at}),
    }
}

pub fn now_s() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_count_the_earliest_available_expiry_and_both_windows() {
        let r = json!({
            "rateLimits": {
                "primary": {"usedPercent": 59, "windowDurationMins": 300, "resetsAt": 100},
                "secondary": {"usedPercent": 91, "windowDurationMins": 10080, "resetsAt": 200}
            },
            "rateLimitResetCredits": {"availableCount": 2, "credits": [
                {"id": "a", "status": "redeemed", "expiresAt": 10, "grantedAt": 1, "resetType": "codexRateLimits"},
                {"id": "b", "status": "available", "expiresAt": 300, "title": "Later", "grantedAt": 1, "resetType": "codexRateLimits"},
                {"id": "c", "status": "available", "expiresAt": 250, "title": "Full reset", "grantedAt": 1, "resetType": "codexRateLimits"}
            ]}
        });
        let p = parse_read(&r);
        assert_eq!(p.count, Some(2));
        assert_eq!(p.expires_at, Some(250), "the earliest of the available ones; a redeemed one does not count");
        assert_eq!(p.title.as_deref(), Some("Full reset"));
        assert_eq!(p.windows["five_hour"]["pct"], 59.0);
        assert_eq!(p.windows["weekly"]["resets_at"], 200);
    }

    #[test]
    fn missing_parts_stay_unknown() {
        let p = parse_read(
            &json!({"rateLimits": {"primary": {"usedPercent": 5}, "secondary": null}, "rateLimitResetCredits": null}),
        );
        assert_eq!(p.count, None, "null summary: not known, not zero");
        assert_eq!(p.expires_at, None);
        assert_eq!(p.windows["five_hour"]["pct"], 5.0, "primary without a length is the 5-hour window");
        assert!(!p.windows.contains_key("weekly"));
        let odd = parse_read(&json!({"rateLimits": {"primary": {"usedPercent": 5, "windowDurationMins": 60}}}));
        assert!(odd.windows.is_empty(), "a window of another length is not shown as 5 hours");
        let only_count = parse_read(&json!({"rateLimitResetCredits": {"availableCount": 1, "credits": null}}));
        assert_eq!((only_count.count, only_count.expires_at), (Some(1), None));
    }

    #[test]
    fn keys_look_like_uuids_and_differ() {
        let (a, b) = (new_key(), new_key());
        assert_ne!(a, b);
        assert_eq!(a.len(), 36);
        assert_eq!(&a[14..15], "4");
        assert!("89ab".contains(&a[19..20]));
    }
}
