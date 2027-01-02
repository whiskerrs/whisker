//! `#[whisker::view(children)]` with a fake Host object.

use std::cell::RefCell;

use whisker::prelude::*;
use whisker::test::{mount, set_host, settled};
use whisker::{ChildPolicy, ElementMeasurement, ViewContext};

#[whisker::view(children)]
pub struct Card {}

#[whisker::methods(Card)]
pub trait CardSpec {
    #[prop(default = 0.0)]
    fn set_elevation(&self, elevation: f64);
}

#[derive(Default)]
struct FakeCard(RefCell<Vec<f64>>);

impl CardSpec for FakeCard {
    fn new(_: ViewContext<Card>) -> Self {
        Self::default()
    }

    fn set_elevation(&self, elevation: f64) {
        self.0.borrow_mut().push(elevation);
    }
}

#[whisker::test]
async fn views_go_inside_each_other() {
    let fakes = set_host::<Card, FakeCard>();
    let (inner, is_shown) = (ElementRef::<Card>::new(), signal(true));
    mount(render! {
        Card(elevation: 1.0) {
            Text(value: "before")
            Show(when: move || is_shown.get()) {
                Card(element_ref: inner, elevation: 2.0) { View() }
            }
        }
    });
    settled().await;
    let elevations = || -> Vec<_> {
        let fakes = fakes.alive();
        fakes
            .iter()
            .flat_map(|fake| fake.0.borrow().clone())
            .collect()
    };
    assert_eq!(elevations(), [1.0, 2.0]);
    assert!(inner.bound().get());

    is_shown.set(false);
    settled().await;
    assert_eq!(elevations(), [1.0]);
}

#[whisker::test]
async fn children_show_without_an_implementation() {
    let inner = ElementRef::new();
    mount(render! { Card { View(element_ref: inner) } });
    settled().await;
    assert!(inner.is_bound());
}

#[test]
fn a_host_class_in_cpp_gets_the_children() {
    let schema = whisker::__view::cpp_element::<Card>().schema;
    assert_eq!(schema.child_policy, ChildPolicy::Elements);
    assert_eq!(schema.measurement, ElementMeasurement::None);
}
