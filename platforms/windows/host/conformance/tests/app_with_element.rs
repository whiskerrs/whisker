//! An app whose `app()` fills the first window.

#![cfg(whisker_host_lib)]

mod app;

use app::{Shown, log, logged, until};
use whisker::prelude::*;
use whisker::window::{self, WindowOptions};

#[whisker::main]
fn app() -> Element {
    let main = window::current();
    on_cleanup(|| log("close main"));
    on_mount(move || {
        window::open(WindowOptions::new("other"), move || {
            whisker::task::spawn_local(async move {
                until(|| Shown::find("main").is_some()).await;
                if Shown::find("main").unwrap().follows_display_scale() {
                    log("follows the display scale");
                }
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

#[test]
fn an_app_with_an_element_ends_with_its_last_window() {
    assert_eq!(
        app::run("main"),
        [
            "follows the display scale",
            "close main",
            "still running",
            "close other"
        ]
    );
}
