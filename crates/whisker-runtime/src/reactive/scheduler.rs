//! Batching / flush of pending effect re-runs.
//!
//! Signal writes don't run subscribers immediately. They append the
//! subscribers to the runtime's `pending` queue. The queue is drained
//! by [`flush`] — explicitly, at the end of an event handler, or
//! implicitly when the runtime detects it should (see
//! `request_flush`).
//!
//! ## Why batch
//!
//! Several writes in the same logical transaction (typical of an
//! event handler that updates 3 signals) should produce **one** wave
//! of effect runs, not three. Solid / Leptos call this "microtask
//! batching".

use super::error::ErrorPhase;
use super::runtime::{NodeData, NodeId};
use super::with_runtime;
use crate::window::Window;
use std::rc::Rc;

/// Safety cap on how many drain iterations [`flush`] will run before
/// logging a warning and bailing out. Each iteration processes one
/// batch of effects scheduled during the previous batch — so a healthy
/// cascade settles in a handful of iterations, and hitting the cap
/// indicates a runaway feedback loop (an effect writing a signal it
/// reads, transitively).
const FLUSH_ITERATION_CAP: usize = 256;

/// Mark `node` as needing a re-run on next flush. Called by signal
/// writes for every subscriber of the written signal.
///
/// Adding a node already in the queue is a no-op — the actual flush
/// dedups by walking the queue and checking the live runtime state
/// (a node may have been disposed between enqueue and flush).
///
/// Pings the host's request-frame callback the first time a new wave
/// of work is scheduled (transition from empty → non-empty pending),
/// so the runtime can wake out of an idle state.
pub(crate) fn schedule(node: NodeId) {
    let was_empty = with_runtime(|rt| {
        let was_empty = rt.pending.is_empty();
        if !rt.pending.contains(&node) {
            rt.pending.push(node);
        }
        was_empty
    });
    // Only nudge the host on the leading edge of a flush wave. While
    // a flush is already in progress (or there's other pending work),
    // the host is either actively running or already poked.
    if was_empty {
        crate::runtime_wake::wake_runtime();
    }
}

/// True if there is undrained reactive work (scheduled effects/computeds,
/// pending on_mount callbacks or undelivered panics) that a frame would
/// make progress on.
/// The driver's `tick()` reports busy from this, so the host keeps its
/// render loop running until the queue genuinely drains — a
/// level-triggered check, since work can be scheduled during the final
/// `renderer_flush` and an edge-triggered wake would be lost.
///
/// Deliberately counts neither `deferred` (paused-owner nodes are meant
/// to stay frozen) nor outstanding async tasks (those resume from the
/// main-loop drive, not vsync).
pub fn has_pending_work() -> bool {
    with_runtime(|rt| {
        !rt.pending.is_empty() || !rt.pending_mounts.is_empty() || !rt.failures.is_empty()
    }) || crate::anim_hook::is_animating()
}

/// Identifies the flush in progress, or the next one when none is: work
/// queued by an event handler and the flush that drains it see one value.
pub(crate) fn flush_generation() -> u64 {
    with_runtime(|rt| rt.flush_generation)
}

/// Drain the pending queue, re-running effects and computeds in the order
/// they were scheduled. Skips entries whose node has been disposed.
///
/// Reentrant: a re-running effect may itself write signals, which
/// adds more nodes to the queue. `flush` keeps draining until the
/// queue is empty.
///
/// No-op if a flush is already in progress on this thread (signals
/// written during a flush just append, and the outer flush keeps
/// going).
pub fn flush() {
    let already_flushing = with_runtime(|rt| {
        let was = rt.flushing;
        if !was {
            rt.flushing = true;
        }
        was
    });
    if already_flushing {
        return;
    }

    // A re-running effect is arbitrary user code and may panic. The
    // flag must be reset on the unwind path too, or it latches true and
    // every later `flush` early-returns — a permanently frozen UI.
    // (Safe to touch the runtime in `drop`: user code only ever runs
    // while the runtime is unborrowed.)
    struct FlushGuard;
    impl Drop for FlushGuard {
        fn drop(&mut self) {
            with_runtime(|rt| {
                rt.flushing = false;
                rt.flush_generation = rt.flush_generation.wrapping_add(1);
            });
        }
    }
    let _flush_guard = FlushGuard;

    // `take` the queue each round so signals written during a re-run
    // land in a fresh one and can't perturb the current wave's order.
    let mut iterations = 0;
    loop {
        // Delivered before the emptiness check so a boundary's own re-run
        // lands in this flush instead of waiting for a wake.
        super::error::deliver();
        let batch: Vec<NodeId> = with_runtime(|rt| std::mem::take(&mut rt.pending));
        if batch.is_empty() {
            break;
        }
        iterations += 1;
        if iterations > FLUSH_ITERATION_CAP {
            eprintln!(
                "whisker-reactive: flush exceeded {FLUSH_ITERATION_CAP} iterations; \
                 likely an effect with a self-feedback loop. Dropping {} pending nodes.",
                batch.len()
            );
            with_runtime(|rt| rt.pending.clear());
            break;
        }
        for node in batch {
            run_node_if_alive(node);
        }
    }
}

/// Re-run the compute closure for an effect or computed, if it's still
/// alive in the arena. Sets up dependency tracking and owner-stack
/// scoping around the call.
///
/// The compute closure itself is held as `Rc<RefCell<dyn FnMut()>>` so
/// we can clone the handle out of the runtime in a short borrow, drop
/// the borrow, and then invoke the closure — that way the closure
/// body is free to re-enter the runtime to read/write signals.
///
/// **Owner-stack handling**: the effect's owning [`Owner`] is pushed
/// onto `owner_stack` before the closure runs and popped after. This
/// way any reactive primitives or component mounts the closure
/// creates (e.g. children of a `Show` / `For` that re-mount on dep
/// change) become *children of the effect's owner* — same as on the
/// initial run — instead of leaking into whatever owner happened to
/// be current at flush time.
fn run_node_if_alive(node: NodeId) {
    let prep = with_runtime(|rt| {
        let n = rt.nodes.get(node)?;
        let owner = n.owner;
        if rt.owners.get(owner).is_none_or(|scope| scope.closing) {
            return None;
        }
        // Signal nodes have no compute, so the paused-owner gate below
        // only concerns Effect / Computed.
        let (compute, phase) = match &n.data {
            NodeData::Effect { compute } => (compute.clone(), ErrorPhase::Effect),
            NodeData::Computed { compute, .. } => (compute.clone(), ErrorPhase::Computed),
            NodeData::Signal { .. } => return None,
        };
        let (paused, is_elsewhere) = rt.owners.get(owner).map_or((false, false), |scope| {
            (scope.paused, !Rc::ptr_eq(&scope.window, &rt.window))
        });
        if paused {
            if !rt.deferred.contains(&node) {
                rt.deferred.push(node);
            }
            return None;
        }
        // Detach from existing arena sources before re-tracking.
        let sources: Vec<_> = rt.nodes.get(node)?.sources.iter().copied().collect();
        for src in sources {
            if let Some(src_node) = rt.nodes.get_mut(src) {
                src_node.subscribers.remove(&node);
            }
        }
        if let Some(n) = rt.nodes.get_mut(node) {
            n.sources.clear();
        }
        // Taken out here so `unsubscribe` runs below with the runtime
        // borrow dropped — those callees re-enter it.
        let arc_sources = rt
            .nodes
            .get_mut(node)
            .map(|n| std::mem::take(&mut n.arc_sources))
            .unwrap_or_default();
        rt.current_tracker = Some(node);
        rt.owner_stack.push(owner);
        let before = is_elsewhere.then(|| rt.enter_window_of(owner)).flatten();
        Some((compute, phase, owner, arc_sources, before))
    });

    let Some((compute, phase, owner, arc_sources, before)) = prep else {
        return;
    };

    // Drop the old Arc subscriptions so a stale one can't outlast the
    // dependency; the compute body re-registers whatever it still reads.
    for arc_src in arc_sources {
        arc_src.unsubscribe(node);
    }

    // A panicking compute body must not leave `current_tracker` on a
    // disposed node and a stale owner on `owner_stack` — that corrupts
    // dependency tracking and owner scoping for every later reactive
    // operation.
    struct RunGuard(Option<Rc<Window>>);
    impl Drop for RunGuard {
        fn drop(&mut self) {
            with_runtime(|rt| {
                rt.owner_stack.pop();
                rt.current_tracker = None;
                if let Some(window) = self.0.take() {
                    rt.window = window;
                }
            });
        }
    }
    let _execution = crate::lifetime::Execution::enter();
    let _run_guard = RunGuard(before);

    // The runtime is unborrowed here, so the compute body is free to
    // enter `with_runtime`.
    super::error::catch(Some(owner), phase, || {
        let mut borrow = compute.borrow_mut();
        (*borrow)();
    });
}
