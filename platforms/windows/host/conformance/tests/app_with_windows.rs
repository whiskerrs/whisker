//! An app that opens and closes its windows itself.

#![cfg(whisker_host_lib)]

mod app;

use std::cell::Cell;
use std::time::{Duration, Instant};

use app::{Shown, log, logged, until};
use whisker::prelude::*;
use whisker::window::{self, Window, WindowOptions};
use whisker::window_local;
use whisker_windows_host_conformance::whisker_host_conformance_turn_event_loop;

window_local! {
    static NAME: Cell<&'static str> = const { Cell::new("") };
}

fn open(name: &'static str, width: f32, height: f32) -> Window {
    open_with(name, width, height, || {})
}

fn open_with(name: &'static str, width: f32, height: f32, setup: impl Fn() + 'static) -> Window {
    let options = WindowOptions::new(name).size(width, height);
    window::open(options, move || {
        NAME.with(|own| own.set(name));
        let viewport = whisker::viewport().get_untracked();
        log(format!(
            "open {name} {}x{}",
            viewport.width, viewport.height
        ));
        on_cleanup(|| log(format!("close {}", NAME.with(Cell::get))));
        setup();
        render! { View(style: css!(width: percent(100), height: percent(100))) }
    })
    .unwrap()
}

fn has_size(title: &str, size: (i32, i32)) -> bool {
    Shown::find(title).is_some_and(|window| window.content_size() == size)
}

/// Runs the event loop while Rust is running, as a dialog does.
fn dialog(time: Duration) {
    let end = Instant::now() + time;
    while Instant::now() < end {
        // SAFETY: the thread runs the app.
        unsafe { whisker_host_conformance_turn_event_loop() };
    }
}

#[whisker::main]
fn app() {
    log("start");
    let first = open("first", 300.0, 200.0);
    whisker::task::spawn_local(async move {
        until(|| has_size("first", (300, 200))).await;
        let changed = RwSignal::new(false);
        let second = open_with("second", 240.0, 180.0, move || {
            effect(move || {
                if changed.get() {
                    log("effect");
                }
            });
        });
        second.focus();
        until(|| has_size("second", (240, 180))).await;

        first.close();
        log("asked");
        logged("close first").await;
        until(|| Shown::find("first").is_none()).await;
        first.close();
        first.focus();

        let shown = Shown::find("second").unwrap();
        shown.minimize();
        until(|| shown.content_size() != (240, 180)).await;
        whisker::time::sleep(Duration::from_millis(100)).await;
        changed.set(true);
        whisker::time::sleep(Duration::from_millis(100)).await;
        log("minimized");
        shown.restore();
        until(|| shown.content_size() == (240, 180)).await;
        logged("effect").await;
        shown.close();
        logged("close second").await;
        log("no window");

        let last = open("last", 300.0, 200.0);
        last.close();
        logged("close last").await;

        open("behind", 300.0, 200.0);
        until(|| Shown::find("behind").is_some()).await;
        open("before dialog", 300.0, 200.0);
        Shown::find("behind").unwrap().close();
        dialog(Duration::from_millis(300));
        log("dialog closes");
        logged("close behind").await;

        whisker::app::exit();
        log("exit asked");
    });
}

#[test]
fn an_app_opens_and_closes_windows_until_it_exits() {
    assert_eq!(
        app::run("unused"),
        [
            "start",
            "open first 300x200",
            "open second 240x180",
            "asked",
            "close first",
            "minimized",
            "effect",
            "close second",
            "no window",
            "open last 300x200",
            "close last",
            "open behind 300x200",
            "dialog closes",
            "open before dialog 300x200",
            "close behind",
            "exit asked",
            "close before dialog",
        ]
    );
}
