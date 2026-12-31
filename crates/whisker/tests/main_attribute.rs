//! `#[whisker::main]` for an app that has one function for each platform.

use whisker::prelude::*;

#[whisker::main]
#[cfg(any())]
fn app() {}

#[cfg(any())]
#[whisker::main]
fn app() {}

#[whisker::main]
#[cfg(not(any()))]
fn app() -> Element {
    render! { View {} }
}

#[test]
fn a_cfg_below_the_attribute_removes_the_entry_points_too() {
    let _: fn() -> Element = __whisker_application;
}
