//! Edits fields in a running GTK application.
#![cfg(all(target_os = "linux", feature = "gtk"))]

use std::cell::RefCell;
use std::time::Duration;

use whisker::prelude::*;
use whisker_input::{Input, InputSize};
use whisker_linux::gtk4::{self, gio, glib, prelude::*};

thread_local!(static HEARD: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) });

fn hear(event: String) {
    HEARD.with_borrow_mut(|heard| heard.push(event));
}

fn widgets<T: IsA<gtk4::Widget>>() -> Vec<T> {
    fn visit<T: IsA<gtk4::Widget>>(widget: gtk4::Widget, found: &mut Vec<T>) {
        let mut child = widget.first_child();
        while let Some(next) = child {
            child = next.next_sibling();
            visit(next, found);
        }
        found.extend(widget.downcast());
    }
    let mut found = Vec::new();
    for window in gtk4::Window::list_toplevels() {
        visit(window, &mut found);
    }
    found
}

async fn wait_for(what: &str, done: impl Fn() -> bool) {
    for _ in 0..500 {
        if done() {
            return;
        }
        glib::timeout_future(Duration::from_millis(10)).await;
    }
    gio::Application::default().unwrap().quit();
    panic!("never saw {what}, heard {:?}", HEARD.take());
}

fn type_text(line: &gtk4::Text, text: &str) {
    line.insert_text(text, &mut (line.text().chars().count() as i32));
}

#[component]
fn form() -> Element {
    let (code, note, shown) = (signal(String::new()), signal("a".to_owned()), signal(true));
    let field = ElementRef::<Input>::new();
    render! {
        View(style: css!(width: px(300), flex_direction: FlexDirection::Column)) {
            Input(
                value: code,
                element_ref: field,
                placeholder: "Code",
                max_length: 3u32,
                on_input: move |typed: String| {
                    hear(format!("input {typed}"));
                    code.set(typed.to_uppercase());
                },
                on_change: move |text| hear(format!("change {text}")),
                on_submit: move |text| {
                    hear(format!("submit {text}"));
                    field.clear();
                    shown.set(false);
                },
            )
            Show(when: move || shown.get()) { Input(secure: true) }
            Input(
                text: note,
                multiline: true,
                auto_size: true,
                placeholder: "Note",
                on_size_change: move |size: InputSize| hear(format!("height {}", size.height)),
                style: css!(font_size: px(16), line_height: px(20)),
            )
            Text(value: note)
        }
    }
}

#[test]
fn fields_are_edited_measured_and_removed() {
    gtk4::test_synced(|| {
        let script = glib::spawn_future_local(async {
            wait_for("two lines of text", || widgets::<gtk4::Text>().len() == 2).await;
            let lines = widgets::<gtk4::Text>();
            let code = lines
                .iter()
                .find(|line| line.property::<bool>("visibility"))
                .unwrap();
            assert_eq!(code.placeholder_text().unwrap(), "Code");
            assert!(
                lines
                    .iter()
                    .any(|line| !line.property::<bool>("visibility"))
            );
            type_text(code, "a");
            wait_for("a capital letter", || code.text() == "A").await;
            type_text(code, "bcd");
            wait_for("three letters", || code.text() == "ABC").await;
            code.emit_activate();
            wait_for("an empty field", || code.text().is_empty()).await;
            wait_for("one field less", || widgets::<gtk4::Text>().len() == 1).await;

            let area = &widgets::<gtk4::TextView>()[0];
            let buffer = area.buffer();
            buffer.insert(&mut buffer.end_iter(), "\nb\nc");
            wait_for("three lines", || area.height() == 60).await;
            gio::Application::default().unwrap().quit();
        });
        whisker_linux::run(whisker_linux::LinuxAppConfig::new("input"), || {
            render! { Form() }
        })
        .unwrap();
        glib::MainContext::default().block_on(script).unwrap();
        assert_eq!(
            HEARD.take(),
            [
                "height 20",
                "input a",
                "input Abc",
                "submit ABC",
                "change ABC",
                "input ",
                "height 60",
            ]
        );
    });
}
