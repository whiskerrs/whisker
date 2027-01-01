//! Apps that open and close their windows themselves.

use std::cell::Cell;
use std::time::Duration;

use whisker::prelude::*;
use whisker::window::{self, Window};
use whisker::{app, window_local};

use super::*;
use crate::window::frontmost_window;

thread_local!(static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) });

window_local! {
    static NAME: Cell<&'static str> = const { Cell::new("") };
}

fn log(line: impl Into<String>) {
    LOG.with_borrow_mut(|log| log.push(line.into()));
}

fn open(name: &'static str, width: f32, height: f32) -> Window {
    let options = WindowOptions::new(name).size(width, height);
    window::open(options, move || {
        NAME.with(|own| own.set(name));
        log(format!("open {name}"));
        on_cleanup(|| log(format!("close {}", NAME.with(Cell::get))));
        render! { View(style: css!(width: percent(100), height: percent(100))) }
    })
    .unwrap()
}

async fn until(done: impl Fn() -> bool) {
    for _ in 0..1000 {
        if done() {
            return;
        }
        whisker::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("waited for 10 seconds");
}

async fn logged(line: &str) {
    until(|| LOG.with_borrow(|log| log.iter().any(|logged| logged == line))).await;
}

fn content_size() -> (i32, i32) {
    let child = frontmost_window().unwrap().window.child().unwrap();
    (child.width(), child.height())
}

fn several_windows() {
    log("start");
    let first = open("first", 300.0, 200.0);
    whisker::task::spawn_local(async move {
        until(|| content_size() == (300, 200)).await;
        let second = open("second", 240.0, 180.0);
        second.focus();
        until(|| content_size() == (240, 180)).await;
        first.close();
        log("asked");
        logged("close first").await;
        first.close();
        first.focus();
        second.close();
        logged("close second").await;
        assert!(frontmost_window().is_none());
        log("no window");
        let last = open("last", 100.0, 100.0);
        last.close();
        logged("close last").await;
        open("open at exit", 100.0, 100.0);
        logged("open open at exit").await;
        app::exit();
        log("exit asked");
    });
}

#[test]
fn an_app_opens_and_closes_windows_until_it_exits() {
    gtk::test_synced(|| {
        let config = LinuxAppConfig::new("windows");
        run(config, None, Application::Startup(several_windows), || 0).unwrap();
        assert_eq!(
            LOG.take(),
            [
                "start",
                "open first",
                "open second",
                "asked",
                "close first",
                "close second",
                "no window",
                "open last",
                "close last",
                "open open at exit",
                "exit asked",
                "close open at exit",
            ]
        );
    });
}

#[test]
fn an_app_with_an_element_ends_with_its_last_window() {
    fn content() -> Element {
        let main = window::current();
        on_cleanup(|| log("close main"));
        on_mount(move || {
            let other = WindowOptions::new("other").size(100.0, 100.0);
            window::open(other, move || {
                whisker::task::spawn_local(async move {
                    main.close();
                    logged("close main").await;
                    log("still running");
                    window::current().close();
                });
                on_cleanup(|| log("close other"));
                render! { View {} }
            })
            .unwrap();
        });
        render! { View {} }
    }

    gtk::test_synced(|| {
        crate::run(LinuxAppConfig::new("main"), content).unwrap();
        assert_eq!(LOG.take(), ["close main", "still running", "close other"]);
    });
}

#[test]
fn windows_wait_for_the_dialog_that_rust_shows() {
    fn dialog() {
        open("first", 100.0, 100.0);
        whisker::task::spawn_local(async {
            logged("open first").await;
            open("second", 100.0, 100.0);
            let first = window_named("first");
            glib::timeout_add_local_once(Duration::from_millis(50), move || first.close());
            let over = Rc::new(Cell::new(false));
            let ends = over.clone();
            glib::timeout_add_local_once(Duration::from_millis(200), move || ends.set(true));
            while !over.get() {
                glib::MainContext::default().iteration(true);
            }
            log("dialog closes");
            logged("open second").await;
            logged("close first").await;
            app::exit();
        });
    }

    fn window_named(title: &str) -> gtk::Window {
        let windows = gtk::Window::list_toplevels().into_iter();
        let mut windows = windows.filter_map(|widget| widget.downcast::<gtk::Window>().ok());
        windows
            .find(|window| window.title().is_some_and(|own| own == title))
            .unwrap()
    }

    gtk::test_synced(|| {
        let config = LinuxAppConfig::new("dialog");
        run(config, None, Application::Startup(dialog), || 0).unwrap();
        let log = LOG.take();
        assert_eq!(log[..2], ["open first", "dialog closes"]);
        assert_eq!(log.len(), 5, "{log:?}");
    });
}

/// Starts this test in another process, as a second launch of the app.
fn launch_again(test: &str) -> std::process::Child {
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", test])
        .env("WHISKER_TEST_LAUNCH", "2");
    command.spawn().unwrap()
}

#[test]
fn a_second_launch_reaches_the_app_that_runs() {
    fn app() {
        if std::env::var_os("WHISKER_TEST_LAUNCH").is_some() {
            eprintln!("the second launch did not find the first, which takes a D-Bus session");
            std::process::exit(1);
        }
        log("start");
        app::on_reopen(|| log("reopen"));
        whisker::task::spawn_local(async {
            let mut second =
                launch_again("app::window_tests::a_second_launch_reaches_the_app_that_runs");
            let status = loop {
                match second.try_wait().unwrap() {
                    Some(status) => break status,
                    None => whisker::time::sleep(Duration::from_millis(10)).await,
                }
            };
            if status.success() {
                logged("reopen").await;
            }
            app::exit();
        });
    }

    gtk::test_synced(|| {
        let config = LinuxAppConfig::new("once");
        run(
            config,
            Some("rs.whisker.once"),
            Application::Startup(app),
            || 0,
        )
        .unwrap();
        let expected: &[&str] = match std::env::var_os("WHISKER_TEST_LAUNCH") {
            Some(_) => &[],
            None => &["start", "reopen"],
        };
        assert_eq!(LOG.take(), expected);
    });
}

#[test]
fn a_launch_while_the_app_ends_starts_it_again() {
    const STARTED_AGAIN: i32 = 7;
    thread_local!(static SECOND: Cell<Option<std::process::Child>> = const { Cell::new(None) });

    fn app() {
        if std::env::var_os("WHISKER_TEST_LAUNCH").is_some() {
            std::process::exit(STARTED_AGAIN);
        }
        let options = WindowOptions::new("slow to close");
        let content = || {
            on_cleanup(|| {
                let test = "app::window_tests::a_launch_while_the_app_ends_starts_it_again";
                SECOND.set(Some(launch_again(test)));
                std::thread::sleep(Duration::from_millis(500));
            });
            render! { View {} }
        };
        window::open(options, content).unwrap();
        app::exit();
    }

    gtk::test_synced(|| {
        let config = LinuxAppConfig::new("ends");
        let id = Some("rs.whisker.ends");
        run(config, id, Application::Startup(app), || 0).unwrap();
        let status = SECOND.take().unwrap().wait().unwrap();
        assert_eq!(status.code(), Some(STARTED_AGAIN));
    });
}
