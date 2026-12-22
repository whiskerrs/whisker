//! Unit tests for `resource_sync` + the async `resource()`.
//!
//! `resource()` polls its `async` fetcher on the runtime's task pool
//! ([`crate::task`]); tests drive the pool with
//! [`crate::task::run_until_stalled`] to make the async path
//! observable without needing an active main-thread dispatcher (for
//! purely-async fetchers; `spawn_blocking`-using fetchers do require
//! the dispatcher and are exercised in `task::tests`).

use crate::reactive::RwSignal;
use crate::reactive::{__reset_for_tests, Owner, ResourceState, flush, resource, resource_sync};
use crate::task;

fn with_test_owner<R>(f: impl FnOnce() -> R) -> R {
    let runtime = crate::RuntimeContext::new(crate::RuntimeWakeHandle::new(|| {}));
    runtime.enter(|| {
        __reset_for_tests();
        task::__reset_for_tests();
        let owner = Owner::new(None);
        owner.with(f)
    })
}

#[test]
fn resource_sync_ready_state_for_ok_fetch() {
    with_test_owner(|| {
        let r = resource_sync(|| Ok::<_, String>(42_i32));
        assert!(matches!(r.state(), ResourceState::Ready(42)));
        assert_eq!(r.get(), Some(42));
        assert!(!r.loading());
        assert!(r.error().is_none());
    });
}

#[test]
fn resource_sync_error_state_for_err_fetch() {
    with_test_owner(|| {
        let r = resource_sync(|| Err::<i32, _>("oops".to_string()));
        assert!(matches!(r.state(), ResourceState::Error(_)));
        assert_eq!(r.get(), None);
        assert!(!r.loading());
        assert_eq!(r.error().as_deref(), Some("oops"));
    });
}

#[test]
fn async_resource_starts_in_loading_state() {
    // resource() returns before the fetcher's future has had a
    // chance to be polled — the state must be Loading at call
    // time regardless of how short the fetcher is.
    with_test_owner(|| {
        let r = resource::<i32, _, _>(|| async { Ok(7) });
        assert!(r.loading());
        assert!(matches!(r.state(), ResourceState::Loading));
        assert_eq!(r.get(), None);
        assert!(r.error().is_none());
    });
}

#[test]
fn async_resource_transitions_to_ready_after_tick() {
    // After one `run_until_stalled`, a fetcher whose future
    // resolves on first poll should have written its value.
    with_test_owner(|| {
        let r = resource::<i32, _, _>(|| async { Ok(99) });
        task::run_until_stalled();
        assert!(matches!(r.state(), ResourceState::Ready(99)));
        assert_eq!(r.get(), Some(99));
        assert!(!r.loading());
    });
}

#[test]
fn async_resource_transitions_to_error_on_err_result() {
    with_test_owner(|| {
        let r = resource::<i32, _, _>(|| async { Err("boom".to_string()) });
        task::run_until_stalled();
        assert!(matches!(r.state(), ResourceState::Error(_)));
        assert_eq!(r.error().as_deref(), Some("boom"));
        assert!(!r.loading());
    });
}

#[test]
fn async_resource_with_pending_future_stays_loading() {
    // Fetcher whose future returns Pending on first poll without
    // ever waking — resource should still be in Loading state
    // after run_until_stalled.
    use std::pin::Pin;
    use std::task::{Context, Poll};

    struct NeverReady;
    impl std::future::Future for NeverReady {
        type Output = Result<i32, String>;
        fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Self::Output> {
            Poll::Pending
        }
    }

    with_test_owner(|| {
        let r = resource::<i32, _, _>(|| NeverReady);
        task::run_until_stalled();
        assert!(r.loading(), "never-ready future must keep resource Loading");
    });
}

#[test]
fn async_resource_multi_step_future_completes_within_one_tick() {
    // Future that yields once before resolving — single
    // `run_until_stalled` should drive both polls because the
    // first wake re-schedules immediately.
    use std::pin::Pin;
    use std::task::{Context, Poll};

    struct OneYield(bool);
    impl std::future::Future for OneYield {
        type Output = Result<i32, String>;
        fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
            if !self.0 {
                self.0 = true;
                cx.waker().wake_by_ref();
                Poll::Pending
            } else {
                Poll::Ready(Ok(123))
            }
        }
    }

    with_test_owner(|| {
        let r = resource::<i32, _, _>(|| OneYield(false));
        task::run_until_stalled();
        assert_eq!(r.get(), Some(123));
    });
}

#[test]
fn async_resource_tracks_signal_read_in_sync_prefix_and_refetches() {
    // (a) Sync-prefix tracking: the fetcher reads `query` BEFORE its
    // `.await`, deriving the fetched value from it. Changing `query`
    // must re-run the fetcher and update the resource with the new
    // value. This is the canonical search-box repro.
    with_test_owner(|| {
        let query = RwSignal::new(String::new());
        let r = resource::<String, _, _>(move || {
            // Synchronous read of `query` — registers as a dependency
            // of the resource's driving effect.
            let q = query.get();
            async move {
                if q.trim().is_empty() {
                    Ok(String::new())
                } else {
                    // A trivial "fetch": echo the query back uppercased.
                    Ok(q.to_uppercase())
                }
            }
        });

        // Initial fetch: empty query → empty result.
        task::run_until_stalled();
        assert_eq!(r.get().as_deref(), Some(""));

        // Change the tracked signal → effect re-runs → fetcher re-fires.
        query.set("Slime".to_string());
        flush(); // drain the effect re-run (spawns the new fetch)
        task::run_until_stalled(); // drive the new fetch to completion
        assert_eq!(
            r.get().as_deref(),
            Some("SLIME"),
            "resource must re-fetch with the new query after sync-prefix read changes"
        );

        // And again, to prove it keeps tracking across re-runs.
        query.set("Goo".to_string());
        flush();
        task::run_until_stalled();
        assert_eq!(r.get().as_deref(), Some("GOO"));
    });
}

#[test]
fn async_resource_tracks_signal_read_after_await_and_refetches() {
    // (b) After-await tracking: the fetcher first `.await`s a future
    // that is Pending on its first poll (a real suspension), and only
    // AFTER resuming reads `multiplier`. The signal read therefore
    // happens while the future is being polled outside the scheduler
    // run — it is the per-poll `with_observer` re-install that makes it
    // a tracked dependency. Changing `multiplier` must re-fetch.
    use std::pin::Pin;
    use std::task::{Context, Poll};

    // Ready-on-second-poll future, forcing a suspension before the read.
    struct OneYield(bool);
    impl std::future::Future for OneYield {
        type Output = ();
        fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
            if !self.0 {
                self.0 = true;
                cx.waker().wake_by_ref();
                Poll::Pending
            } else {
                Poll::Ready(())
            }
        }
    }

    with_test_owner(|| {
        let multiplier = RwSignal::new(2_i32);
        let r = resource::<i32, _, _>(move || async move {
            // Suspend FIRST — the `multiplier` read below happens after
            // a real `.await` point, outside any scheduler run.
            OneYield(false).await;
            let m = multiplier.get();
            Ok(m * 10)
        });

        task::run_until_stalled();
        assert_eq!(
            r.get(),
            Some(20),
            "first fetch should suspend, resume, read multiplier=2 → 20"
        );

        // Change the post-await-tracked signal → must re-fetch.
        multiplier.set(5);
        flush();
        task::run_until_stalled();
        assert_eq!(
            r.get(),
            Some(50),
            "resource must track a signal read AFTER an .await and re-fetch on change"
        );
    });
}

#[test]
fn async_resource_returns_to_loading_during_refetch() {
    // A re-fetch whose future suspends should leave the resource in
    // Loading until the new run resolves (not stuck on the old value).
    use std::pin::Pin;
    use std::task::{Context, Poll};

    struct OneYield(bool);
    impl std::future::Future for OneYield {
        type Output = ();
        fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
            if !self.0 {
                self.0 = true;
                cx.waker().wake_by_ref();
                Poll::Pending
            } else {
                Poll::Ready(())
            }
        }
    }

    with_test_owner(|| {
        let n = RwSignal::new(1_i32);
        let r = resource::<i32, _, _>(move || {
            let v = n.get();
            async move {
                OneYield(false).await;
                Ok(v)
            }
        });
        task::run_until_stalled();
        assert_eq!(r.get(), Some(1));

        // Re-run the effect (spawns a new, suspending fetch) but do NOT
        // drive the pool yet. The untracked Loading reset should be
        // visible immediately after flush.
        n.set(2);
        flush();
        assert!(
            r.loading(),
            "resource should be Loading during an in-flight re-fetch"
        );
        task::run_until_stalled();
        assert_eq!(r.get(), Some(2));
    });
}

/// A reactive resource whose fetcher reads a signal AND does blocking IO
/// via `spawn_blocking` must still land its result after the tracked
/// signal changes.
///
/// ## What makes this hard
///
/// The Host render loop pauses whenever a drive reports idle and resumes only
/// on a frame request. A `spawn_blocking` result arrives through the awaiting
/// task's waker, which must wake the Host even while vsync is parked.
///
/// ## How the harness models the worker→main-thread post
///
/// The worker wakes the stored task waker. The callback records a pending Host
/// drive, and the test thread consumes it before polling thread-local state.
#[cfg(not(target_arch = "wasm32"))]
mod cross_thread_wake {
    use super::*;
    use crate::task::spawn_blocking;
    use std::ffi::c_void;
    use std::sync::MutexGuard;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    fn lock<'a>() -> MutexGuard<'a, ()> {
        crate::runtime_wake::host_test_lock()
    }

    /// A `(callback, user_data)` pair the dispatcher posted to the main
    /// thread. `user_data` is a raw `*mut c_void`; the host loop drains
    /// this on the test thread and invokes `callback(user_data)` — the
    /// trampoline — there.
    static DRIVE_REQUESTED: AtomicBool = AtomicBool::new(false);

    extern "C" fn request_frame(_: *mut c_void) {
        DRIVE_REQUESTED.store(true, Ordering::Release);
    }

    fn install_host() {
        DRIVE_REQUESTED.store(false, Ordering::Release);
        crate::runtime_wake::set_request_frame_callback(Some(request_frame), std::ptr::null_mut());
    }

    fn reset_host() {
        crate::runtime_wake::__reset_for_tests();
        DRIVE_REQUESTED.store(false, Ordering::Release);
    }

    /// Drain every queued main-thread post on the TEST thread, invoking
    /// each trampoline (which fires the drive callback). Returns true if
    /// any post was drained — i.e. the main run loop did work this
    /// iteration. Models the OS servicing the main-loop queue even while
    /// the vsync loop is paused.
    fn drive_if_requested() -> bool {
        if DRIVE_REQUESTED.swap(false, Ordering::AcqRel) {
            tick();
            true
        } else {
            false
        }
    }

    /// One "frame": reactive flush, task-pool drain, a SECOND reactive
    /// flush (to surface signal writes made by tasks that resolved
    /// during the drain), then the idle/busy verdict — `true` == idle ==
    /// "host may pause".
    ///
    /// The verdict is purely `!dispatch_pending`, with no busy-tick, so
    /// a parked fetch does NOT keep it busy. Modelled as: a frame always
    /// completes its dispatched work synchronously.
    fn tick() -> bool {
        flush();
        task::run_until_stalled();
        flush();
        true // dispatch completed; idle. NO `!has_pending_tasks()`.
    }

    /// Drive the host loop until `done()` or the deadline.
    ///
    /// Models the real render loop: tick once; on idle the vsync loop
    /// "pauses" (stops ticking). Worker completions resume it only through the
    /// any-thread Host wake callback.
    fn drive_until(mut done: impl FnMut() -> bool) {
        // 2s is ample margin over the worker sleeps (15–40ms); a broken
        // main-loop drive burns the whole deadline instead.
        let deadline = Instant::now() + Duration::from_secs(2);

        // The vsync side ticks ONLY while busy. The moment it reports
        // idle it "pauses" and is never ticked again from here — exactly
        // as the host pauses CADisplayLink / Choreographer — so from
        // that point only a drained main-thread post can advance the
        // runtime. That is what isolates the behaviour under test.
        let mut vsync_idle = false;
        while !done() && Instant::now() < deadline {
            if !vsync_idle {
                // Vsync loop is running: tick frames until it idles. The
                // worker's blocking sleep means the fetch is still
                // Pending here, so this idles after kicking the fetch.
                vsync_idle = tick();
                std::thread::sleep(Duration::from_millis(1));
            } else {
                // Vsync paused. Service only a Host-posted drive request.
                drive_if_requested();
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }

    #[test]
    fn reactive_resource_reading_signal_with_spawn_blocking_completes_after_refetch() {
        let runtime = crate::RuntimeContext::new(crate::RuntimeWakeHandle::new(|| {
            DRIVE_REQUESTED.store(true, Ordering::Release)
        }));
        runtime.enter(|| {
            use std::cell::Cell;
            use std::rc::Rc;

            let _g = lock();
            __reset_for_tests();
            task::__reset_for_tests();
            install_host();

            let runs = Rc::new(Cell::new(0u32));
            let runs_for_fetcher = runs.clone();

            let owner = Owner::new(None);
            owner.with(|| {
                let query = RwSignal::new(1_i32);
                let r = resource::<i32, _, _>(move || {
                    runs_for_fetcher.set(runs_for_fetcher.get() + 1);
                    // Sync-prefix read of the tracked signal (the canonical
                    // "fetch keyed by a signal" pattern).
                    let q = query.get();
                    async move {
                        // Blocking IO offloaded to a worker thread, result
                        // marshaled back through the host wake callback. A small
                        // sleep makes the worker outlive the spawning frame
                        // so the cross-thread wake (not an inline poll) is
                        // what resumes the fetch — as on device.
                        let v = spawn_blocking(move || {
                            std::thread::sleep(Duration::from_millis(15));
                            q * 10
                        })
                        .await
                        .unwrap();
                        Ok::<i32, String>(v)
                    }
                });

                // A consuming effect, as a component's render would have: it
                // reads the resource state, so each commit (`state.set`)
                // schedules a re-run on the trailing flush.
                let seen = Rc::new(Cell::new(0i32));
                let seen_for_effect = seen.clone();
                crate::reactive::effect::effect(move || {
                    if let ResourceState::Ready(v) = r.state() {
                        seen_for_effect.set(v);
                    }
                });

                // Drive the INITIAL fetch to completion.
                drive_until(|| !r.loading());
                assert_eq!(
                    r.get(),
                    Some(10),
                    "initial reactive+spawn_blocking fetch must complete (query=1 → 10)"
                );

                // Deliberately no inline flush: let the tick loop pick up
                // the frame request the write's wake made, as the host does.
                query.set(7);

                // Drive the RE-FETCH to completion — the case where loading
                // flips true but the result never arrives.
                drive_until(|| matches!(r.state(), ResourceState::Ready(70)));
                assert_eq!(
                    r.get(),
                    Some(70),
                    "reactive resource + spawn_blocking must finish the re-fetch \
                 after the tracked signal changes (query=7 → 70), not stay Loading"
                );
                assert_eq!(
                    runs.get(),
                    2,
                    "fetcher must run exactly twice (initial + one re-fetch); a \
                 spurious extra run would bump the generation and abandon the \
                 in-flight fetch"
                );
                assert_eq!(seen.get(), 70, "consumer effect observed the final value");
            });

            owner.dispose();
            reset_host();
        });
    }

    /// After-`.await` variant: the tracked signal is read AFTER the
    /// `spawn_blocking().await` resumes, so the read happens during a
    /// cross-thread-woken poll, inside `with_observer`.
    #[test]
    fn reactive_resource_signal_read_after_spawn_blocking_await_refetches() {
        let runtime = crate::RuntimeContext::new(crate::RuntimeWakeHandle::new(|| {
            DRIVE_REQUESTED.store(true, Ordering::Release)
        }));
        runtime.enter(|| {
            let _g = lock();
            __reset_for_tests();
            task::__reset_for_tests();
            install_host();

            let owner = Owner::new(None);
            owner.with(|| {
                let multiplier = RwSignal::new(2_i32);
                let r = resource::<i32, _, _>(move || async move {
                    // Blocking IO FIRST (a real cross-thread suspension),
                    // then read the tracked signal AFTER resuming.
                    let base = spawn_blocking(|| {
                        std::thread::sleep(Duration::from_millis(15));
                        10_i32
                    })
                    .await
                    .unwrap();
                    let m = multiplier.get();
                    Ok::<i32, String>(base * m)
                });

                drive_until(|| !r.loading());
                assert_eq!(r.get(), Some(20), "initial: 10 * multiplier(2) = 20");

                multiplier.set(5);
                drive_until(|| matches!(r.state(), ResourceState::Ready(50)));
                assert_eq!(
                    r.get(),
                    Some(50),
                    "after-await tracked read + spawn_blocking must re-fetch (10*5=50)"
                );
            });

            owner.dispose();
            reset_host();
        });
    }

    /// Overlapping re-fetch: the tracked signal changes WHILE the first
    /// fetch's worker is still in flight. This leaves a stale (gen-1)
    /// ScopedFetch in the pool that must be abandoned, and a fresh
    /// (gen-2) ScopedFetch that must run to completion. The stale task's
    /// cross-thread wake arrives later and must not tangle with the live
    /// one.
    #[test]
    fn reactive_resource_overlapping_refetch_completes_latest() {
        let runtime = crate::RuntimeContext::new(crate::RuntimeWakeHandle::new(|| {
            DRIVE_REQUESTED.store(true, Ordering::Release)
        }));
        runtime.enter(|| {
            use std::cell::Cell;
            use std::rc::Rc;

            let _g = lock();
            __reset_for_tests();
            task::__reset_for_tests();
            install_host();

            let owner = Owner::new(None);
            owner.with(|| {
                let query = RwSignal::new(1_i32);
                let r = resource::<i32, _, _>(move || {
                    let q = query.get();
                    async move {
                        let v = spawn_blocking(move || {
                            // Long enough that the second change lands while
                            // this worker is still asleep.
                            std::thread::sleep(Duration::from_millis(40));
                            q * 10
                        })
                        .await
                        .unwrap();
                        Ok::<i32, String>(v)
                    }
                });

                let seen = Rc::new(Cell::new(0i32));
                let seen_for_effect = seen.clone();
                crate::reactive::effect::effect(move || {
                    if let ResourceState::Ready(v) = r.state() {
                        seen_for_effect.set(v);
                    }
                });

                // Kick the first fetch (do NOT wait for it).
                tick();
                assert!(r.loading());

                // Change the signal while the first worker is still asleep.
                query.set(7);

                // Drive to the LATEST result.
                drive_until(|| matches!(r.state(), ResourceState::Ready(70)));
                assert_eq!(
                    r.get(),
                    Some(70),
                    "overlapping re-fetch must settle on the latest query (7 → 70), \
                 not hang in Loading"
                );
            });

            owner.dispose();
            reset_host();
        });
    }
}

#[test]
fn resource_state_helpers_match_active_branch() {
    let loading: ResourceState<i32> = ResourceState::Loading;
    assert!(loading.is_loading());
    assert!(!loading.is_ready());
    assert!(!loading.is_error());

    let ready: ResourceState<i32> = ResourceState::Ready(1);
    assert!(!ready.is_loading());
    assert!(ready.is_ready());
    assert!(!ready.is_error());

    let err: ResourceState<i32> = ResourceState::Error("x".into());
    assert!(!err.is_loading());
    assert!(!err.is_ready());
    assert!(err.is_error());
}
