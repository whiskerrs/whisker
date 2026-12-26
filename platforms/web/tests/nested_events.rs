//! A module method whose DOM call dispatches events before it returns.

#![cfg(target_arch = "wasm32")]

use std::cell::RefCell;

use wasm_bindgen_futures::JsFuture;
use wasm_bindgen_test::wasm_bindgen_test;
use whisker::prelude::*;
use whisker::runtime::module::PlatformModule;
use whisker_web::{WebAppConfig, WebModuleDefinition, WhiskerValue, run};

wasm_bindgen_test::wasm_bindgen_test_configure!(run_in_browser);

thread_local!(static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) });

fn log(line: impl Into<String>) {
    LOG.with_borrow_mut(|log| log.push(line.into()));
}

fn window() -> web_sys::Window {
    web_sys::window().unwrap()
}

fn root() -> web_sys::Element {
    let document = window().document().unwrap();
    document.get_element_by_id("nested-events").unwrap()
}

fn tap() {
    for name in ["pointerdown", "pointerup"] {
        let options = web_sys::PointerEventInit::new();
        options.set_pointer_id(1);
        options.set_pointer_type("mouse");
        let bounds = root().get_bounding_client_rect();
        options.set_client_x(bounds.left() as i32 + 10);
        options.set_client_y(bounds.top() as i32 + 10);
        let event = web_sys::PointerEvent::new_with_event_init_dict(name, &options).unwrap();
        root().dispatch_event(&event).unwrap();
    }
}

fn wheel() -> bool {
    let options = web_sys::WheelEventInit::new();
    options.set_cancelable(true);
    options.set_delta_y(10.0);
    let event = web_sys::WheelEvent::new_with_event_init_dict("wheel", &options).unwrap();
    !root().dispatch_event(&event).unwrap()
}

/// Lets the browser draw until `last` was logged.
async fn frames_until(last: &str) {
    while LOG.with_borrow(|log| log.last().is_none_or(|line| line != last)) {
        let frame = js_sys::Promise::new(&mut |resolve, _| {
            window().request_animation_frame(&resolve).unwrap();
        });
        JsFuture::from(frame).await.unwrap();
    }
}

#[component]
fn nested_app() -> Element {
    let taps = RwSignal::new(0);
    whisker::task::spawn_local(async {
        // The rest runs as a part of a frame that follows the first one.
        whisker::time::sleep(std::time::Duration::from_millis(50)).await;
        PlatformModule::named("test:Dom").invoke("dispatch", vec![WhiskerValue::Bool(false)]);
    });
    render! {
        View(
            style: css!(width: percent(100), height: percent(100)),
            on_wheel_catch: move |_| log("wheel"),
            on_tap: move |_| {
                log("tap");
                taps.set(taps.get_untracked() + 1);
                if taps.get_untracked() == 2 {
                    PlatformModule::named("test:Dom")
                        .invoke("dispatch", vec![WhiskerValue::Bool(true)]);
                    log("handler ends");
                }
            },
        )
    }
}

#[wasm_bindgen_test]
async fn events_dispatched_by_a_method_wait_until_it_returns() {
    let document = window().document().unwrap();
    let element = document.create_element("div").unwrap();
    element.set_id("nested-events");
    document.body().unwrap().append_child(&element).unwrap();
    let mut config = WebAppConfig::new("nested events");
    config.root_id = "nested-events".into();
    let dom = WebModuleDefinition::new()
        .name("test:Dom")
        .function("dispatch", |_, _| {
            log("method starts");
            tap();
            log(format!("wheel caught {}", wheel()));
            log("method ends");
            WhiskerValue::Null
        });
    config = config.with_module(
        whisker::ElementModuleDefinition::new("test:Dom", Vec::new()),
        dom,
    );
    run(config, || render! { NestedApp() }).unwrap();
    frames_until("tap").await;
    assert_eq!(
        LOG.take(),
        ["method starts", "wheel caught false", "method ends", "tap"]
    );

    tap();
    assert_eq!(
        LOG.take(),
        [
            "tap",
            "method starts",
            "wheel caught false",
            "method ends",
            "handler ends",
            "tap"
        ]
    );
}
