#![windows_subsystem = "windows"]

//! `nook.exe [--smoke=<drift|tabs|accounts> --smoke-out=<file> [--smoke-timeout=<s>]]`
//! `nook.exe --usage-out=<file>`: write the account list and Headroom usage nook would show, then exit (no window).
//! `nook.exe --resets-out=<file>`: write each Codex account's GPT resets as read from Codex (nothing is used).

use std::path::PathBuf;
use std::time::Duration;

fn main() {
    // A windowless program's panic message goes nowhere: keep the last ones in crash.log in the data folder, and
    // still print it for a redirected stderr.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        use std::io::Write;
        let dir = nook::paths::data_dir();
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("crash.log")) {
            let secs =
                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            let _ = writeln!(f, "[{secs}] {info}");
        }
        default_hook(info);
    }));
    let mut opts = nook::app::Options::default();
    for arg in std::env::args().skip(1) {
        if let Some(v) = arg.strip_prefix("--smoke=") {
            opts.smoke = Some(v.to_string());
        } else if let Some(v) = arg.strip_prefix("--smoke-out=") {
            opts.smoke_out = Some(PathBuf::from(v));
        } else if let Some(v) = arg.strip_prefix("--smoke-timeout=") {
            opts.smoke_timeout = v.parse().ok().map(Duration::from_secs);
        } else if let Some(v) = arg.strip_prefix("--usage-out=") {
            write_usage(PathBuf::from(v));
            return;
        } else if let Some(v) = arg.strip_prefix("--resets-out=") {
            write_resets(PathBuf::from(v));
            return;
        }
    }
    // One nook per data folder: a second start brings the running one to the front.
    if let nook::instance::Start::Handed = nook::instance::claim() {
        // A test run that did not run must not look like one that passed.
        if opts.smoke.is_some() {
            if let Some(out) = &opts.smoke_out {
                let result = serde_json::json!({ "ok": false, "detail": "another mine is using this data folder" });
                let _ = std::fs::write(out, serde_json::to_vec_pretty(&result).unwrap_or_default());
            }
            std::process::exit(1);
        }
        return;
    }
    nook::app::run(opts)
}

/// Each Codex account's GPT resets as nook reads them (read only, nothing is used).
fn write_resets(out: PathBuf) {
    let accounts = nook::accounts::list().unwrap_or_default();
    let list: Vec<serde_json::Value> = accounts
        .iter()
        .filter(|a| a.vendor == nook::accounts::Vendor::Codex)
        .map(|a| {
            let t = std::time::Instant::now();
            let r = nook::resets::read(a);
            let mut v = nook::resets::to_json(a, r.as_ref().map_err(String::as_str), nook::resets::now_s());
            v["ms"] = serde_json::json!(t.elapsed().as_millis() as u64);
            v
        })
        .collect();
    let _ = std::fs::write(out, serde_json::to_vec_pretty(&list).unwrap_or_default());
}

fn write_usage(out: PathBuf) {
    let accounts = nook::accounts::list().unwrap_or_default();
    let usage = nook::usage::headroom_exe()
        .and_then(|exe| nook::usage::run_status(&exe))
        .map(|status| nook::usage::for_accounts(&accounts, &status, &nook::usage::active_logins()));
    let names: Vec<String> = accounts.iter().map(|a| format!("{}:{}", a.vendor.key(), a.name)).collect();
    let v = serde_json::json!({"accounts": names, "usage": usage});
    let _ = std::fs::write(out, serde_json::to_vec_pretty(&v).unwrap_or_default());
}
