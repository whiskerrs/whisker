//! Runs an application whose View is a GTK widget.
#![cfg(all(target_os = "linux", feature = "gtk"))]

use std::cell::RefCell;
use std::time::Duration;

use native_view_test::Pad;
use whisker::prelude::*;
use whisker::task::spawn_local;
use whisker_linux::gtk4::{self, gio, glib, prelude::*};

thread_local!(static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) });

fn log(line: impl Into<String>) {
    LOG.with_borrow_mut(|log| log.push(line.into()));
}

fn find(widget: gtk4::Widget) -> Option<gtk4::Button> {
    if let Some(button) = widget.downcast_ref::<gtk4::Button>() {
        return Some(button.clone());
    }
    std::iter::successors(widget.first_child(), |child| child.next_sibling()).find_map(find)
}

fn button() -> Option<gtk4::Button> {
    let windows = gtk4::Window::list_toplevels();
    windows.into_iter().find_map(find)
}

/// Waits until the widget says `label`, or is gone.
async fn wait_for(label: Option<&str>) -> Option<gtk4::Button> {
    for _ in 0..500 {
        let button = button();
        if button.as_ref().and_then(|button| button.label()).as_deref() == label {
            return button;
        }
        glib::timeout_future(Duration::from_millis(10)).await;
    }
    panic!("the button never said {label:?}: {:?}", LOG.take());
}

#[component]
fn pad_app() -> Element {
    let (times, shown) = (RwSignal::new(0), RwSignal::new(true));
    let label = computed(move || format!("pressed {}", times.get()).into_bytes());
    let pad = ElementRef::<Pad>::new();
    let pressed = move |now: i64| {
        times.set(now);
        spawn_local(async move {
            log(format!("{now} {:?}", pad.width().await));
            match now {
                1 => pad.press(),
                _ => shown.set(false),
            }
        });
    };
    render! {
        View(style: css!(width: px(300), height: px(200))) {
            Show(when: move || shown.get()) {
                Pad(
                    element_ref: pad,
                    label: label,
                    on_press: pressed,
                    style: css!(width: px(120), height: px(40), padding: px(10)),
                )
            }
        }
    }
}

#[test]
fn a_gtk_widget_is_a_view() {
    gtk4::test_synced(|| {
        let script = glib::spawn_future_local(async {
            let button = wait_for(Some("pressed 0")).await.unwrap();
            // Nothing but this signal wakes the application.
            button.emit_clicked();
            wait_for(Some("pressed 2")).await;
            wait_for(None).await;
            assert!(button.parent().is_none());
            gio::Application::default().unwrap().quit();
        });
        whisker_linux::run(whisker_linux::LinuxAppConfig::new("pad"), || {
            render! { PadApp() }
        })
        .unwrap();
        glib::MainContext::default().block_on(script).unwrap();
        assert_eq!(LOG.take(), ["1 Ok(100.0)", "2 Ok(100.0)"]);
    });
}
