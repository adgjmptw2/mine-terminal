//! The side chat's program: Claude Code (`claude -p`, JSON lines both ways, permission questions on stdin/stdout) or
//! Codex (`codex app-server`, JSON-RPC lines), started hidden in the workspace folder with the workspace's account,
//! one at a time. nook only carries lines; the page speaks each protocol (ui/chat-claude.js, ui/chat-codex.js, after
//! Aynx's side chat, MIT). Nothing starts until the user sends a message; closing the chat ends the whole tree.
//!
//! `NOOK_CHAT_CMD_CLAUDE` / `NOOK_CHAT_CMD_CODEX` replace the command lines (tests use fakes; never the real tools).

use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// A line longer than this is dropped (a runaway tool output must not fill memory). Large: a permission question
/// carries the whole file a tool is about to write, and a dropped one would leave the program waiting for an answer.
const MAX_LINE: usize = 32 << 20;
/// The end of stderr kept to say why a program stopped.
const STDERR_TAIL: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cli {
    Claude,
    Codex,
}

impl Cli {
    pub fn parse(s: &str) -> Option<Cli> {
        match s {
            "claude" => Some(Cli::Claude),
            "codex" => Some(Cli::Codex),
            _ => None,
        }
    }

    fn kind(self) -> crate::agents::Kind {
        match self {
            Cli::Claude => crate::agents::Kind::Claude,
            Cli::Codex => crate::agents::Kind::Codex,
        }
    }

    fn override_var(self) -> &'static str {
        match self {
            Cli::Claude => "NOOK_CHAT_CMD_CLAUDE",
            Cli::Codex => "NOOK_CHAT_CMD_CODEX",
        }
    }

    /// The tool's own headless mode; no hooks, plugins or settings of nook's are added.
    fn args(self) -> &'static str {
        match self {
            Cli::Claude => {
                "-p --input-format stream-json --output-format stream-json --verbose --include-partial-messages --permission-prompt-tool stdio"
            }
            Cli::Codex => "app-server",
        }
    }
}

/// What the chat's threads report to the event loop.
#[derive(Debug)]
pub enum Out {
    Line(u64, String),
    /// The program ended (its output closed), with the end of what it wrote to stderr.
    Exit(u64, String),
}

struct Live {
    epoch: u64,
    child: Child,
    stdin: mpsc::Sender<String>,
    // Closing the job ends a batch shim's node and the tool along with it.
    _job: Option<Arc<crate::procmon::Job>>,
}

#[derive(Default)]
pub struct Chats {
    live: Option<Live>,
    epoch: u64,
}

impl Chats {
    /// Ends any chat, then starts `cli` in `cwd` with `env`. Returns its epoch (lines carry it, so a late line from
    /// an earlier program is never taken for the new one's).
    /// `resume`: Claude's session id to continue (Codex continues through `thread/resume`, which the page sends).
    pub fn start(
        &mut self,
        cli: Cli,
        cwd: Option<PathBuf>,
        env: Vec<(String, String)>,
        resume: Option<&str>,
        report: impl Fn(Out) -> bool + Send + Sync + 'static,
    ) -> Result<u64, String> {
        let resume = resume.filter(|_| cli == Cli::Claude);
        if resume.is_some_and(|r| !session_id_ok(r)) {
            return Err("이어 할 대화 id가 이상합니다".into());
        }
        self.start_cmd(command(cli, resume)?, cwd, env, report)
    }

    fn start_cmd(
        &mut self,
        mut cmd: Command,
        cwd: Option<PathBuf>,
        env: Vec<(String, String)>,
        report: impl Fn(Out) -> bool + Send + Sync + 'static,
    ) -> Result<u64, String> {
        self.close();
        cmd.env_clear().envs(env).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        if let Some(d) = cwd {
            cmd.current_dir(d);
        }
        let mut child = cmd.spawn().map_err(|e| format!("시작하지 못했습니다: {e}"))?;
        let job = crate::procmon::Job::new(true);
        if let Some(j) = &job {
            use std::os::windows::io::AsRawHandle;
            unsafe {
                windows_sys::Win32::System::JobObjects::AssignProcessToJobObject(j.raw(), child.as_raw_handle() as _);
            }
        }
        self.epoch += 1;
        let epoch = self.epoch;
        let report = Arc::new(report);
        let tail = Arc::new(Mutex::new(String::new()));

        let mut stdin = child.stdin.take().ok_or("no stdin")?;
        let (tx, rx) = mpsc::channel::<String>();
        std::thread::Builder::new()
            .name("chat-in".into())
            .spawn(move || {
                // Blocking writes off the window's thread: a full pipe never holds up the UI.
                for line in rx {
                    if stdin
                        .write_all(line.as_bytes())
                        .and_then(|_| stdin.write_all(b"\n"))
                        .and_then(|_| stdin.flush())
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;

        let mut err = child.stderr.take().ok_or("no stderr")?;
        let t = Arc::clone(&tail);
        let _ = std::thread::Builder::new().name("chat-err".into()).spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = err.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let mut s = t.lock().unwrap();
                s.push_str(&String::from_utf8_lossy(&buf[..n]));
                if s.len() > STDERR_TAIL {
                    let cut = s.len() - STDERR_TAIL;
                    let cut = (cut..s.len()).find(|i| s.is_char_boundary(*i)).unwrap_or(s.len());
                    s.drain(..cut);
                }
            }
        });

        let out = child.stdout.take().ok_or("no stdout")?;
        let r = Arc::clone(&report);
        std::thread::Builder::new()
            .name("chat-out".into())
            .spawn(move || {
                let mut reader = BufReader::new(out);
                let mut line = Vec::new();
                loop {
                    line.clear();
                    match read_line_capped(&mut reader, &mut line) {
                        Ok(0) | Err(_) => break,
                        Ok(_) if line.len() > MAX_LINE => continue,
                        Ok(_) => {
                            let s = String::from_utf8_lossy(&line).trim_end_matches(['\r', '\n']).to_string();
                            if !s.is_empty() && !r(Out::Line(epoch, s)) {
                                return;
                            }
                        }
                    }
                }
                // stderr usually closes with stdout; a moment lets its last words in.
                std::thread::sleep(std::time::Duration::from_millis(50));
                let why = tail.lock().unwrap().trim().to_string();
                r(Out::Exit(epoch, why));
            })
            .map_err(|e| e.to_string())?;

        self.live = Some(Live { epoch, child, stdin: tx, _job: job });
        Ok(epoch)
    }

    /// One line to the program of `epoch`; false when that chat is gone.
    pub fn write(&mut self, epoch: u64, line: &str) -> bool {
        match &self.live {
            Some(l) if l.epoch == epoch && !line.contains('\n') => l.stdin.send(line.to_string()).is_ok(),
            _ => false,
        }
    }

    /// Ends the chat's program and everything it started.
    pub fn close(&mut self) {
        if let Some(mut l) = self.live.take() {
            let _ = l.child.kill();
            let _ = l.child.wait();
        }
    }

    /// The program of `epoch` has ended by itself: forget it (its job closes with it).
    pub fn ended(&mut self, epoch: u64) {
        if self.live.as_ref().is_some_and(|l| l.epoch == epoch) {
            self.close();
        }
    }

    pub fn is_live(&self) -> bool {
        self.live.is_some()
    }

    pub fn pid(&self) -> Option<u32> {
        self.live.as_ref().map(|l| l.child.id())
    }
}

impl Drop for Chats {
    fn drop(&mut self) {
        self.close();
    }
}

/// Reads up to a newline, but keeps at most MAX_LINE + 1 bytes of it (the rest of an over-long line is skipped).
fn read_line_capped(r: &mut impl BufRead, out: &mut Vec<u8>) -> std::io::Result<usize> {
    let mut total = 0;
    loop {
        let buf = r.fill_buf()?;
        if buf.is_empty() {
            return Ok(total);
        }
        let (take, done) = match buf.iter().position(|b| *b == b'\n') {
            Some(i) => (i + 1, true),
            None => (buf.len(), false),
        };
        if out.len() <= MAX_LINE {
            out.extend_from_slice(&buf[..take.min(MAX_LINE + 1 - out.len().min(MAX_LINE + 1))]);
        }
        r.consume(take);
        total += take;
        if done {
            return Ok(total);
        }
    }
}

/// A session id as the tools write them (a UUID): nothing else reaches a command line.
pub fn session_id_ok(s: &str) -> bool {
    s.len() == 36
        && s.chars()
            .enumerate()
            .all(|(i, c)| if [8, 13, 18, 23].contains(&i) { c == '-' } else { c.is_ascii_hexdigit() })
}

fn command(cli: Cli, resume: Option<&str>) -> Result<Command, String> {
    let args = match resume {
        Some(id) => format!("{} --resume {id}", cli.args()),
        None => cli.args().to_string(),
    };
    use std::os::windows::process::CommandExt;
    let through_cmd = |line: &str| {
        let mut c = Command::new(crate::agents::comspec());
        c.raw_arg(format!("/d /s /c \"{line}\""));
        c
    };
    let mut cmd = match crate::paths::env(cli.override_var()) {
        Some(line) => through_cmd(&match resume {
            Some(id) => format!("{} --resume {id}", line.to_string_lossy()),
            None => line.to_string_lossy().into_owned(),
        }),
        None => {
            let path = crate::agents::locate(cli.kind())?;
            let shown = path.to_string_lossy().into_owned();
            if crate::agents::is_batch(&shown) {
                through_cmd(&format!("\"{shown}\" {args}"))
            } else {
                let mut c = Command::new(path);
                c.raw_arg(&args);
                c
            }
        }
    };
    cmd.creation_flags(CREATE_NO_WINDOW);
    Ok(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_uuids_resume() {
        assert!(session_id_ok("11111111-2222-4333-8444-000000000001"));
        assert!(!session_id_ok("11111111-2222-4333-8444-00000000000"));
        assert!(!session_id_ok("11111111-2222-4333-8444-00000000000&"));
        assert!(!session_id_ok("--dangerously-skip-permissions-xxxxxx"));
    }

    #[test]
    fn long_lines_are_cut_and_the_next_one_read() {
        let mut data = vec![b'a'; MAX_LINE + 10];
        data.extend_from_slice(b"\n{\"ok\":1}\n");
        let mut r = BufReader::new(&data[..]);
        let mut line = Vec::new();
        assert_eq!(read_line_capped(&mut r, &mut line).unwrap(), MAX_LINE + 11);
        assert!(line.len() > MAX_LINE && line.len() <= MAX_LINE + 1);
        line.clear();
        read_line_capped(&mut r, &mut line).unwrap();
        assert_eq!(line, b"{\"ok\":1}\n");
        line.clear();
        assert_eq!(read_line_capped(&mut r, &mut line).unwrap(), 0);
    }

    #[test]
    fn a_program_talks_and_ends() {
        // node echoes each line back: a line goes out, comes back with its epoch; closing ends it.
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let mut c = Chats::default();
        let mut cmd = Command::new("node");
        cmd.args(["-e", "require('readline').createInterface({input:process.stdin}).on('line',l=>console.log(l))"]);
        let report = move |o: Out| tx.lock().unwrap().send(o).is_ok();
        let epoch = c.start_cmd(cmd, None, std::env::vars().collect(), report).unwrap();
        assert!(c.write(epoch, "{\"hello\":1}"));
        assert!(!c.write(epoch + 1, "x"), "another epoch's line is refused");
        assert!(!c.write(epoch, "two\nlines"), "one line at a time");
        match rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap() {
            Out::Line(e, l) => {
                assert_eq!(e, epoch);
                assert_eq!(l, "{\"hello\":1}");
            }
            o => panic!("{o:?}"),
        }
        c.close();
        assert!(!c.is_live());
        assert!(matches!(rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap(), Out::Exit(e, _) if e == epoch));
    }
}
