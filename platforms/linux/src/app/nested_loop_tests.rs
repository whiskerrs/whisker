//! A handler that runs the GTK main loop before it returns, as a modal dialog does.

use std::time::{Duration, Instant};

use whisker::prelude::*;
use whisker_protocol::{InputEventKind, InputPoint, PointerId, PointerInput, PointerKind};

use super::*;
use crate::window::{frontmost_window, request_view_frame};

const TAPPED: InputPoint = InputPoint { x: 10.0, y: 10.0 };

thread_local!(static LOG: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) });

fn log(line: &'static str) {
    LOG.with_borrow_mut(|log| log.push(line));
}

fn tap() {
    for (kind, buttons) in [
        (InputEventKind::PointerDown, 1),
        (InputEventKind::PointerUp, 0),
    ] {
        let pointer = PointerInput {
            id: PointerId::new(1).unwrap(),
            kind: PointerKind::Mouse,
            position: TAPPED,
            buttons,
            changed_button: 0,
        };
        frontmost_window()
            .unwrap()
            .dispatch_pointer(kind, pointer, 1.0)
            .unwrap();
    }
}

#[component]
fn blocking_app() -> Element {
    let taps = RwSignal::new(0);
    render! {
        View(
            style: css!(width: percent(100), height: percent(100)),
            on_tap: move |_| {
                log("tap");
                taps.set(taps.get_untracked() + 1);
                if taps.get_untracked() == 1 {
                    run_dialog();
                }
            },
        )
    }
}

fn run_dialog() {
    log("dialog opens");
    request_view_frame(|_| {
        log("frame");
        gio::Application::default().unwrap().quit();
    });
    tap();
    let caught = frontmost_window()
        .unwrap()
        .dispatch_wheel(TAPPED, [0.0, 10.0], false, 1.0);
    assert!(!caught.unwrap());
    let until = Instant::now() + Duration::from_millis(300);
    while Instant::now() < until {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(1));
    }
    log("dialog closes");
}

#[test]
fn frames_and_input_wait_until_a_handler_with_its_own_loop_returns() {
    gtk::test_synced(|| {
        let config = LinuxAppConfig::new("nested loop");
        glib::timeout_add_local(Duration::from_millis(50), || {
            tap();
            if LOG.with_borrow(Vec::is_empty) {
                glib::ControlFlow::Continue
            } else {
                glib::ControlFlow::Break
            }
        });
        crate::run(config, || render! { BlockingApp() }).unwrap();

        assert_eq!(
            LOG.take(),
            ["tap", "dialog opens", "dialog closes", "tap", "frame"]
        );
    });
}
