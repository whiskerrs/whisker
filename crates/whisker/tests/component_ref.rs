//! An `ElementRef` that points at a component whose author wrote the struct.

use std::cell::RefCell;

use whisker::ViewContext;
use whisker::prelude::*;
use whisker::runtime::reactive::remount_components_for;
use whisker::test::{Fakes, mount, set_host, settled};

#[whisker::view]
pub struct FieldView {}

#[whisker::methods(FieldView)]
pub trait FieldViewSpec {
    #[prop]
    fn set_text(&self, text: &str);

    fn focus(&self);
}

struct FakeField(RefCell<Vec<String>>);

impl FieldViewSpec for FakeField {
    fn new(_: ViewContext<FieldView>) -> Self {
        Self(RefCell::default())
    }

    fn set_text(&self, text: &str) {
        self.0.borrow_mut().push(format!("text {text}"));
    }

    fn focus(&self) {
        self.0.borrow_mut().push("focus".into());
    }
}

#[derive(Clone, Copy, Default)]
pub struct Field {
    view: ElementRef<FieldView>,
}

impl Field {
    pub fn focus(&self) {
        self.view.focus();
    }
}

#[component]
pub fn field(
    text: Signal<String>,
    #[prop(default = ElementRef::new())] element_ref: ElementRef<Field>,
) -> Element {
    render! { View { FieldView(text: text, element_ref: element_ref.view) } }
}

#[derive(Clone, Copy, Default)]
pub struct Login {
    name: ElementRef<Field>,
}

impl Login {
    pub fn start(&self) {
        self.name.focus();
    }
}

#[component]
pub fn login(element_ref: ElementRef<Login>) -> Element {
    render! {
        View {
            Field(text: "name", element_ref: element_ref.name)
            Field(text: "password")
        }
    }
}

fn calls(fakes: &Fakes<FakeField>) -> Vec<Vec<String>> {
    fakes.alive().iter().map(|fake| fake.0.take()).collect()
}

#[whisker::test]
async fn a_method_of_a_component_reaches_the_host() {
    let fakes = set_host::<FieldView, FakeField>();
    let login = ElementRef::<Login>::new();
    login.start();
    mount(render! { Login(element_ref: login) });
    settled().await;
    assert_eq!(calls(&fakes), [["text name"], ["text password"]]);

    login.start();
    settled().await;
    assert_eq!(calls(&fakes), [vec!["focus"], vec![]]);
}

#[whisker::test]
async fn a_reference_follows_its_component() {
    let fakes = set_host::<FieldView, FakeField>();
    let field = ElementRef::<Field>::new();
    let shown = signal(true);
    assert!(!field.bound().get());
    mount(render! {
        View {
            Show(when: move || shown.get()) { Field(text: "a", element_ref: field) }
        }
    });
    settled().await;
    assert!(field.bound().get());
    assert!(ElementRef::<()>::from(field).is_bound());

    shown.set(false);
    settled().await;
    assert!(!field.bound().get());
    field.focus();

    shown.set(true);
    settled().await;
    assert!(field.bound().get());
    field.focus();
    settled().await;
    assert_eq!(calls(&fakes), [["text a", "focus"]]);
}

#[whisker::test]
async fn a_reference_moves_to_another_element_in_one_update() {
    let fakes = set_host::<FieldView, FakeField>();
    let field = ElementRef::<Field>::new();
    let is_first = signal(true);
    mount(render! {
        View {
            Show(
                when: move || is_first.get(),
                fallback: move || render! { Field(text: "b", element_ref: field) },
            ) {
                Field(text: "a", element_ref: field)
            }
        }
    });
    settled().await;
    for text in ["b", "a"] {
        is_first.set(text == "a");
        settled().await;
        assert!(field.bound().get());
        field.focus();
        settled().await;
        assert_eq!(calls(&fakes), [[format!("text {text}"), "focus".into()]]);
    }
}

#[whisker::test]
async fn a_reference_survives_hot_reload_of_its_component() {
    let fakes = set_host::<FieldView, FakeField>();
    let field = ElementRef::<Field>::new();
    mount(render! { View { Field(text: "a", element_ref: field) } });
    settled().await;

    assert_eq!(
        remount_components_for(&[Field::__function_id()]).remounted,
        1
    );
    settled().await;
    assert!(field.bound().get());
    field.focus();
    settled().await;
    assert_eq!(calls(&fakes), [["text a", "focus"]]);
}
