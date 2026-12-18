//! Usage per account, read from Headroom (`headroom status --json --offline`, run hidden, at most once a minute).
//! nook only displays it; Headroom does the collecting. Without Headroom nothing is shown.

use crate::accounts::{Account, Vendor, folder_id, headroom_dir};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub fn headroom_exe() -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> =
        std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    if let Some(c) = std::env::var_os("CARGO_HOME") {
        dirs.push(PathBuf::from(c).join("bin"));
    }
    dirs.push(crate::accounts::home().join(".cargo").join("bin"));
    dirs.into_iter().map(|d| d.join("headroom.exe")).find(|p| p.is_file())
}

/// Runs the CLI hidden and returns its JSON, or None (missing, slow, failed).
pub fn run_status(exe: &PathBuf) -> Option<Value> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut child = Command::new(exe)
        .args(["status", "--json", "--offline"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        std::io::Read::read_to_string(&mut out, &mut s).ok().map(|_| s)
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(25)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    serde_json::from_str(&reader.join().ok()??).ok()
}

/// Headroom's record of which Claude login each folder is signed in with: `"claude|<folder id>" → login id`.
pub fn active_logins() -> Value {
    std::fs::read_to_string(headroom_dir().join("state.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v.get("active_login").cloned())
        .unwrap_or(Value::Null)
}

/// `[{vendor, name, windows: {five_hour: {pct, resets_at, stale}, weekly: {...}}}]` for nook's accounts.
pub fn for_accounts(accounts: &[Account], status: &Value, logins: &Value) -> Value {
    let list = status.get("accounts").and_then(|a| a.as_array()).cloned().unwrap_or_default();
    let mut out = Vec::new();
    for a in accounts {
        let fid = folder_id(&a.dir);
        let want_id = match a.vendor {
            Vendor::Codex => Some(fid.clone()),
            Vendor::Claude => logins.get(format!("claude|{fid}")).and_then(|v| v.as_str()).map(str::to_string),
        };
        let Some(want_id) = want_id.filter(|s| !s.is_empty()) else { continue };
        let Some(h) = list.iter().find(|x| {
            x.get("vendor").and_then(|v| v.as_str()) == Some(a.vendor.key())
                && x.get("id").and_then(|v| v.as_str()) == Some(want_id.as_str())
        }) else {
            continue;
        };
        out.push(json!({"vendor": a.vendor.key(), "name": a.name, "windows": windows(h)}));
    }
    // agy has one login per machine: show the one Headroom says is active.
    if let Some(h) = list.iter().find(|x| {
        x.get("vendor").and_then(|v| v.as_str()) == Some("agy")
            && x.get("active").and_then(|v| v.as_bool()) == Some(true)
    }) {
        out.push(json!({"vendor": "agy", "name": "agy", "windows": windows(h)}));
    }
    Value::Array(out)
}

/// The 5-hour and weekly windows of one Headroom account: percent (0 once the reset has passed), reset time, stale.
fn windows(h: &Value) -> serde_json::Map<String, Value> {
    let mut windows = serde_json::Map::new();
    for w in h.get("windows").and_then(|w| w.as_array()).into_iter().flatten() {
        let Some(name) = w.get("window").and_then(|v| v.as_str()) else { continue };
        if name != "five_hour" && name != "weekly" {
            continue;
        }
        let reset_passed = w.get("reset_passed").and_then(|v| v.as_bool()).unwrap_or(false);
        let pct = if reset_passed { 0.0 } else { w.get("used_percent").and_then(|v| v.as_f64()).unwrap_or(0.0) };
        windows.insert(
            name.to_string(),
            json!({
                "pct": (pct * 10.0).round() / 10.0,
                "resets_at": if reset_passed { Value::Null } else { w.get("resets_at").cloned().unwrap_or(Value::Null) },
                "stale": w.get("stale").and_then(|v| v.as_bool()).unwrap_or(false),
                // When Headroom read it: a fresher read from Codex itself wins on the page.
                "measured_at": w.get("measured_at").cloned().unwrap_or(Value::Null),
            }),
        );
    }
    windows
}

// ---- OpenCode Go -----------------------------------------------------------------------------------------------

/// OpenCode Go's own usage endpoint (docs: opencode.ai/docs/go, "usage endpoint").
const OPENCODE_URL: &str = "https://opencode.ai/inference/go/v1/usage";

/// The Go key: `OPENCODE_API_KEY`, else (the user allowed this on 12/10, as for Jev) the `opencode-go` entry of
/// OpenCode's login file, only when it is an API key. Nothing else in that file is read; the key goes to
/// opencode.ai only and is never shown, logged or written anywhere.
pub fn opencode_key() -> Option<String> {
    let env = crate::paths::env("OPENCODE_API_KEY").map(|k| k.to_string_lossy().trim().to_string());
    if let Some(k) = env.filter(|k| !k.is_empty()) {
        return Some(k);
    }
    let file = crate::accounts::home().join(".local").join("share").join("opencode").join("auth.json");
    go_key_from(&std::fs::read_to_string(file).ok()?)
}

/// The `opencode-go` API key in OpenCode's login file text, or None.
fn go_key_from(text: &str) -> Option<String> {
    let v: Value = serde_json::from_str(text).ok()?;
    let e = v.get("opencode-go")?;
    if e.get("type").and_then(|t| t.as_str()) != Some("api") {
        return None;
    }
    e.get("key").and_then(|k| k.as_str()).map(str::trim).filter(|k| !k.is_empty()).map(str::to_string)
}

/// Asks the endpoint through Windows' own curl.exe, hidden. The key goes in on stdin (`-H @-`), never on the
/// command line. Returns the page's usage entry, or None (no curl, no answer).
pub fn opencode_usage(key: &str) -> Option<Value> {
    let url = crate::paths::env("NOOK_OPENCODE_USAGE_URL")
        .map(|u| u.to_string_lossy().into_owned())
        .unwrap_or_else(|| OPENCODE_URL.to_string());
    opencode_usage_at(&url, key)
}

fn opencode_usage_at(url: &str, key: &str) -> Option<Value> {
    use std::io::Write;
    use std::process::Stdio;
    let mut child = crate::paths::curl()
        .args(["-s", "-m", "8", "-H", "@-", "-w", "\n%{http_code}", url])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    {
        let mut stdin = child.stdin.take()?;
        let _ = write!(stdin, "Authorization: Bearer {key}\r\n");
    }
    let out = child.wait_with_output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let (body, code) = text.rsplit_once('\n')?;
    let code: u16 = code.trim().parse().ok()?;
    // 000: no answer at all (offline, timed out): not an answer to show (the last numbers stay).
    if code == 0 {
        return None;
    }
    Some(opencode_entry(code, body))
}

/// The page's entry for an answer: rolling (5 hours), weekly and monthly as percent and reset time, or a short error.
pub fn opencode_entry(code: u16, body: &str) -> Value {
    let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    if code != 200 {
        let why = match code {
            401 => "키가 맞지 않음".to_string(),
            403 => "Go 구독이 없는 키".to_string(),
            _ => format!("응답 {code}"),
        };
        return json!({"vendor": "opencode", "name": "opencode", "error": why});
    }
    let mut windows = serde_json::Map::new();
    for (from, to) in [("rolling", "five_hour"), ("weekly", "weekly"), ("monthly", "monthly")] {
        let Some(m) = v.get("usage").and_then(|u| u.get(from)) else { continue };
        let Some(pct) = m.get("percent").and_then(|p| p.as_f64()) else { continue };
        windows.insert(
            to.to_string(),
            json!({
                "pct": pct.clamp(0.0, 100.0),
                "resets_at": m.get("resetsAt").cloned().unwrap_or(Value::Null),
                "limited": m.get("status").and_then(|s| s.as_str()) == Some("rate-limited"),
            }),
        );
    }
    json!({"vendor": "opencode", "name": "opencode", "windows": windows})
}

#[cfg(test)]
mod tests {
    use super::*;

    /// curl really sends the key from stdin as the header (and not on its command line).
    #[test]
    fn opencode_key_goes_in_the_header() {
        use std::io::{Read, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let t = std::thread::spawn(move || {
            let (mut c, _) = server.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = c.read(&mut buf).unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let body = r#"{"usage":{"rolling":{"status":"ok","percent":12,"resetsAt":"2026-12-10T05:00:00.000Z"}}}"#;
            let ok = req.lines().any(|l| l.eq_ignore_ascii_case("authorization: bearer test-key"));
            let status = if ok { "200 OK" } else { "401 Unauthorized" };
            let _ = write!(c, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            req
        });
        let e = opencode_usage_at(&format!("http://127.0.0.1:{port}/usage"), "test-key").expect("an answer");
        let req = t.join().unwrap();
        assert!(req.starts_with("GET /usage "), "{req}");
        assert_eq!(e["windows"]["five_hour"]["pct"], 12.0, "{e}");
    }

    /// The real endpoint with the real key (`cargo test --lib live_opencode -- --ignored --nocapture`): percents only.
    #[test]
    #[ignore]
    fn live_opencode_usage() {
        let key = opencode_key().expect("no OpenCode Go key");
        let e = opencode_usage(&key).expect("no answer");
        if let Some(err) = e.get("error") {
            println!("error: {err}");
        }
        for (name, w) in e["windows"].as_object().into_iter().flatten() {
            println!("{name}: {}% resets {}", w["pct"], w["resets_at"]);
        }
    }

    #[test]
    fn go_key_only_from_its_entry() {
        let text = r#"{"opencode-go":{"type":"api","key":" go-1 "},"anthropic":{"type":"oauth","access":"x"}}"#;
        assert_eq!(go_key_from(text).as_deref(), Some("go-1"));
        assert_eq!(go_key_from(r#"{"opencode-go":{"type":"oauth","access":"x"}}"#), None);
        assert_eq!(go_key_from(r#"{"anthropic":{"type":"api","key":"k"}}"#), None);
        assert_eq!(go_key_from("not json"), None);
    }

    #[test]
    fn opencode_answers() {
        let body = r#"{"usage":{"rolling":{"status":"ok","percent":30,"resetsAt":"2026-11-21T15:00:00.000Z"},
            "weekly":{"status":"rate-limited","percent":100,"resetsAt":"2026-11-23T00:00:00.000Z"},
            "monthly":{"status":"ok","percent":50,"resetsAt":"2026-12-01T00:00:00.000Z"}}}"#;
        let e = opencode_entry(200, body);
        assert_eq!(e["windows"]["five_hour"]["pct"], 30.0);
        assert_eq!(e["windows"]["five_hour"]["resets_at"], "2026-11-21T15:00:00.000Z");
        assert_eq!(e["windows"]["weekly"]["limited"], true);
        assert_eq!(e["windows"]["monthly"]["pct"], 50.0);
        assert_eq!(opencode_entry(403, r#"{"type":"error"}"#)["error"], "Go 구독이 없는 키");
        assert_eq!(opencode_entry(401, "")["error"], "키가 맞지 않음");
        // A shape it does not know gives no windows rather than wrong ones.
        assert!(opencode_entry(200, "{}")["windows"].as_object().unwrap().is_empty());
    }

    fn acct(v: Vendor, name: &str, dir: &str) -> Account {
        Account { vendor: v, name: name.into(), dir: PathBuf::from(dir), is_default: false }
    }

    #[test]
    fn maps_codex_by_folder_and_claude_through_the_active_login() {
        let status = json!({"accounts": [
            {"vendor": "codex", "id": "d:\\acc\\codex-w", "windows": [
                {"window": "five_hour", "used_percent": 41.26, "resets_at": "x", "stale": false, "reset_passed": false},
                {"window": "weekly", "used_percent": 90.0, "resets_at": "y", "stale": true, "reset_passed": true}]},
            {"vendor": "claude", "id": "id:abc", "windows": [
                {"window": "five_hour", "used_percent": 7.0, "resets_at": "z", "stale": false, "reset_passed": false}]},
            {"vendor": "agy", "id": "id:old", "active": false, "windows": []},
            {"vendor": "agy", "id": "id:now", "active": true, "windows": [
                {"window": "weekly", "used_percent": 12.0, "resets_at": "w", "stale": false, "reset_passed": false}]}
        ]});
        let logins = json!({"claude|d:\\acc\\claude-w": "id:abc"});
        let accts = [
            acct(Vendor::Codex, "w", "D:/acc/codex-w/"),
            acct(Vendor::Claude, "cw", "D:\\acc\\claude-w"),
            acct(Vendor::Claude, "unknown", "D:\\acc\\claude-x"),
        ];
        let v = for_accounts(&accts, &status, &logins);
        let a = v.as_array().unwrap();
        assert_eq!(a.len(), 3, "an account Headroom has not seen is left out; the active agy login is added");
        assert_eq!(a[2]["vendor"], "agy");
        assert_eq!(a[2]["windows"]["weekly"]["pct"], 12.0);
        assert_eq!(a[0]["windows"]["five_hour"]["pct"], 41.3);
        assert_eq!(a[0]["windows"]["weekly"]["pct"], 0.0, "a passed reset reads as 0");
        assert_eq!(a[1]["name"], "cw");
        assert_eq!(a[1]["windows"]["five_hour"]["pct"], 7.0);
    }
}
