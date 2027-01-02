//! An app that is launched again while it runs.

#![cfg(whisker_host_lib)]

mod app;

use std::process::Command;
use std::time::Duration;

use app::{Shown, log, logged, until};
use whisker::prelude::*;
use whisker::window::{self, WindowOptions};

const AGAIN: &str = "WHISKER_TEST_LAUNCHED_AGAIN";

/// Runs this test in another process, which has to end well.
async fn launch_again() {
    let mut command = Command::new(std::env::current_exe().unwrap());
    let mut process = command.env(AGAIN, "1").spawn().unwrap();
    loop {
        if let Some(status) = process.try_wait().unwrap() {
            if !status.success() {
                std::process::exit(1);
            }
            return;
        }
        whisker::time::sleep(Duration::from_millis(10)).await;
    }
}

#[whisker::main]
fn app() {
    if std::env::var_os(AGAIN).is_some() {
        eprintln!("the second launch did not find the first");
        std::process::exit(1);
    }
    log("start");
    whisker::task::spawn_local(async {
        let options = WindowOptions::new("once").size(300.0, 200.0);
        window::open(options, || render! { View {} }).unwrap();
        until(|| Shown::find("once").is_some()).await;
        let shown = Shown::find("once").unwrap();
        shown.minimize();
        until(|| shown.content_size() != (300, 200)).await;
        launch_again().await;
        until(|| shown.content_size() == (300, 200)).await;
        log("the window is back");

        whisker::app::on_reopen(|| log("reopen"));
        launch_again().await;
        logged("reopen").await;
        whisker::app::exit();
    });
}

#[test]
fn a_second_launch_reaches_the_app_that_runs() {
    let log = app::run("unused");
    if std::env::var_os(AGAIN).is_some() {
        assert!(log.is_empty(), "{log:?}");
        return;
    }
    assert_eq!(log, ["start", "the window is back", "reopen"]);
}
