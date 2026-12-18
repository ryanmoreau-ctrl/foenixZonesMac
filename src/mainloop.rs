//! GLib-style timeout / idle helpers on top of the Cocoa run loop and GCD main queue.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU64, Ordering};

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2_foundation::{NSRunLoop, NSRunLoopCommonModes, NSTimer};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

thread_local! {
    static TIMERS: RefCell<HashMap<u64, Retained<NSTimer>>> = RefCell::new(HashMap::new());
}

/// Call `func()` every `ms` milliseconds on the main run loop while it returns `true`.
/// Returns a source id that can be passed to [`source_remove`].
pub fn timeout_add<F>(ms: u64, func: F) -> u64
where
    F: FnMut() -> bool + 'static,
{
    let sid = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let interval = (ms.max(1) as f64) / 1000.0;
    let cb = RefCell::new(func);

    let block = RcBlock::new(move |_timer: NonNull<NSTimer>| {
        let again = {
            let mut f = cb.borrow_mut();
            let call = &mut *f;
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(call)).unwrap_or(false)
        };
        if !again {
            source_remove(sid);
        }
    });

    let timer = unsafe { NSTimer::timerWithTimeInterval_repeats_block(interval, true, &block) };
    unsafe {
        NSRunLoop::mainRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
    }
    TIMERS.with(|t| {
        t.borrow_mut().insert(sid, timer);
    });
    sid
}

pub fn source_remove(sid: u64) {
    let entry = TIMERS.with(|t| t.borrow_mut().remove(&sid));
    if let Some(timer) = entry {
        timer.invalidate();
    }
}

/// Run `func()` once on the main thread, after the current event is handled.
pub fn idle_add<F>(func: F)
where
    F: FnOnce() + Send + 'static,
{
    DispatchQueue::main().exec_async(func);
}
