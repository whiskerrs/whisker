//! `async` bodies of Rust Hosts on the DispatcherQueue.

#![cfg(whisker_host_lib)]

use std::cell::RefCell;
use std::future::poll_fn;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::Poll;
use std::time::{Duration, Instant};

use whisker_driver::host_loop::{run_next, spawn, use_event_loop};
use whisker_windows_host_conformance::*;

thread_local!(static LOG: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) });

fn log(line: &'static str) {
    LOG.with_borrow_mut(|log| log.push(line));
}

fn turn_until(done: impl Fn() -> bool) {
    let until = Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(Instant::now() < until, "the queue did not run the body");
        // SAFETY: turns the loop of the thread that `use_event_loop` chose.
        unsafe { whisker_host_conformance_turn_event_loop() };
    }
}

#[test]
fn the_dispatcher_queue_runs_bodies_also_inside_a_loop_that_a_body_started() {
    // SAFETY: this is the only test of the process, so it stays on one thread.
    unsafe { whisker_host_conformance_use_event_loop() };
    // SAFETY: posting is allowed from any thread.
    use_event_loop(|| Box::new(|| unsafe { whisker_windows_post(run_next) }));

    spawn(Box::pin(async {
        log("dialog opens");
        turn_until(|| LOG.with_borrow(|log| log.contains(&"other")));
        log("dialog closes");
    }));
    let ready = Arc::new(AtomicBool::new(false));
    let mut started = false;
    spawn(Box::pin(async move {
        poll_fn(|context| {
            if ready.load(Ordering::SeqCst) {
                return Poll::Ready(());
            }
            if !std::mem::replace(&mut started, true) {
                let (ready, waker) = (ready.clone(), context.waker().clone());
                std::thread::spawn(move || {
                    ready.store(true, Ordering::SeqCst);
                    waker.wake();
                });
            }
            Poll::Pending
        })
        .await;
        log("other");
    }));
    assert!(LOG.with_borrow(Vec::is_empty));
    turn_until(|| LOG.with_borrow(Vec::len) == 3);
    assert_eq!(LOG.take(), ["dialog opens", "other", "dialog closes"]);
}
