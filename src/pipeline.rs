//! The pipeline panel's reader. The user's dev pipeline (Jev, Neon, Claude, Astra/Carbon) appends one JSON line per
//! step to `events.jsonl` (D:\ERCraft-work\dev-pipeline, or `NOOK_PIPELINE_EVENTS`). While the panel is open nook
//! reads it: the last 2 MB at first, then what was appended, checked once a second (one metadata call). The lines go
//! to the page as they are. The page asks for a brief or an answer by path: only paths the file itself names are
//! read, at most 256 KB. Nothing runs while the panel is closed, and nothing is ever written.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

const DEFAULT: &str = r"D:\ERCraft-work\dev-pipeline\events.jsonl";
const FIRST_TAIL: u64 = 2 * 1024 * 1024;
pub const MAX_FILE: u64 = 256 * 1024;
const EVERY: Duration = Duration::from_secs(1);
/// How many of the last bytes read are kept to notice a rewritten file.
const SIG: usize = 64;

pub fn events_path() -> PathBuf {
    crate::paths::env("NOOK_PIPELINE_EVENTS").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(DEFAULT))
}

/// One spelling per file: backslashes, no trailing one, lower case (Windows paths ignore case).
fn key(p: &str) -> String {
    p.trim().replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

/// The brief and answer paths a line names: (key, the path as the line spells it).
fn named(line: &str) -> Vec<(String, String)> {
    let Ok(v) = serde_json::from_str::<Value>(line) else { return Vec::new() };
    ["brief", "answer"]
        .iter()
        .filter_map(|k| v.get(*k)?.as_str().filter(|s| !s.is_empty()).map(|s| (key(s), s.to_string())))
        .collect()
}

/// Where reading has got to: the byte offset of the next unread byte, a line not finished yet, the last bytes read
/// (they end at `offset`) and the file's time when they were read: a rewrite changes them.
#[derive(Default)]
struct Tail {
    offset: u64,
    carry: Vec<u8>,
    sig: Vec<u8>,
    mtime: Option<SystemTime>,
    started: bool,
    missing: bool,
}

fn read_range(path: &Path, from: u64, to: u64) -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    if to > from {
        let mut f = std::fs::File::open(path).ok()?;
        f.seek(SeekFrom::Start(from)).ok()?;
        f.take(to - from).read_to_end(&mut buf).ok()?;
    }
    Some(buf)
}

/// What changed since the last look: (reset: the page drops what it had, new complete lines, the file is missing).
/// None when nothing changed. The first look reads the last `first` bytes.
fn look(path: &Path, t: &mut Tail, first: u64) -> Option<(bool, Vec<String>, bool)> {
    let Ok(meta) = std::fs::metadata(path) else {
        let first = !t.missing || !t.started;
        *t = Tail { started: true, missing: true, ..Tail::default() };
        return first.then(|| (true, Vec::new(), true));
    };
    let len = meta.len();
    let mtime = meta.modified().ok();
    // Shorter than what was read: replaced or cut. Start again.
    let mut reset = !t.started || t.missing || len < t.offset;
    if !reset && len == t.offset && mtime == t.mtime {
        return None;
    }
    let mut buf = Vec::new();
    if !reset {
        // The last bytes read again, with what is new: if they differ the file was rewritten (to the same length or
        // longer), so start again.
        let got = read_range(path, t.offset - t.sig.len() as u64, len)?;
        match got.strip_prefix(t.sig.as_slice()) {
            Some(new) => buf = new.to_vec(),
            None => reset = true,
        }
    }
    let mut skip_first = false;
    let (start, carry, prev) = if reset {
        let start = len.saturating_sub(first);
        let mut got = read_range(path, start.saturating_sub(1), len)?;
        if start > 0 {
            // Started inside the file: unless the byte before is a newline, the first piece is the end of a line.
            skip_first = got.first() != Some(&b'\n');
            if !got.is_empty() {
                got.drain(..1);
            }
        }
        buf = got;
        (start, Vec::new(), Vec::new())
    } else {
        (t.offset, std::mem::take(&mut t.carry), std::mem::take(&mut t.sig))
    };
    let offset = start + buf.len() as u64;
    let mut sig = prev;
    sig.extend_from_slice(&buf[buf.len().saturating_sub(SIG)..]);
    sig.drain(..sig.len().saturating_sub(SIG));
    let mut data = carry;
    data.extend_from_slice(&buf);
    let end = data.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
    let carry = data.split_off(end);
    *t = Tail { offset, carry, sig, mtime, started: true, missing: false };
    let mut text = String::from_utf8_lossy(&data).into_owned();
    if skip_first {
        text = text.split_once('\n').map(|(_, rest)| rest.to_string()).unwrap_or_default();
    }
    let lines: Vec<String> = text.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect();
    (reset || !lines.is_empty()).then_some((reset, lines, false))
}

pub fn lines_message(reset: bool, lines: &[String], missing: bool, path: &Path) -> String {
    json!({"t": "pipeline-lines", "reset": reset, "lines": lines, "missing": missing, "path": path.to_string_lossy()})
        .to_string()
}

/// What the reader thread and `read` share. `round` goes up at every open and close: a reader from an older round
/// changes nothing and sends nothing (it checks under this lock and sends under it too).
#[derive(Default)]
struct Shared {
    round: u64,
    /// Paths the file has named (see `named`), by key: the only ones `read` opens, spelled as the file spells them.
    allowed: HashMap<String, String>,
}

pub struct Pipeline {
    stop: Option<Sender<()>>,
    shared: Arc<Mutex<Shared>>,
}

impl Default for Pipeline {
    fn default() -> Self {
        Self::new()
    }
}

impl Pipeline {
    pub fn new() -> Self {
        Pipeline { stop: None, shared: Arc::new(Mutex::new(Shared::default())) }
    }

    pub fn running(&self) -> bool {
        self.stop.is_some()
    }

    /// A new round: the reader before it is cut off and nothing it named can be read any more.
    fn next_round(&self) -> u64 {
        let mut s = self.shared.lock().unwrap();
        s.round += 1;
        s.allowed.clear();
        s.round
    }

    /// Starts reading (the panel opened). `send` gets ready messages; false from it ends the reader.
    pub fn open(&mut self, send: impl Fn(String) -> bool + Send + 'static) {
        if self.stop.is_some() {
            return;
        }
        let (tx, rx) = channel::<()>();
        self.stop = Some(tx);
        let round = self.next_round();
        let shared = Arc::clone(&self.shared);
        let path = events_path();
        let _ = std::thread::Builder::new().name("pipeline".into()).spawn(move || {
            let mut t = Tail::default();
            loop {
                if let Some((reset, lines, missing)) = look(&path, &mut t, FIRST_TAIL) {
                    let mut s = shared.lock().unwrap();
                    if s.round != round {
                        return;
                    }
                    if reset {
                        s.allowed.clear();
                    }
                    for l in &lines {
                        s.allowed.extend(named(l));
                    }
                    if !send(lines_message(reset, &lines, missing, &path)) {
                        return;
                    }
                }
                match rx.recv_timeout(EVERY) {
                    Err(RecvTimeoutError::Timeout) => {}
                    _ => return,
                }
            }
        });
    }

    /// Stops reading (the panel closed): the thread ends at once (its channel is gone) and sends nothing more.
    pub fn close(&mut self) {
        self.stop = None;
        self.next_round();
    }

    /// Reads a brief or an answer the file named, on a thread; `send` gets `pipeline-file`. Only while open.
    pub fn read(&self, req: u32, path: String, send: impl Fn(String) + Send + 'static) {
        let file = self.running().then(|| self.shared.lock().unwrap().allowed.get(&key(&path)).cloned()).flatten();
        let _ = std::thread::Builder::new().name("pipeline-read".into()).spawn(move || {
            let reply = |text: &str, truncated: bool, error: &str| {
                json!({"t": "pipeline-file", "req": req, "text": text, "truncated": truncated, "error": error})
                    .to_string()
            };
            let Some(file) = file else {
                return send(reply("", false, "기록에 없는 파일"));
            };
            // The file as the log spells it, not as asked.
            let read = std::fs::File::open(&file).and_then(|f| {
                let mut buf = Vec::new();
                f.take(MAX_FILE + 1).read_to_end(&mut buf).map(|_| buf)
            });
            match read {
                Ok(mut buf) => {
                    let truncated = buf.len() as u64 > MAX_FILE;
                    buf.truncate(MAX_FILE as usize);
                    send(reply(&String::from_utf8_lossy(&buf), truncated, ""))
                }
                Err(e) => send(reply("", false, &format!("못 읽음: {e}"))),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_whole_lines_then_what_is_appended() {
        let d = std::env::temp_dir().join(format!("nook-pipe-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("events.jsonl");
        let _ = std::fs::remove_file(&f);
        let mut t = Tail::default();
        let look = |t: &mut Tail| look(&f, t, FIRST_TAIL);
        // Missing: said once.
        assert_eq!(look(&mut t), Some((true, vec![], true)));
        assert_eq!(look(&mut t), None);
        std::fs::write(&f, "{\"a\":1}\n{\"b\":").unwrap();
        assert_eq!(look(&mut t), Some((true, vec!["{\"a\":1}".to_string()], false)));
        assert_eq!(look(&mut t), None, "nothing new");
        use std::io::Write;
        std::fs::OpenOptions::new().append(true).open(&f).unwrap().write_all(b"2}\n\n{\"c\":3}\n").unwrap();
        assert_eq!(look(&mut t), Some((false, vec!["{\"b\":2}".to_string(), "{\"c\":3}".to_string()], false)));
        // Replaced by a shorter file: everything again.
        std::fs::write(&f, "{\"z\":0}\n").unwrap();
        assert_eq!(look(&mut t), Some((true, vec!["{\"z\":0}".to_string()], false)));
        // Rewritten to the same length (a later time), then to a longer file: everything again each time.
        std::fs::write(&f, "{\"y\":9}\n").unwrap();
        let later = SystemTime::now() + Duration::from_secs(5);
        std::fs::File::options().write(true).open(&f).unwrap().set_modified(later).unwrap();
        assert_eq!(look(&mut t), Some((true, vec!["{\"y\":9}".to_string()], false)));
        std::fs::write(&f, "{\"x\":88}\n{\"w\":7}\n").unwrap();
        assert_eq!(look(&mut t), Some((true, vec!["{\"x\":88}".to_string(), "{\"w\":7}".to_string()], false)));
        // Only the time changed: nothing new.
        let later = SystemTime::now() + Duration::from_secs(9);
        std::fs::File::options().write(true).open(&f).unwrap().set_modified(later).unwrap();
        assert_eq!(look(&mut t), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_tail_starting_on_a_line_keeps_that_line() {
        let d = std::env::temp_dir().join(format!("nook-pipe-tail-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("events.jsonl");
        std::fs::write(&f, "{}\n{\"a\":1}\n").unwrap();
        // The last 8 bytes start right after a newline: a whole line.
        assert_eq!(look(&f, &mut Tail::default(), 8), Some((true, vec!["{\"a\":1}".to_string()], false)));
        // The last 6 start inside it: dropped.
        assert_eq!(look(&f, &mut Tail::default(), 6), Some((true, vec![], false)));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn only_named_files_are_read_while_open() {
        assert_eq!(
            named(r#"{"brief":"D:/nook/plan/a.md","answer":"D:\\X\\Out\\b.md","title":"x"}"#),
            vec![
                (r"d:\nook\plan\a.md".to_string(), "D:/nook/plan/a.md".to_string()),
                (r"d:\x\out\b.md".to_string(), r"D:\X\Out\b.md".to_string())
            ]
        );
        assert!(named("not json").is_empty());
        let d = std::env::temp_dir().join(format!("nook-pipe-read-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let logged = d.join("Brief.md");
        std::fs::write(&logged, "brief text").unwrap();
        let logged = logged.to_string_lossy().into_owned();
        let ask = |p: &Pipeline, req: u32, path: String| {
            let (tx, rx) = std::sync::mpsc::channel();
            p.read(req, path, move |m| tx.send(m).unwrap());
            serde_json::from_str::<Value>(&rx.recv().unwrap()).unwrap()
        };
        let mut p = Pipeline::new();
        let (stop, _keep) = channel::<()>();
        p.stop = Some(stop);
        p.shared.lock().unwrap().allowed.extend(named(&json!({ "brief": logged }).to_string()));
        assert_eq!(ask(&p, 1, r"C:\Windows\win.ini".into())["error"], "기록에 없는 파일");
        // Another spelling of a logged file reads the file as logged.
        let m = ask(&p, 2, logged.to_uppercase().replace('\\', "/"));
        assert_eq!((m["req"].as_u64(), m["text"].as_str()), (Some(2), Some("brief text")));
        // Closed: nothing can be read.
        p.close();
        assert_eq!(ask(&p, 3, logged.clone())["error"], "기록에 없는 파일");
        let _ = std::fs::remove_dir_all(&d);
    }
}
