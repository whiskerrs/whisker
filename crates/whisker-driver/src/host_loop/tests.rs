use std::cell::Cell;
use std::future::poll_fn;
use std::rc::Rc;
use std::sync::atomic::AtomicUsize;

use super::*;

thread_local!(static LOG: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) });

thread_local! {
    static CONNECT_THREAD: Cell<fn() -> Notify> = const { Cell::new(connect_turns) };
    static CALLS: Arc<AtomicUsize> = Arc::default();
}

/// Gives each test thread an event loop that runs in [`run_event_loop`].
pub(crate) fn use_test_loop() {
    use_event_loop(|| CONNECT_THREAD.get()());
}

fn connect_turns() -> Notify {
    let calls = CALLS.with(Arc::clone);
    Box::new(move || {
        calls.fetch_add(1, Ordering::SeqCst);
    })
}

/// Runs what the event loop of this thread was asked to. Returns how many turns it took.
pub(crate) fn run_event_loop() -> usize {
    for turn in 0..100 {
        let calls = CALLS.with(|calls| calls.swap(0, Ordering::SeqCst));
        if calls == 0 {
            return turn;
        }
        (0..calls).for_each(|_| run_next());
    }
    panic!("the event loop never becomes idle");
}

fn log(line: &'static str) {
    LOG.with_borrow_mut(|log| log.push(line));
}

fn counting() -> (Rc<HostLoop>, Arc<AtomicUsize>) {
    let notified = Arc::new(AtomicUsize::new(0));
    let count = notified.clone();
    let host_loop = HostLoop::new(Box::new(move || {
        count.fetch_add(1, Ordering::SeqCst);
    }));
    (Rc::new(host_loop), notified)
}

/// Waits until the value is set, keeping the waker for the test.
async fn wait_for(value: Rc<Cell<bool>>, waker: Rc<RefCell<Option<Waker>>>) {
    poll_fn(|context| {
        *waker.borrow_mut() = Some(context.waker().clone());
        if value.get() {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await;
}

#[test]
fn a_body_starts_when_the_loop_calls_and_goes_on_after_a_wake_from_another_thread() {
    let (host_loop, notified) = counting();
    let (done, waker) = (Rc::<Cell<bool>>::default(), Rc::default());
    let waiting = wait_for(done.clone(), Rc::clone(&waker));
    host_loop.spawn(Box::pin(async move {
        log("start");
        waiting.await;
        log("end");
    }));
    assert!(LOG.with_borrow(Vec::is_empty));
    assert_eq!(notified.load(Ordering::SeqCst), 1);

    host_loop.run_next();
    host_loop.run_next();
    assert_eq!(LOG.take(), ["start"]);

    done.set(true);
    let waker = waker.borrow_mut().take().unwrap();
    std::thread::spawn(move || {
        waker.wake_by_ref();
        waker.wake();
    })
    .join()
    .unwrap();
    assert_eq!(notified.load(Ordering::SeqCst), 2);
    host_loop.run_next();
    assert_eq!(LOG.take(), ["end"]);
    assert!(host_loop.bodies.borrow().running.is_empty());
}

#[test]
fn a_body_that_runs_the_loop_lets_the_others_go_on() {
    let (host_loop, notified) = counting();
    let nested = Rc::clone(&host_loop);
    let mut polls = 0;
    host_loop.spawn(Box::pin(poll_fn(move |context| {
        polls += 1;
        if polls == 2 {
            log("dialog finished");
            return Poll::Ready(());
        }
        log("dialog opens");
        context.waker().wake_by_ref();
        nested.run_next();
        nested.run_next();
        log("dialog closes");
        Poll::Pending
    })));
    host_loop.spawn(Box::pin(async { log("other") }));
    host_loop.run_next();
    assert_eq!(LOG.take(), ["dialog opens", "other", "dialog closes"]);
    let before = notified.load(Ordering::SeqCst);
    assert!(before >= 4, "the woken body asked for another turn");
    host_loop.run_next();
    assert_eq!(LOG.take(), ["dialog finished"]);
}

#[test]
fn a_late_wake_of_a_finished_body_does_nothing() {
    let (host_loop, _) = counting();
    let (done, waker) = (Rc::new(Cell::new(true)), Rc::default());
    host_loop.spawn(Box::pin(wait_for(done, Rc::clone(&waker))));
    host_loop.run_next();
    let waker = waker.borrow_mut().take().unwrap();
    waker.wake();
    host_loop.run_next();
    assert!(host_loop.bodies.borrow().running.is_empty());
}

#[cfg(target_os = "macos")]
#[test]
fn the_run_loop_runs_bodies_also_inside_a_loop_that_a_body_started() {
    use std::ffi::c_void;

    unsafe extern "C" {
        static kCFRunLoopDefaultMode: *const c_void;
        fn CFRunLoopRunInMode(mode: *const c_void, seconds: f64, return_after_one: u8) -> i32;
    }
    fn turn_until(done: impl Fn() -> bool) {
        for _ in 0..200 {
            if done() {
                return;
            }
            // SAFETY: runs this thread's own run loop.
            unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.01, 1) };
        }
        panic!("the run loop did not run the body");
    }

    // The run loop calls `run_next`, which looks for the thread's own loop.
    CONNECT_THREAD.set(apple::connect);
    use_test_loop();
    let spawn = |body: Body| HOST_LOOP.with(|host_loop| host_loop.spawn(body));
    let (sender, receiver) = std::sync::mpsc::channel::<Waker>();
    let ready = Arc::new(AtomicBool::new(false));
    let set = ready.clone();
    std::thread::spawn(move || {
        let waker = receiver.recv().unwrap();
        set.store(true, Ordering::SeqCst);
        waker.wake();
    });
    spawn(Box::pin(async {
        log("dialog opens");
        turn_until(|| LOG.with_borrow(|log| log.contains(&"other")));
        log("dialog closes");
    }));
    spawn(Box::pin(async move {
        poll_fn(|context| {
            if ready.load(Ordering::SeqCst) {
                return Poll::Ready(());
            }
            let _ = sender.send(context.waker().clone());
            Poll::Pending
        })
        .await;
        log("other");
    }));
    turn_until(|| LOG.with_borrow(Vec::len) == 3);
    assert_eq!(LOG.take(), ["dialog opens", "other", "dialog closes"]);
}
