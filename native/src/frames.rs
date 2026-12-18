//! Frame timing for the stream smoke: the time spent painting terminal grids in each frame, and the gaps between
//! frames, sampled only while a smoke asks (nothing is kept otherwise).

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use gpui::Window;

thread_local! {
    static ON: Cell<bool> = const { Cell::new(false) };
    static PAINT: Cell<Duration> = const { Cell::new(Duration::ZERO) };
    static LAST: Cell<Option<Instant>> = const { Cell::new(None) };
    /// (paint work in the frame, gap since the frame before), in ms.
    static SAMPLES: RefCell<Vec<(f64, f64)>> = const { RefCell::new(Vec::new()) };
}

/// A grid painted for `d` (summed per frame).
pub fn add_paint(d: Duration) {
    if ON.with(Cell::get) {
        PAINT.with(|p| p.set(p.get() + d));
    }
}

/// Starts sampling every frame of `window` (each sample asks for the next frame, so frames keep coming).
pub fn start(window: &Window) {
    ON.with(|o| o.set(true));
    PAINT.with(|p| p.set(Duration::ZERO));
    LAST.with(|l| l.set(None));
    SAMPLES.with(|s| s.borrow_mut().clear());
    sample_next(window);
}

fn sample_next(window: &Window) {
    window.on_next_frame(|window, _| {
        if !ON.with(Cell::get) {
            return;
        }
        let now = Instant::now();
        let work = PAINT.with(|p| p.replace(Duration::ZERO)).as_secs_f64() * 1000.;
        if let Some(prev) = LAST.with(|l| l.replace(Some(now))) {
            SAMPLES.with(|s| s.borrow_mut().push((work, (now - prev).as_secs_f64() * 1000.)));
        }
        sample_next(window);
    });
}

/// Stops sampling: (p95 paint ms over frames that painted, max gap ms, frames).
pub fn stop() -> (f64, f64, usize) {
    ON.with(|o| o.set(false));
    let samples = SAMPLES.with(|s| std::mem::take(&mut *s.borrow_mut()));
    let mut work: Vec<f64> = samples.iter().map(|s| s.0).filter(|w| *w > 0.).collect();
    work.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let p95 = work.get(((work.len() as f64 * 0.95).ceil() as usize).saturating_sub(1)).copied().unwrap_or(0.);
    let max_gap = samples.iter().map(|s| s.1).fold(0., f64::max);
    (p95, max_gap, samples.len())
}
