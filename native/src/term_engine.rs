//! One shell and its screen: mine's ConPTY (`nook::pty`) feeding alacritty_terminal's parser and grid on a thread
//! of its own, so the UI thread only draws. Output is taken in chunks (64 KB at most, 256 KB in flight: mine's
//! backpressure, so a flood stalls the reader at the pipe and Ctrl+C still gets through on the writer thread) and
//! acknowledged after parsing.
//!
//! Redraws are coalesced the way Paseo's terminal-performance.md describes: the first output after a quiet moment is
//! reported at once (a typed key's echo is not held back), a burst every 5 ms at most, and its tail when it stops.
//! Title, bell and the end of the shell are reported in order with it.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use alacritty_terminal::Term;
use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::{Config, Osc52};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::vte::ansi::{CursorShape, CursorStyle, Processor, StdSyncHandler};
use nook::pty::{Notify, Pty, PtyEvent, SpawnSpec};

/// How often a burst of output is redrawn at most.
const BURST: Duration = Duration::from_millis(5);
/// Output is parsed in slices this big, the grid's lock let go in between (painting waits for one slice at most).
const SLICE: usize = 16 * 1024;
/// Scrollback lines (mine's default `scrollback`).
pub const SCROLLBACK: usize = 10_000;

#[derive(Clone, Copy, Debug)]
pub struct Size {
    pub cols: usize,
    pub rows: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

/// What a pane hears from its shell, in the order it happened.
#[derive(Clone, Debug, PartialEq)]
pub enum Ev {
    /// The grid changed (coalesced: see the module note).
    Output,
    /// The program set its title (OSC 0/2); None when it reset it.
    Title(Option<String>),
    Bell,
    /// A program put text on the clipboard (OSC 52, when settings allow it; reading it back never is).
    Clipboard(String),
    /// The shell ended and all its output is on screen.
    Ended(u32),
}

/// The settings that shape a terminal (settings.toml's [terminal]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TermOpts {
    pub scrollback: usize,
    /// OSC 52 may write the clipboard.
    pub osc52: bool,
}

impl Default for TermOpts {
    fn default() -> Self {
        TermOpts { scrollback: SCROLLBACK, osc52: true }
    }
}

/// What ends a word for a double-click (xterm.js's wordSeparator, mine): a path (C:\Users\MINE), a URL with its
/// query, an address:port are one word.
const WORD_SEPARATORS: &str = " ()[]{}',\"`\t";

fn term_config(o: TermOpts) -> Config {
    Config {
        semantic_escape_chars: WORD_SEPARATORS.to_owned(),
        // A bar cursor unless the program asks for another (DECSCUSR), like Windows Terminal.
        default_cursor_style: CursorStyle { shape: CursorShape::Beam, blinking: false },
        scrolling_history: o.scrollback,
        osc52: if o.osc52 { Osc52::OnlyCopy } else { Osc52::Disabled },
        ..Config::default()
    }
}

pub type Sink = Arc<dyn Fn(Ev) + Send + Sync>;

/// A palette question and how to phrase its answer (alacritty's ColorRequest).
/// A reply owed to the program, in the order it asked: a fixed text (device attributes, cursor position…) or a palette
/// color (OSC 4/10/11/12, worked out once the terminal is let go). Mixed up, a TUI asking colors then device attributes
/// would read the late colors as typing.
enum ColorAsk {
    Text(String),
    Color(usize, Arc<dyn Fn(alacritty_terminal::vte::ansi::Rgb) -> String + Send + Sync>),
}

#[derive(Clone)]
pub struct Listener {
    /// Color questions, answered by the parser thread once it has let go of the terminal (they come in while it is
    /// locked, and the answer must include colors the program set: OSC 4/10/11).
    asks: Arc<Mutex<Vec<ColorAsk>>>,
    sink: Sink,
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        match event {
            // Replies go out in order after the chunk (answer_colors), colors among them.
            Event::PtyWrite(text) => self.asks.lock().unwrap().push(ColorAsk::Text(text)),
            // A program asking for a palette color (OSC 4/10/11/12 with `?`, e.g. a TUI choosing light or dark).
            Event::ColorRequest(index, format) => self.asks.lock().unwrap().push(ColorAsk::Color(index, format)),
            Event::Title(t) => (self.sink)(Ev::Title(Some(t))),
            Event::ResetTitle => (self.sink)(Ev::Title(None)),
            Event::Bell => (self.sink)(Ev::Bell),
            // Only copying is turned on (Osc52::OnlyCopy); a read (ClipboardLoad) is never answered.
            Event::ClipboardStore(_, text) => (self.sink)(Ev::Clipboard(text)),
            _ => {}
        }
    }
}

/// The terminal behind a fair lock: the parser thread taking it back the moment it lets go (a flood) cannot keep
/// painting and keys out. `lock()` has std's shape, so `.lock().unwrap()` reads the same everywhere.
pub struct TermLock(alacritty_terminal::sync::FairMutex<Term<Listener>>);

impl TermLock {
    pub fn new(t: Term<Listener>) -> TermLock {
        TermLock(alacritty_terminal::sync::FairMutex::new(t))
    }

    pub fn lock(&self) -> Result<impl std::ops::DerefMut<Target = Term<Listener>> + '_, std::convert::Infallible> {
        Ok(self.0.lock())
    }
}

/// Shells running (for the churn smoke: back to where it was once tabs close).
static LIVE: AtomicUsize = AtomicUsize::new(0);

pub fn live_engines() -> usize {
    LIVE.load(Ordering::Acquire)
}

const EXITED: u8 = 1;
const DRAINED: u8 = 2;

/// What a pane runs: a shell, or an agent started directly (its tree ends with the pane).
pub struct Launch {
    pub command_line: String,
    pub cwd: Option<PathBuf>,
    /// The program's whole environment (None: this process's).
    pub env: Option<Vec<(String, String)>>,
    pub kill_tree: bool,
}

pub struct Engine {
    pub term: Arc<TermLock>,
    /// None: a pane whose program could not start (its screen says why; Enter closes it).
    pty: Option<Arc<Pty>>,
    /// EXITED | DRAINED: the shell ended, its output is all parsed. Whichever comes second reports `Ev::Ended`.
    state: Arc<AtomicU8>,
    pub exit_code: Arc<AtomicU32>,
    /// ResizePseudoConsole calls (the divider-drag check: debounced, not one per mouse move).
    pub resizes: AtomicU32,
    /// The scrollback kept (rows past it drop off the top).
    pub scrollback: Arc<AtomicUsize>,
    /// Rows have dropped off the top of a full scrollback (the oldest row kept may continue one that is gone: a link
    /// there is not trusted). A reset clears it.
    pub evicted: Arc<AtomicBool>,
    /// When output was last parsed (agent_state's clock, ms): an agent's checks know it kept writing while hidden.
    pub last_output: Arc<AtomicU64>,
    /// Writes taken so far and when the last went in (agent_state::now_ms): whatever sends input (keys, a paste, the
    /// pipeline panel, an account move) counts, so one can tell nothing else went in meanwhile.
    pub writes: AtomicU64,
    /// 터미널 초기화 asked the parser thread to start its parser over.
    reset_parser: Arc<AtomicBool>,
    pub last_write: AtomicU64,
    /// Output chunks parsed so far (two in the same millisecond still differ; workspace/agents.rs).
    pub output_gen: Arc<AtomicU64>,
}

/// Answers the color questions that came in while parsing: the program's own color if it set one, else mine's.
fn answer_colors(asks: &Mutex<Vec<ColorAsk>>, term: &TermLock, pty: &Pty) {
    let pending: Vec<ColorAsk> = std::mem::take(&mut *asks.lock().unwrap());
    if pending.is_empty() {
        return;
    }
    let t = term.lock().unwrap();
    // One palette for all of them (a theme change in between must not mix two).
    let p = crate::colors::term();
    let mut out = Vec::new();
    for ask in pending {
        match ask {
            ColorAsk::Text(text) => out.extend_from_slice(text.as_bytes()),
            ColorAsk::Color(index, format) => {
                let rgb = t.colors()[index].unwrap_or_else(|| crate::colors::rgb_of(index, &p));
                out.extend_from_slice(format(rgb).as_bytes());
            }
        }
    }
    drop(t);
    // One write: nothing of anyone else's can land between them.
    pty.write(out);
}

/// Where the oldest row kept lives: it changes when a row drops off the top of a full scrollback (the ring of rows
/// turns), not when a line is added below or the history still grows.
fn oldest_row<T>(term: &Term<T>) -> usize {
    std::ptr::from_ref(&term.grid()[term.topmost_line()]) as usize
}

/// Sets `bit`; true when this completed EXITED | DRAINED.
fn mark(state: &AtomicU8, bit: u8) -> bool {
    let before = state.fetch_or(bit, Ordering::AcqRel);
    before & bit == 0 && (before | bit) == EXITED | DRAINED
}

impl Engine {
    /// Starts `command_line` in `cwd` with a `size` console; `sink` hears what happens (on the parser thread).
    pub fn spawn(launch: Launch, size: Size, opts: TermOpts, sink: Sink) -> std::io::Result<Engine> {
        let Launch { command_line, cwd, env, kill_tree } = launch;
        let cell: Arc<OnceLock<Arc<Pty>>> = Arc::new(OnceLock::new());
        let asks: Arc<Mutex<Vec<ColorAsk>>> = Arc::new(Mutex::new(Vec::new()));
        let config = term_config(opts);
        let listener = Listener { asks: Arc::clone(&asks), sink: Arc::clone(&sink) };
        let term = Arc::new(TermLock::new(Term::new(config, &size, listener)));
        let state = Arc::new(AtomicU8::new(0));
        let exit_code = Arc::new(AtomicU32::new(0));
        // One wake-up at most waits: more would only pile up during a flood (Astra 12/12).
        let (wake_tx, wake_rx) = mpsc::sync_channel::<()>(1);
        let notify: Notify = {
            let (state, exit_code, cell, sink) = (Arc::clone(&state), Arc::clone(&exit_code), Arc::clone(&cell), Arc::clone(&sink));
            Arc::new(move |ev| {
                if let PtyEvent::Exited(code) = ev {
                    exit_code.store(code, Ordering::Release);
                    // Marked first, then the console looked for (spawn sets it, then looks at the mark): one of the two
                    // always closes it, however the start and a quick end interleave.
                    let done = mark(&state, EXITED);
                    std::sync::atomic::fence(Ordering::SeqCst);
                    // The shell ended: close the console so the output ends and the parser thread finishes (the
                    // screen stays as it was). Same as mine's app.rs on this event.
                    if let Some(pty) = cell.get() {
                        pty.close_console();
                    }
                    if done {
                        sink(Ev::Ended(code));
                    }
                }
                let _ = wake_tx.try_send(());
            })
        };
        let spec = SpawnSpec { command_line, cwd, env, cols: size.cols as u16, rows: size.rows as u16, kill_tree };
        let pty = Arc::new(Pty::spawn(&spec, notify)?);
        let _ = cell.set(Arc::clone(&pty));
        std::sync::atomic::fence(Ordering::SeqCst);
        // A shell that ended before `spawn` returned (`exit` in the profile) missed the close above.
        if state.load(Ordering::SeqCst) & EXITED != 0 {
            pty.close_console();
        }
        let scrollback = Arc::new(AtomicUsize::new(opts.scrollback));
        let evicted = Arc::new(AtomicBool::new(false));
        let reset_parser = Arc::new(AtomicBool::new(false));
        let last_output = Arc::new(AtomicU64::new(0));
        let output_gen = Arc::new(AtomicU64::new(0));
        let started = {
            let last_output = Arc::clone(&last_output);
            let output_gen = Arc::clone(&output_gen);
            let (term, pty, asks, state, exit_code) =
                (Arc::clone(&term), Arc::clone(&pty), Arc::clone(&asks), Arc::clone(&state), Arc::clone(&exit_code));
            let (scrollback, evicted) = (Arc::clone(&scrollback), Arc::clone(&evicted));
            let reset_parser = Arc::clone(&reset_parser);
            std::thread::Builder::new().name("vt-parse".into()).spawn(move || {
                let mut parser: Processor<StdSyncHandler> = Processor::new();
                // When the grid was last reported; None while quiet (the next output is reported at once).
                let mut last: Option<Instant> = None;
                // Parsed since the last report (only then is a tail reported).
                let mut dirty = false;
                loop {
                    // A synchronized update (DEC 2026) still open, or a burst's tail not yet reported, has a deadline.
                    let tail = last.map(|t| t + BURST);
                    let deadline = match (parser.sync_timeout().sync_timeout(), tail) {
                        (Some(a), Some(b)) => Some(a.min(b)),
                        (a, b) => a.or(b),
                    };
                    let woke = match deadline {
                        Some(d) => wake_rx.recv_timeout(d.saturating_duration_since(Instant::now())),
                        None => wake_rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
                    };
                    // 터미널 초기화 since: the parser starts over before it reads anything more (a string left open would
                    // swallow what follows; a held-back update from before is dropped with it).
                    if reset_parser.swap(false, Ordering::AcqRel) {
                        parser = Processor::new();
                    }
                    match woke {
                        Err(RecvTimeoutError::Disconnected) => break,
                        Err(RecvTimeoutError::Timeout) => {
                            if parser.sync_timeout().sync_timeout().is_some_and(|d| d <= Instant::now()) {
                                parser.stop_sync(&mut *term.lock().unwrap());
                                // What the update held back is on the grid now: drawn, and its questions answered.
                                answer_colors(&asks, &term, &pty);
                                dirty = true;
                            }
                            // Quiet for a burst's length: the tail is reported and the next output goes at once.
                            if dirty || last.is_none() {
                                sink(Ev::Output);
                            }
                            dirty = false;
                            last = None;
                            continue;
                        }
                        Ok(()) => {}
                    }
                    while let Some(chunk) = pty.output.take() {
                        for slice in chunk.chunks(SLICE) {
                            let mut t = term.lock().unwrap();
                            // A full scrollback: whether this slice pushed a row off the top. One that fills it may
                            // have pushed rows off too (which cannot be told): taken as so (a link on the oldest row
                            // is then not trusted to start there).
                            let watching = !evicted.load(Ordering::Relaxed);
                            let limit = scrollback.load(Ordering::Relaxed);
                            let full = watching && t.grid().history_size() >= limit;
                            let before = full.then(|| oldest_row(&t));
                            parser.advance(&mut *t, slice);
                            if before.is_some_and(|b| b != oldest_row(&t)) || (watching && !full && t.grid().history_size() >= limit) {
                                evicted.store(true, Ordering::Release);
                            }
                            drop(t);
                        }
                        pty.output.ack(chunk.len());
                        // SeqCst with the sink's flag and the UI's check (workspace/agents.rs): output a hidden agent's
                        // sink did not report is seen by the check that re-arms it.
                        last_output.store(crate::agent_state::now_ms() as u64, Ordering::SeqCst);
                        output_gen.fetch_add(1, Ordering::SeqCst);
                        answer_colors(&asks, &term, &pty);
                        dirty = true;
                        // Leading edge at once, then once per burst interval while it keeps coming.
                        if last.is_none_or(|t| t.elapsed() >= BURST) {
                            sink(Ev::Output);
                            last = Some(Instant::now());
                            dirty = false;
                        }
                    }
                    if pty.output.is_eof() && pty.output.buffered() == 0 {
                        parser.stop_sync(&mut *term.lock().unwrap());
                        sink(Ev::Output);
                        if mark(&state, DRAINED) {
                            sink(Ev::Ended(exit_code.load(Ordering::Acquire)));
                        }
                        break;
                    }
                }
            })
        };
        // No parser: the console is shut (nothing would read it) and nothing was counted.
        if let Err(e) = started {
            pty.shutdown();
            return Err(e);
        }
        LIVE.fetch_add(1, Ordering::AcqRel);
        Ok(Engine { term, pty: Some(pty), state, exit_code, resizes: AtomicU32::new(0), scrollback, evicted, last_output, writes: AtomicU64::new(0), reset_parser, last_write: AtomicU64::new(0), output_gen })
    }

    /// A pane whose program could not start: `message` on its screen (mine's "못 열었습니다"), ended at once.
    pub fn failed(message: &str, size: Size, opts: TermOpts) -> Engine {
        let sink: Sink = Arc::new(|_| {});
        let listener = Listener { asks: Arc::new(Mutex::new(Vec::new())), sink };
        let term = Arc::new(TermLock::new(Term::new(term_config(opts), &size, listener)));
        let e = Engine {
            term,
            pty: None,
            state: Arc::new(AtomicU8::new(EXITED | DRAINED)),
            exit_code: Arc::new(AtomicU32::new(1)),
            resizes: AtomicU32::new(0),
            scrollback: Arc::new(AtomicUsize::new(opts.scrollback)),
            evicted: Arc::new(AtomicBool::new(false)),
            last_output: Arc::new(AtomicU64::new(0)),
            writes: AtomicU64::new(0),
            reset_parser: Arc::new(AtomicBool::new(false)),
            last_write: AtomicU64::new(0),
            output_gen: Arc::new(AtomicU64::new(0)),
        };
        e.print(message);
        e
    }

    /// Input for the shell. Over mine's 16 MB queue (a giant paste into a shell that does not read) it is dropped
    /// whole by `Pty::write`; that is logged rather than silent.
    /// Sends `bytes` to the program; false when they were not taken (queue full, console closed, never started).
    pub fn write(&self, bytes: &[u8]) -> bool {
        let Some(pty) = &self.pty else { return false };
        let taken = pty.write(bytes.to_vec());
        if !taken {
            crate::log(&format!("input dropped: {} bytes (queue full or console closed)", bytes.len()));
        } else {
            self.writes.fetch_add(1, Ordering::SeqCst);
            self.last_write.store(crate::agent_state::now_ms() as u64, Ordering::SeqCst);
        }
        taken
    }

    pub fn size(&self) -> (usize, usize) {
        let t = self.term.lock().unwrap();
        (t.columns(), t.screen_lines())
    }

    pub fn resize(&self, size: Size) {
        self.term.lock().unwrap().resize(size);
        if let Some(pty) = &self.pty {
            pty.resize(size.cols as u16, size.rows as u16);
        }
        self.resizes.fetch_add(1, Ordering::AcqRel);
    }

    /// The shell's process id.
    pub fn pid(&self) -> u32 {
        self.pty.as_ref().map_or(0, |p| p.pid)
    }

    /// The job the shell runs in (CPU and memory for the pane's chip).
    pub fn job(&self) -> Option<Arc<nook::procmon::Job>> {
        self.pty.as_ref().and_then(|p| p.job.clone())
    }

    pub fn exited(&self) -> bool {
        self.state.load(Ordering::Acquire) & EXITED != 0
    }

    /// Exited and all its output parsed (`Ev::Ended` has been sent).
    pub fn ended(&self) -> bool {
        self.state.load(Ordering::Acquire) == EXITED | DRAINED
    }

    /// Closes the console: the shell ends with it and the threads finish (the pane is going away).
    pub fn close(&self) {
        if let Some(pty) = &self.pty {
            pty.shutdown();
        }
    }

    /// The last `n` non-empty rows on screen, top to bottom (an agent's state is read from them).
    pub fn tail_lines(&self, n: usize) -> Vec<String> {
        let rows: Vec<String> = self.screen_text().into_iter().filter(|r| !r.trim().is_empty()).collect();
        rows[rows.len().saturating_sub(n)..].to_vec()
    }

    /// Writes `text` (VT sequences allowed) onto the screen as if the program had: the ended banner, a reset. Under the
    /// grid's lock like the parser thread; whole sequences only (this parser's state is its own).
    pub fn print(&self, text: &str) {
        let mut p: Processor<StdSyncHandler> = Processor::new();
        p.advance(&mut *self.term.lock().unwrap(), text.as_bytes());
    }

    /// New settings: the scrollback grows or shrinks, OSC 52 turns on or off.
    pub fn set_options(&self, opts: TermOpts) {
        self.scrollback.store(opts.scrollback, Ordering::Release);
        self.term.lock().unwrap().set_options(term_config(opts));
    }

    /// Starts the screen over (mine's 터미널 초기화): a full reset of the terminal, then Ctrl+L so the shell draws its
    /// prompt again.
    pub fn reset(&self) {
        self.reset_parser.store(true, Ordering::Release);
        self.print("\x1bc");
        self.evicted.store(false, Ordering::Release);
        if !self.exited() {
            self.write(b"\x0c");
        }
    }

    /// The last `n` lines up to the cursor as text (mine's 최근 출력 복사): wrapped rows joined, blank lines at both
    /// ends dropped, lines joined with CRLF.
    pub fn recent_text(&self, n: usize) -> String {
        let term = self.term.lock().unwrap();
        let grid = term.grid();
        let cols = grid.columns();
        let end = grid.cursor.point.line.0;
        let start = (end - n as i32 + 1).max(term.topmost_line().0);
        let mut lines: Vec<String> = Vec::new();
        let mut joins = false;
        for l in start..=end {
            let row = &grid[Line(l)];
            let mut s = String::with_capacity(cols);
            for c in 0..cols {
                let cell = &row[Column(c)];
                if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                    continue;
                }
                s.push(cell.c);
                if let Some(extra) = cell.zerowidth() {
                    s.extend(extra);
                }
            }
            let wraps = row[Column(cols - 1)].flags.contains(Flags::WRAPLINE);
            let s = if wraps { s } else { s.trim_end().to_owned() };
            match lines.last_mut() {
                Some(last) if joins => last.push_str(&s),
                _ => lines.push(s),
            }
            joins = wraps;
        }
        while lines.last().is_some_and(|s| s.trim().is_empty()) {
            lines.pop();
        }
        let first = lines.iter().position(|s| !s.trim().is_empty()).unwrap_or(lines.len());
        lines[first..].join("\r\n")
    }

    /// The cursor's column (the latency smoke watches it move).
    pub fn cursor_col(&self) -> usize {
        self.term.lock().unwrap().grid().cursor.point.column.0
    }

    /// The visible screen as text, one string per row (wide characters once, their spacer cell skipped).
    pub fn screen_text(&self) -> Vec<String> {
        let term = self.term.lock().unwrap();
        let grid = term.grid();
        let (rows, cols) = (grid.screen_lines(), grid.columns());
        let mut out = Vec::with_capacity(rows);
        for r in 0..rows {
            let row = &grid[Line(r as i32)];
            let mut s = String::with_capacity(cols);
            for c in 0..cols {
                let cell = &row[Column(c)];
                if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    continue;
                }
                s.push(cell.c);
                if let Some(extra) = cell.zerowidth() {
                    s.extend(extra);
                }
            }
            out.push(s.trim_end().to_owned());
        }
        out
    }

    /// The text before the cursor on its row: a shell waiting for a command shows its prompt there ("PS C:\\x> ").
    pub fn before_cursor(&self) -> String {
        let term = self.term.lock().unwrap();
        let grid = term.grid();
        let at = grid.cursor.point;
        if at.line.0 < 0 || at.line.0 as usize >= grid.screen_lines() {
            return String::new();
        }
        let row = &grid[at.line];
        let mut s = String::new();
        for c in 0..at.column.0.min(grid.columns()) {
            let cell = &row[Column(c)];
            if !cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                s.push(cell.c);
            }
        }
        s
    }

    /// Whether the prompt shows (a row ending in `>`).
    pub fn at_prompt(&self) -> bool {
        self.screen_text().iter().any(|r| r.ends_with('>'))
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // A pane that never started counted nothing.
        if let Some(pty) = &self.pty {
            pty.shutdown();
            LIVE.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::event::VoidListener;

    #[test]
    fn a_double_click_takes_a_path_or_an_address_whole() {
        use alacritty_terminal::index::{Column, Line, Point, Side};
        use alacritty_terminal::selection::{Selection, SelectionType};
        let mut term = Term::new(term_config(TermOpts::default()), &Size { cols: 60, rows: 3 }, VoidListener);
        let mut p: Processor<StdSyncHandler> = Processor::new();
        p.advance(&mut term, b"cd C:\\Users\\MINE (host:8080) 'quoted'");
        let word_at = |term: &mut Term<VoidListener>, col: usize| {
            term.selection = Some(Selection::new(SelectionType::Semantic, Point::new(Line(0), Column(col)), Side::Left));
            term.selection_to_string().unwrap_or_default()
        };
        assert_eq!(word_at(&mut term, 6), r"C:\Users\MINE");
        assert_eq!(word_at(&mut term, 20), "host:8080");
        assert_eq!(word_at(&mut term, 32), "quoted");
    }

    #[test]
    fn the_oldest_row_changes_only_when_one_drops_off() {
        // No scrollback, 3 rows: two lines fit, the fourth pushes the first off.
        let mut term = Term::new(Config { scrolling_history: 0, ..Config::default() }, &Size { cols: 10, rows: 3 }, VoidListener);
        let mut p: Processor<StdSyncHandler> = Processor::new();
        let at_start = oldest_row(&term);
        p.advance(&mut term, b"a\r\nb\r\nc");
        assert_eq!(oldest_row(&term), at_start);
        p.advance(&mut term, b"\r\nd");
        assert_ne!(oldest_row(&term), at_start);
        // A full scrollback (the engine only looks then; while it fills, the rows may move as it grows): text on
        // the last row keeps the oldest row, the next line drops it.
        let mut term = Term::new(Config { scrolling_history: 2, ..Config::default() }, &Size { cols: 10, rows: 3 }, VoidListener);
        p.advance(&mut term, b"1\r\n2\r\n3\r\n4\r\n5");
        assert_eq!(term.grid().history_size(), 2);
        let full = oldest_row(&term);
        p.advance(&mut term, b" more");
        assert_eq!(oldest_row(&term), full);
        p.advance(&mut term, b"\r\n6");
        assert_ne!(oldest_row(&term), full);
    }
}
