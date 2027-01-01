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
    async fn launch() {
        let mut second =
            launch_again("app::window_tests::a_second_launch_reaches_the_app_that_runs");
        let status = loop {
            match second.try_wait().unwrap() {
                Some(status) => break status,
                None => whisker::time::sleep(Duration::from_millis(10)).await,
            }
        };
        if !status.success() {
            app::exit();
        }
    }

    fn app() {
        if std::env::var_os("WHISKER_TEST_LAUNCH").is_some() {
            eprintln!("the second launch did not find the first, which takes a D-Bus session");
            std::process::exit(1);
        }
        log("start");
        open("first", 300.0, 200.0);
        whisker::task::spawn_local(async {
            launch().await;
            log("the window comes to the front");
            app::on_reopen(|| log("reopen"));
            launch().await;
            logged("reopen").await;
            app::exit();
        });
    }

    gtk::test_synced(|| {
        let config = LinuxAppConfig::new("once");
        let id = Some("rs.whisker.once");
        run(config, id, Application::Startup(app), || 0).unwrap();
        let expected: &[&str] = match std::env::var_os("WHISKER_TEST_LAUNCH") {
            Some(_) => &[],
            None => &[
                "start",
                "open first",
                "the window comes to the front",
                "reopen",
                "close first",
            ],
        };
        assert_eq!(LOG.take(), expected);
    });
}

#[test]
fn a_launch_that_nobody_takes_starts_the_app() {
    const ID: &str = "rs.whisker.gone";
    const WITH_ID: i32 = 7;
    const WITHOUT_ID: i32 = 8;

    fn app() {
        let app = gio::Application::default().unwrap();
        let has_id = app.application_id().is_some();
        std::process::exit(if has_id { WITH_ID } else { WITHOUT_ID });
    }

    /// A connection that owns the ID and does not answer as an app does.
    fn owner() -> gio::DBusConnection {
        let address =
            gio::dbus_address_get_for_bus_sync(gio::BusType::Session, gio::Cancellable::NONE);
        let flags = gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
            | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION;
        let owner = gio::DBusConnection::for_address_sync(
            &address.unwrap(),
            flags,
            None,
            gio::Cancellable::NONE,
        )
        .unwrap();
        let bus = "org.freedesktop.DBus";
        owner
            .call_sync(
                Some(bus),
                "/org/freedesktop/DBus",
                bus,
                "RequestName",
                Some(&(ID, 0u32).to_variant()),
                None,
                gio::DBusCallFlags::NONE,
                -1,
                gio::Cancellable::NONE,
            )
            .unwrap();
        owner
    }

    gtk::test_synced(|| {
        if std::env::var_os("WHISKER_TEST_LAUNCH").is_some() {
            run(
                LinuxAppConfig::new("gone"),
                Some(ID),
                Application::Startup(app),
                || 0,
            )
            .unwrap();
        }
        let launch =
            || launch_again("app::window_tests::a_launch_that_nobody_takes_starts_the_app");

        let ends = owner();
        let mut second = launch();
        std::thread::sleep(Duration::from_millis(300));
        ends.close_sync(gio::Cancellable::NONE).unwrap();
        assert_eq!(second.wait().unwrap().code(), Some(WITH_ID));

        let _stays = owner();
        assert_eq!(launch().wait().unwrap().code(), Some(WITHOUT_ID));
    });
}
