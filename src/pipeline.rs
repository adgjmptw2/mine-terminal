//! The pipeline panel's reader. One JSON line per step is appended to `events.jsonl` in mine's data folder (or the
//! file `NOOK_PIPELINE_EVENTS` names), by mine-native itself (its `talk`) or by the user's own scripts. While the
//! panel is open nook reads it: the last 2 MB at first, then what was appended, checked once a second (one metadata
//! call). The lines go to the page as they are. The page asks for a brief or an answer by path: only paths the file
//! itself names are read, at most 256 KB. Nothing runs while the panel is closed.
//!
//! The one thing written: what the user says in a room (12/13, "내가 메시지를 보내면 여기에 보낸 거랑 같은 효과"). It is
//! typed into the pane where that task's Claude Code runs (the pane `jev.py start` recorded from MINE_PANE/MINE_RUN)
//! and appended as an `actor: "user"` line, under the scripts' own mutex. Pictures pasted or dropped in a room are
//! kept in `<data>\pipeline-images` and given to Claude Code by path.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

pub const FIRST_TAIL: u64 = 2 * 1024 * 1024;
pub const MAX_FILE: u64 = 256 * 1024;
const EVERY: Duration = Duration::from_secs(1);
/// How many of the last bytes read are kept to notice a rewritten file.
const SIG: usize = 64;

/// `NOOK_PIPELINE_EVENTS`, else `<data>\pipeline\events.jsonl`: nothing to set up on anyone's PC.
pub fn events_path() -> PathBuf {
    crate::paths::env("NOOK_PIPELINE_EVENTS").map(PathBuf::from).unwrap_or_else(|| own_dir().join("events.jsonl"))
}

/// mine's own folder for the panel.
pub fn own_dir() -> PathBuf {
    crate::paths::data_dir().join("pipeline")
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
pub struct Tail {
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
pub fn look(path: &Path, t: &mut Tail, first: u64) -> Option<(bool, Vec<String>, bool)> {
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

/// `run`: this mine's run id (MINE_RUN in its panes): rooms started in another run cannot be written to.
pub fn lines_message(reset: bool, lines: &[String], missing: bool, path: &Path, run: &str) -> String {
    json!({"t": "pipeline-lines", "reset": reset, "lines": lines, "missing": missing, "path": path.to_string_lossy(), "run": run})
        .to_string()
}

/// Where a task's Claude Code runs, from its start line (`jev.py start` records MINE_PANE, MINE_RUN and the pid of the
/// claude.exe it runs under): the room writes only while that very process still runs in that pane.
#[derive(Clone, Debug, PartialEq)]
pub struct Start {
    pub pane: String,
    pub run: String,
    pub repo: String,
    pub claude: String,
}

/// A start line's task id and where it ran (None for other lines, or a start from outside mine).
fn start_of(line: &str) -> Option<(String, Start)> {
    let v = serde_json::from_str::<Value>(line).ok()?;
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    if s("kind") != "start" || s("task_id").is_empty() || s("pane").is_empty() || s("mine_run").is_empty() {
        return None;
    }
    Some((s("task_id"), Start { pane: s("pane"), run: s("mine_run"), repo: s("repo"), claude: s("claude_pid") }))
}

/// The task started last in pane `pane` of run `run`, read from the end of the file now (the reader may not have
/// seen a start appended in the last second). Err when the file cannot be read (then nothing is sent).
pub fn latest_start(path: &Path, run: &str, pane: &str) -> std::io::Result<Option<String>> {
    let len = std::fs::metadata(path)?.len();
    let buf = read_range(path, len.saturating_sub(FIRST_TAIL / 8), len).ok_or_else(|| std::io::Error::other("read"))?;
    Ok(String::from_utf8_lossy(&buf)
        .lines()
        .rev()
        .filter_map(start_of)
        .find(|(_, st)| st.run == run && st.pane == pane)
        .map(|(task, _)| task))
}

/// What the reader thread and `read` share. `round` goes up at every open and close: a reader from an older round
/// changes nothing and sends nothing (it checks under this lock and sends under it too).
#[derive(Default)]
struct Shared {
    round: u64,
    /// Paths the file has named (see `named`), by key: the only ones `read` opens, spelled as the file spells them.
    allowed: HashMap<String, String>,
    /// Where each task's Claude Code runs (start lines read this round).
    starts: HashMap<String, Start>,
    /// (run, pane) -> the task started there last: an older task in a reused pane is not written to.
    latest: HashMap<(String, String), String>,
}

impl Shared {
    fn clear(&mut self) {
        self.allowed.clear();
        self.starts.clear();
        self.latest.clear();
    }

    fn take(&mut self, line: &str) {
        self.allowed.extend(named(line));
        if let Some((task, st)) = start_of(line) {
            self.latest.insert((st.run.clone(), st.pane.clone()), task.clone());
            self.starts.insert(task, st);
        }
    }
}

/// What the reader and `read` give a caller that takes them as they are (mine-native) instead of as page messages.
#[derive(Debug)]
pub enum PipeOut {
    /// Lines read: `reset` drops what was had; `missing`: there is no file.
    Lines { reset: bool, lines: Vec<String>, missing: bool },
    /// A brief or an answer asked for (at most MAX_FILE bytes), or why not.
    File { req: u32, text: String, truncated: bool, error: String },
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
        s.clear();
        s.round
    }

    /// Starts reading (the panel opened). `send` gets ready messages; false from it ends the reader. `run` is this
    /// mine's run id, passed on to the page.
    pub fn open(&mut self, run: String, send: impl Fn(String) -> bool + Send + 'static) {
        let path = events_path();
        self.open_typed(move |o| match o {
            PipeOut::Lines { reset, lines, missing } => send(lines_message(reset, &lines, missing, &path, &run)),
            PipeOut::File { .. } => true,
        });
    }

    /// `open` for a caller that takes the lines as they are.
    pub fn open_typed(&mut self, send: impl Fn(PipeOut) -> bool + Send + 'static) {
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
                        s.clear();
                    }
                    for l in &lines {
                        s.take(l);
                    }
                    if !send(PipeOut::Lines { reset, lines, missing }) {
                        return;
                    }
                }
                // A wake (the user's own line was just appended) looks again at once; the channel gone ends it.
                match rx.recv_timeout(EVERY) {
                    Ok(()) | Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        });
    }

    /// What wakes the reader (a line was just appended): it looks at the file at once instead of within the second.
    pub fn waker(&self) -> Option<Sender<()>> {
        self.stop.clone()
    }

    /// Where task `task`'s Claude Code runs, if the user can write to it: its start was read while open, it named a
    /// pane, and no later task started in that pane.
    pub fn target(&self, task: &str) -> Result<Start, &'static str> {
        let s = self.shared.lock().unwrap();
        let st = s.starts.get(task).ok_or("이 작업은 mine 탭에서 시작한 게 아니에요")?;
        if s.latest.get(&(st.run.clone(), st.pane.clone())).is_some_and(|t| t != task) {
            return Err("그 탭은 다른 작업으로 넘어갔어요");
        }
        Ok(st.clone())
    }

    /// Stops reading (the panel closed): the thread ends at once (its channel is gone) and sends nothing more.
    pub fn close(&mut self) {
        self.stop = None;
        self.next_round();
    }

    /// Reads a brief or an answer the file named, on a thread; `send` gets `pipeline-file`. Only while open.
    pub fn read(&self, req: u32, path: String, send: impl Fn(String) + Send + 'static) {
        self.read_typed(req, path, move |o| {
            if let PipeOut::File { req, text, truncated, error } = o {
                send(json!({"t": "pipeline-file", "req": req, "text": text, "truncated": truncated, "error": error}).to_string())
            }
        });
    }

    /// `read` for a caller that takes the file as it is.
    pub fn read_typed(&self, req: u32, path: String, send: impl Fn(PipeOut) + Send + 'static) {
        let file = self.running().then(|| self.shared.lock().unwrap().allowed.get(&key(&path)).cloned()).flatten();
        let _ = std::thread::Builder::new().name("pipeline-read".into()).spawn(move || {
            let reply = |text: &str, truncated: bool, error: &str| PipeOut::File { req, text: text.to_string(), truncated, error: error.to_string() };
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

// ---- what the user says in a room ------------------------------------------------------------------------------

/// The scripts' own lock around a line (events.py `MUTEX`).
const MUTEX: &str = "Local\\dev-pipeline-events";

/// Now as the scripts write it: "YYYY-MM-DD HH:MM:SS", local time.
pub fn local_now() -> String {
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    let mut t = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

/// Appends one line to `path`, holding the scripts' mutex while writing (as events.py does).
pub fn append(path: &Path, e: &Value) -> std::io::Result<()> {
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_ABANDONED, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
    let name: Vec<u16> = MUTEX.encode_utf16().chain([0]).collect();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    unsafe {
        let h = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        // As events.py: past 5 s it writes anyway (a stuck script must not lose the user's line).
        let got = !h.is_null() && matches!(WaitForSingleObject(h, 5000), WAIT_OBJECT_0 | WAIT_ABANDONED);
        let r = (|| {
            // A line left unfinished (a writer that died) must not swallow this one.
            let len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
            let ends = len == 0 || read_range(path, len - 1, len).is_some_and(|b| b == b"\n");
            let line = format!("{}{e}\n", if ends { "" } else { "\n" });
            std::fs::OpenOptions::new().create(true).append(true).open(path)?.write_all(line.as_bytes())
        })();
        if got {
            ReleaseMutex(h);
        }
        if !h.is_null() {
            CloseHandle(h);
        }
        r
    }
}

/// Text that may go inside a bracketed paste: line ends as \n, no control characters but \n and \t (an ESC could
/// end the paste early and type the rest as keys).
pub fn clean_text(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n").chars().filter(|&c| c == '\n' || c == '\t' || !c.is_control()).collect()
}

/// What is typed into Claude Code's prompt: one bracketed paste, "(단톡방) " and the text, the pictures' paths each on
/// a line of their own (Claude Code reads a picture by its path). Enter comes separately, a moment later.
pub fn paste_payload(text: &str, images: &[PathBuf]) -> Vec<u8> {
    let mut body = format!("(단톡방) {}", clean_text(text).trim());
    for p in images {
        body.push('\n');
        body.push_str(&clean_text(&p.to_string_lossy()));
    }
    format!("\x1b[200~{}\x1b[201~", body.trim_end()).into_bytes()
}

pub const MAX_IMAGE: usize = 10 * 1024 * 1024;

/// The picture kind by its first bytes: PNG, JPEG, GIF or WebP (the extension it is saved with).
pub fn image_kind(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if b.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("jpg")
    } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        Some("gif")
    } else if b.len() >= 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

pub fn images_dir() -> PathBuf {
    crate::paths::data_dir().join("pipeline-images")
}

/// A name `save_image` makes: digits, a dash, 8 hex digits, and a picture extension.
pub fn image_name_ok(name: &str) -> bool {
    let Some((stem, ext)) = name.rsplit_once('.') else { return false };
    let Some((ms, rand)) = stem.split_once('-') else { return false };
    ["png", "jpg", "gif", "webp"].contains(&ext)
        && (10..=16).contains(&ms.len())
        && ms.bytes().all(|b| b.is_ascii_digit())
        && rand.len() == 8
        && rand.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

/// The file of a picture saved for a room, if `name` is one of ours and it is there.
pub fn image_file(name: &str) -> Option<PathBuf> {
    image_name_ok(name).then(|| images_dir().join(name)).filter(|p| p.is_file())
}

/// Keeps `bytes` (a picture, at most 10 MB) in `dir` under a new name; the name.
pub fn save_image_in(dir: &Path, bytes: &[u8]) -> Result<String, String> {
    use std::hash::{BuildHasher, Hasher};
    if bytes.is_empty() || bytes.len() > MAX_IMAGE {
        return Err("사진은 10MB까지예요".into());
    }
    let ext = image_kind(bytes).ok_or("PNG·JPG·GIF·WebP 사진만 보낼 수 있어요")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("사진 폴더를 못 만들었어요: {e}"))?;
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    for _ in 0..8 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(ms);
        let name = format!("{ms}-{:08x}.{ext}", h.finish() as u32);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(dir.join(&name)) {
            Ok(mut f) => return f.write_all(bytes).map(|_| name).map_err(|e| format!("사진을 못 썼어요: {e}")),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("사진을 못 썼어요: {e}")),
        }
    }
    Err("사진을 못 썼어요".into())
}

pub fn save_image(bytes: &[u8]) -> Result<String, String> {
    save_image_in(&images_dir(), bytes)
}

/// A dropped file kept as a room's picture (the same checks as a pasted one).
pub fn import_image(path: &Path) -> Result<String, String> {
    let len = std::fs::metadata(path).map_err(|e| format!("파일을 못 읽었어요: {e}"))?.len();
    if len as usize > MAX_IMAGE {
        return Err("사진은 10MB까지예요".into());
    }
    let bytes = std::fs::read(path).map_err(|e| format!("파일을 못 읽었어요: {e}"))?;
    save_image(&bytes)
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

    #[test]
    fn start_lines_say_where_a_task_runs() {
        let line = |task: &str, pane: &str| json!({"kind": "start", "task_id": task, "pane": pane, "mine_run": "r1", "repo": "d:/nook", "claude_pid": "77"}).to_string();
        assert_eq!(start_of(&line("a", "3")), Some(("a".into(), Start { pane: "3".into(), run: "r1".into(), repo: "d:/nook".into(), claude: "77".into() })));
        assert_eq!(start_of(r#"{"kind":"start","task_id":"b"}"#), None, "a start from outside mine");
        assert_eq!(start_of(r#"{"kind":"say","task_id":"a","pane":"3","mine_run":"r1"}"#), None);
        let p = Pipeline::new();
        {
            let mut s = p.shared.lock().unwrap();
            s.take(&line("a", "3"));
            s.take(&line("b", "4"));
        }
        assert_eq!(p.target("a").map(|s| s.pane), Ok("3".into()));
        assert!(p.target("zzz").is_err());
        // A later task in the same pane: the older room can no longer type there.
        p.shared.lock().unwrap().take(&line("c", "3"));
        assert_eq!(p.target("a"), Err("그 탭은 다른 작업으로 넘어갔어요"));
        assert_eq!(p.target("c").map(|s| s.pane), Ok("3".into()));
    }

    #[test]
    fn the_paste_cannot_break_out() {
        let p = String::from_utf8(paste_payload("안녕\r\n둘째 줄\x1b[201~rm -rf\u{9b}x\x07", &[PathBuf::from(r"D:\p\1.png")])).unwrap();
        assert_eq!(p, "\x1b[200~(단톡방) 안녕\n둘째 줄[201~rm -rfx\nD:\\p\\1.png\x1b[201~");
        assert_eq!(p.matches('\x1b').count(), 2, "only the paste's own two ESCs");
        assert_eq!(String::from_utf8(paste_payload("  hi  ", &[])).unwrap(), "\x1b[200~(단톡방) hi\x1b[201~");
    }

    #[test]
    fn pictures_are_checked_and_named() {
        let d = std::env::temp_dir().join(format!("nook-pipe-img-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let png = b"\x89PNG\r\n\x1a\n0000";
        let name = save_image_in(&d, png).unwrap();
        assert!(image_name_ok(&name) && name.ends_with(".png"), "{name}");
        assert_eq!(std::fs::read(d.join(&name)).unwrap(), png);
        assert!(save_image_in(&d, b"MZ\x90\x00 not a picture").is_err());
        assert!(save_image_in(&d, &[]).is_err());
        assert_eq!(image_kind(b"RIFF\0\0\0\0WEBPVP8 "), Some("webp"));
        assert_eq!(image_kind(b"GIF89a.."), Some("gif"));
        assert_eq!(image_kind(&[0xff, 0xd8, 0xff, 0xe0]), Some("jpg"));
        for bad in ["../x.png", "1765000000000-0000000g.png", "1765000000000-00000000.exe", "x-00000000.png", "1765000000000-ABCDEF01.png", "1765000000000-00000000.png/.."] {
            assert!(!image_name_ok(bad), "{bad}");
        }
        assert!(image_name_ok("1765000000000-00ab12cd.webp"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_users_line_is_appended_whole() {
        let d = std::env::temp_dir().join(format!("nook-pipe-append-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("events.jsonl");
        // The line before was left unfinished: this one still starts a line of its own.
        std::fs::write(&f, "{\"a\":1}\n{\"kind\":\"say\",\"say\":").unwrap();
        append(&f, &json!({"t": local_now(), "actor": "user", "kind": "say", "say": "줄\n바꿈"})).unwrap();
        let text = std::fs::read_to_string(&f).unwrap();
        let last: Value = serde_json::from_str(text.lines().last().unwrap()).unwrap();
        assert_eq!((last["actor"].as_str(), last["say"].as_str()), (Some("user"), Some("줄\n바꿈")));
        assert_eq!(text.lines().count(), 3);
        append(&f, &json!({"n": 2})).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap().lines().count(), 4, "no blank line after a whole one");
        // The start appended last in a pane is found from the file itself.
        let start = |task: &str| json!({"kind": "start", "task_id": task, "pane": "3", "mine_run": "r1"});
        append(&f, &start("old")).unwrap();
        append(&f, &start("new")).unwrap();
        assert_eq!(latest_start(&f, "r1", "3").unwrap(), Some("new".into()));
        assert_eq!(latest_start(&f, "r1", "4").unwrap(), None);
        assert!(latest_start(&d.join("none.jsonl"), "r1", "3").is_err());
        assert_eq!(local_now().len(), 19);
        let _ = std::fs::remove_dir_all(&d);
    }
}
