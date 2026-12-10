//! Runs a program in a pseudoconsole for a while and saves everything it writes (escape sequences included), to see
//! how a CLI marks its state: window titles (OSC 0/2), bells, prompt text. Keys can be sent at set times.
//!
//!   probe <out.bin> <cwd> <seconds> <command line> [<ms> <keys>]...
//!
//! In <keys>, `\r`, `\x03` (Ctrl+C) and `\x1b` (Escape) are turned into those bytes.

use std::sync::Arc;
use std::time::{Duration, Instant};

use nook::pty::{Pty, PtyEvent, SpawnSpec};

fn unescape(s: &str) -> Vec<u8> {
    s.replace("\\r", "\r").replace("\\x03", "\x03").replace("\\x1b", "\x1b").into_bytes()
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 4 {
        eprintln!("probe <out.bin> <cwd> <seconds> <command line> [<ms> <keys>]...");
        std::process::exit(2);
    }
    let (out, cwd, secs, cmd) = (&a[0], &a[1], a[2].parse::<u64>().unwrap_or(10), &a[3]);
    let mut keys: Vec<(u64, Vec<u8>)> =
        a[4..].chunks(2).filter_map(|c| Some((c[0].parse().ok()?, unescape(c.get(1)?)))).collect();
    keys.sort_by_key(|k| k.0);
    let spec =
        SpawnSpec { command_line: cmd.clone(), cwd: Some(cwd.into()), env: None, cols: 120, rows: 32, kill_tree: true };
    let notify: nook::pty::Notify = Arc::new(|_ev: PtyEvent| {});
    let pty = Pty::spawn(&spec, notify).expect("spawn");
    let start = Instant::now();
    let mut data = Vec::new();
    let mut next = 0;
    while start.elapsed() < Duration::from_secs(secs) {
        while let Some(chunk) = pty.output.take() {
            pty.output.ack(chunk.len());
            data.extend_from_slice(&chunk);
        }
        if next < keys.len() && start.elapsed() >= Duration::from_millis(keys[next].0) {
            pty.write(keys[next].1.clone());
            next += 1;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    std::fs::write(out, &data).expect("write");
    println!("{} bytes", data.len());
    pty.shutdown();
}
