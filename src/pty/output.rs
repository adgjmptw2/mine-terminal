//! Output buffer between a PTY reader thread and the UI thread, with end-to-end backpressure.
//!
//! The reader appends what ConPTY produced; the UI thread takes it in chunks and posts them to the webview.
//! Bytes the webview has not yet acknowledged (`in_flight`) count against the same budget as bytes still
//! buffered, so a flood (`Get-ChildItem -Recurse`, `cat big.log`) stalls the reader at the pipe instead of
//! growing memory or freezing the page. Ctrl+C still gets through: input travels on a separate writer thread.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};

/// Buffered + unacknowledged bytes at which the reader waits.
pub const HIGH_WATER: usize = 256 * 1024;
/// The UI thread posts more only while fewer bytes than this are unacknowledged.
pub const POST_LIMIT: usize = 128 * 1024;
/// Largest single post.
pub const MAX_CHUNK: usize = 64 * 1024;

#[derive(Default)]
pub struct Output {
    buf: Mutex<Vec<u8>>,
    room: Condvar,
    in_flight: AtomicUsize,
    /// A wake-up is already on its way to the UI thread; the reader need not send another.
    wake_pending: AtomicBool,
    /// Nobody will read further output (tab closing): the reader drops data instead of waiting.
    discard: AtomicBool,
    eof: AtomicBool,
}

impl Output {
    /// Reader side: add bytes, waiting while the budget is used up. Returns true if the caller must wake the
    /// UI thread (no wake-up was pending).
    pub fn push(&self, bytes: &[u8]) -> bool {
        let mut buf = self.buf.lock().unwrap();
        loop {
            if self.discard.load(Ordering::Acquire) {
                return false;
            }
            if buf.len() + self.in_flight.load(Ordering::Acquire) < HIGH_WATER {
                break;
            }
            buf = self.room.wait(buf).unwrap();
        }
        buf.extend_from_slice(bytes);
        drop(buf);
        !self.wake_pending.swap(true, Ordering::AcqRel)
    }

    /// Reader side: the pipe closed. Returns true if the caller must wake the UI thread.
    pub fn finish(&self) -> bool {
        self.eof.store(true, Ordering::Release);
        !self.wake_pending.swap(true, Ordering::AcqRel)
    }

    /// UI side: the next chunk to post, if the webview has room for it. Counts it as in flight.
    pub fn take(&self) -> Option<Vec<u8>> {
        // Clear the flag before looking, so bytes pushed after this point always bring a fresh wake-up.
        self.wake_pending.store(false, Ordering::Release);
        if self.in_flight.load(Ordering::Acquire) >= POST_LIMIT {
            return None;
        }
        let mut buf = self.buf.lock().unwrap();
        if buf.is_empty() {
            return None;
        }
        let n = buf.len().min(MAX_CHUNK);
        let chunk: Vec<u8> = buf.drain(..n).collect();
        self.in_flight.fetch_add(n, Ordering::AcqRel);
        drop(buf);
        self.room.notify_all();
        Some(chunk)
    }

    /// UI side: the webview finished writing `n` bytes.
    pub fn ack(&self, n: usize) {
        let _ = self.in_flight.try_update(Ordering::AcqRel, Ordering::Acquire, |v| Some(v.saturating_sub(n)));
        self.room.notify_all();
    }

    /// Stop holding output for the webview: wake a waiting reader and let it drop what it reads from now on.
    pub fn discard(&self) {
        self.discard.store(true, Ordering::Release);
        self.buf.lock().unwrap().clear();
        self.room.notify_all();
    }

    pub fn is_eof(&self) -> bool {
        self.eof.load(Ordering::Acquire)
    }

    pub fn in_flight(&self) -> usize {
        self.in_flight.load(Ordering::Acquire)
    }

    pub fn buffered(&self) -> usize {
        self.buf.lock().unwrap().len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::Duration;

    #[test]
    fn first_push_wakes_later_pushes_do_not_until_taken() {
        let o = Output::default();
        assert!(o.push(b"a"));
        assert!(!o.push(b"b"));
        assert_eq!(o.take().unwrap(), b"ab");
        assert!(o.push(b"c"), "after take, the next push must wake again");
    }

    #[test]
    fn take_respects_post_limit_and_chunk_size() {
        let o = Output::default();
        o.push(&vec![1u8; MAX_CHUNK + 10]);
        assert_eq!(o.take().unwrap().len(), MAX_CHUNK);
        assert_eq!(o.take().unwrap().len(), 10);
        assert_eq!(o.in_flight(), MAX_CHUNK + 10);
        o.push(&vec![2u8; POST_LIMIT]);
        // in flight is already past POST_LIMIT? MAX_CHUNK + 10 < POST_LIMIT, so one more chunk goes out.
        assert!(o.take().is_some());
        assert!(o.in_flight() >= POST_LIMIT);
        assert!(o.take().is_none(), "nothing more until the webview acknowledges");
        o.ack(o.in_flight());
        assert!(o.take().is_some());
    }

    #[test]
    fn reader_waits_at_high_water_and_resumes_on_ack() {
        // The reader waits once buffered + in-flight bytes reach the high-water mark (one read may overshoot it).
        let o = Arc::new(Output::default());
        o.push(&vec![0u8; HIGH_WATER]);
        let r = Arc::clone(&o);
        let t = std::thread::spawn(move || r.push(&[9u8; 4096]));
        std::thread::sleep(Duration::from_millis(50));
        assert!(!t.is_finished(), "reader must wait while the budget is used up");
        let mut taken = 0;
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while !t.is_finished() && std::time::Instant::now() < deadline {
            match o.take() {
                Some(c) => {
                    taken += c.len();
                    o.ack(c.len());
                }
                None => std::thread::sleep(Duration::from_millis(1)),
            }
        }
        t.join().unwrap();
        while let Some(c) = o.take() {
            taken += c.len();
            o.ack(c.len());
        }
        assert_eq!(taken, HIGH_WATER + 4096, "nothing lost, nothing duplicated");
    }

    #[test]
    fn discard_releases_a_waiting_reader() {
        let o = Arc::new(Output::default());
        o.push(&vec![0u8; HIGH_WATER]);
        let r = Arc::clone(&o);
        let t = std::thread::spawn(move || r.push(b"x"));
        std::thread::sleep(Duration::from_millis(30));
        o.discard();
        assert!(!t.join().unwrap());
        assert_eq!(o.buffered(), 0);
    }

    #[test]
    fn ack_never_underflows() {
        let o = Output::default();
        o.ack(100);
        assert_eq!(o.in_flight(), 0);
    }
}
