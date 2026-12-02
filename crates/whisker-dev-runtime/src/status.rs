//! Process-wide Hot Reload status, for the on-screen development indicator.

use std::sync::{Arc, Mutex};

/// This app's connection to `whisker run`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DevLink {
    /// The app holds no session secret: `whisker run` did not launch it.
    NoSession,
    /// Nothing answers at the development address.
    Offline,
    /// The peer refused this app or broke the protocol.
    Rejected(String),
    /// Authenticated, and receiving patches.
    Connected,
}

/// What the development indicator shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevStatus {
    pub link: DevLink,
    /// Patches applied since the process started.
    pub patches: u64,
    /// Why the most recent patch was not applied.
    pub patch_error: Option<String>,
}

type Listener = Arc<dyn Fn(&DevStatus) + Send + Sync>;

struct State {
    status: DevStatus,
    listeners: Vec<(u64, Listener)>,
    next_listener: u64,
}

static STATE: Mutex<State> = Mutex::new(State {
    status: DevStatus {
        link: DevLink::Offline,
        patches: 0,
        patch_error: None,
    },
    listeners: Vec::new(),
    next_listener: 0,
});

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The current status.
pub fn dev_status() -> DevStatus {
    state().status.clone()
}

/// Calls `listener` on every status change, from the thread that made it,
/// until the returned watch is dropped.
pub fn watch_dev_status(listener: impl Fn(&DevStatus) + Send + Sync + 'static) -> DevStatusWatch {
    let mut state = state();
    let id = state.next_listener;
    state.next_listener += 1;
    state.listeners.push((id, Arc::new(listener)));
    DevStatusWatch(id)
}

/// Keeps a [`watch_dev_status`] listener registered.
pub struct DevStatusWatch(u64);

impl Drop for DevStatusWatch {
    fn drop(&mut self) {
        state().listeners.retain(|(id, _)| *id != self.0);
    }
}

pub(crate) fn update(change: impl FnOnce(&mut DevStatus)) {
    let (status, listeners) = {
        let mut state = state();
        let mut next = state.status.clone();
        change(&mut next);
        if next == state.status {
            return;
        }
        state.status = next.clone();
        let listeners: Vec<Listener> = state
            .listeners
            .iter()
            .map(|(_, listener)| Arc::clone(listener))
            .collect();
        (next, listeners)
    };
    // Outside the lock, so a listener may read the status or drop its watch.
    for listener in listeners {
        listener(&status);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    // One test: the status is process-wide, so parallel tests would race.
    #[test]
    fn listeners_hear_changes_until_their_watch_is_dropped() {
        let calls = Arc::new(AtomicUsize::new(0));
        let heard = Arc::clone(&calls);
        let watch = watch_dev_status(move |status| {
            if status.patch_error.as_deref() == Some("status-test") {
                heard.fetch_add(1, Ordering::SeqCst);
            }
        });

        update(|status| status.patch_error = Some("status-test".into()));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(dev_status().patch_error.as_deref(), Some("status-test"));

        update(|status| status.patch_error = Some("status-test".into()));
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "an unchanged status is silent"
        );

        drop(watch);
        update(|status| status.patch_error = None);
        update(|status| status.patch_error = Some("status-test".into()));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        update(|status| status.patch_error = None);
    }
}
