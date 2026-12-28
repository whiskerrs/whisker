//! `ElementRef` end-to-end tests.
//!
//! Covers:
//! - `ElementRef::new()` allocates an unbound ref.
//! - Passing `element_ref:` on a `#[module_element]` call site binds the
//!   ref to the freshly-created element on mount.
//! - Disposing the surrounding owner clears the binding unless the
//!   ref has since been bound to another element.
//! - `bound()` is reactive: an `effect(...)` observing it re-runs on
//!   mount and on unmount.
//! - Built-in elements unbind on unmount, and a branch swap leaves a shared
//!   ref bound to the new branch.
//! - `RefError::NotBound` is returned by `command` when unbound.
//! - Primitive `WhiskerValue` conversions remain independently tested.
//!
//! No real C bridge: the in-memory `Recorder` swallows element ops,
//! and element-command dispatch returns an Error for unmounted refs,
//! so we focus on the binding-state machinery rather than dispatch.

use std::cell::RefCell;
use std::rc::Rc;

use whisker::Owner;
use whisker::focus::{Focusable, note_focused};
use whisker::prelude::*;
use whisker::runtime::reactive::{__reset_for_tests, effect, flush};
use whisker::runtime::view::{DynRenderer, Element, install_renderer, uninstall_renderer};

// ---- Minimal renderer ------------------------------------------------------

#[derive(Default)]
struct Recorder {
    next: ::std::cell::Cell<u32>,
    last_tag: Rc<RefCell<Option<String>>>,
}

impl Recorder {
    fn with_log() -> (Self, Rc<RefCell<Option<String>>>) {
        let r = Self::default();
        let log = r.last_tag.clone();
        (r, log)
    }
}

impl DynRenderer for Recorder {
    fn create_element(&self, _tag: ElementTag) -> Element {
        let id = self.next.get();
        self.next.set(id + 1);
        Element::from_raw(id)
    }
    fn create_element_by_name(&self, tag_name: &str) -> Element {
        let id = self.next.get();
        self.next.set(id + 1);
        *self.last_tag.borrow_mut() = Some(tag_name.to_string());
        Element::from_raw(id)
    }
    fn release_element(&self, _h: Element) {}
    fn set_attribute(&self, _h: Element, _k: &str, _v: &str) {}
    fn append_child(&self, _p: Element, _c: Element) {}
    fn remove_child(&self, _p: Element, _c: Element) {}
    fn set_event_listener(
        &self,
        _h: Element,
        _n: &str,
        _bind_type: whisker::runtime::view::BindType,
        _cb: Box<dyn Fn(whisker::WhiskerValue) + 'static>,
    ) {
    }
    fn set_root(&self, _p: Element) {}
    fn flush(&self) {}
}

fn with_test_env<R>(f: impl FnOnce() -> R) -> R {
    __reset_for_tests();
    let (rec, _log) = Recorder::with_log();
    let prev = install_renderer(Box::new(rec));
    let owner = Owner::new(None);
    let out = owner.with(f);
    owner.dispose();
    uninstall_renderer(prev);
    out
}

// ---- Platform component declaration ---------------------------------------

#[whisker::module_element("x-ref-target")]
pub fn x_ref_target(value: Signal<String>) {}

#[derive(Clone, Copy, Default)]
pub struct Field {
    view: ElementRef,
}

impl Focusable for Field {
    fn focus(&self) {
        let _ = self.view.command("focus", whisker::WhiskerValue::Null);
    }

    fn blur(&self) {
        let _ = self.view.command("blur", whisker::WhiskerValue::Null);
    }
}

#[component]
pub fn field(value: Signal<String>, element_ref: ElementRef<Field>) -> Element {
    render! { XRefTarget(element_ref: element_ref.view, value: value) }
}

fn has_focus() -> bool {
    whisker::focus::focused().is_some()
}

// ---- Tests -----------------------------------------------------------------

#[test]
fn fresh_ref_is_unbound() {
    with_test_env(|| {
        let r = ElementRef::<()>::new();
        assert!(!r.is_bound());
        assert_eq!(r.element(), None);
    });
}

#[test]
fn passing_ref_at_call_site_binds_on_mount() {
    with_test_env(|| {
        let r = ElementRef::<()>::new();
        assert!(!r.is_bound());

        let _h = render! {
            XRefTarget(element_ref: r, value: "hello")
        };

        assert!(r.is_bound(), "ref should be bound after mount");
        assert!(
            r.element().is_some(),
            "element() should return the bound Element handle"
        );
    });
}

#[test]
fn disposing_owner_unbinds_ref() {
    __reset_for_tests();
    let (rec, _log) = Recorder::with_log();
    let prev = install_renderer(Box::new(rec));

    let outer = Owner::new(None);
    let r = outer.with(ElementRef::<()>::new);

    let inner = Owner::new(None);
    inner.with(|| {
        let _h = render! { XRefTarget(element_ref: r, value: "x") };
    });
    assert!(r.is_bound(), "ref should bind on mount");

    inner.dispose();
    assert!(!r.is_bound(), "ref should unbind on inner-owner disposal");

    outer.dispose();
    uninstall_renderer(prev);
}

#[test]
fn show_swap_keeps_shared_ref_on_the_new_branch() {
    with_test_env(|| {
        let r = ElementRef::<Field>::new();
        let big = RwSignal::new(true);
        let _h = render! {
            Show(
                when: move || big.get(),
                fallback: move || render! { Field(element_ref: r, value: "small") },
            ) {
                Field(element_ref: r, value: "big")
            }
        };
        flush();
        let old = ElementRef::<()>::from(r)
            .element()
            .expect("bound to the first branch");
        note_focused(r);

        big.set(false);
        flush();

        let new = ElementRef::<()>::from(r)
            .element()
            .expect("bound to the second branch");
        assert_ne!(new, old);
        assert!(!has_focus());
    });
}

#[test]
fn show_without_fallback_unbinds_ref() {
    with_test_env(|| {
        let r = ElementRef::<Field>::new();
        let shown = RwSignal::new(true);
        let _h = render! {
            Show(when: move || shown.get()) {
                Field(element_ref: r, value: "x")
            }
        };
        flush();
        assert!(ElementRef::<()>::from(r).is_bound());
        note_focused(r);

        shown.set(false);
        flush();

        assert!(!ElementRef::<()>::from(r).is_bound());
        assert!(!has_focus());
    });
}

#[test]
fn for_each_row_replacement_keeps_shared_ref_on_the_new_row() {
    with_test_env(|| {
        let r = ElementRef::<Field>::new();
        let rows = RwSignal::new(vec![1u32]);
        let _h = render! {
            ForEach(
                each: move || rows.get(),
                key: |id: &u32| *id,
                children: move |_: ReadSignal<u32>| render! {
                    Field(element_ref: r, value: "row")
                },
            )
        };
        flush();
        let old = ElementRef::<()>::from(r)
            .element()
            .expect("bound to the first row");
        note_focused(r);

        rows.set(vec![2]);
        flush();

        let new = ElementRef::<()>::from(r)
            .element()
            .expect("bound to the replacement row");
        assert_ne!(new, old);
        assert!(!has_focus());

        rows.set(vec![]);
        flush();
        assert!(!ElementRef::<()>::from(r).is_bound());
    });
}

#[test]
fn late_unmount_preserves_focus_of_the_rebound_element() {
    with_test_env(|| {
        let r = ElementRef::<Field>::new();
        let mount = || {
            let owner = Owner::new(None);
            owner.with(|| {
                let _h = render! { Field(element_ref: r, value: "x") };
            });
            owner
        };
        let leaving = mount();
        note_focused(r);
        let entering = mount();
        assert!(!has_focus());
        note_focused(r);

        leaving.dispose();
        assert!(ElementRef::<()>::from(r).is_bound());
        assert!(has_focus());

        entering.dispose();
        assert!(!ElementRef::<()>::from(r).is_bound());
        assert!(!has_focus());
    });
}

#[test]
fn bound_signal_is_reactive() {
    __reset_for_tests();
    let (rec, _log) = Recorder::with_log();
    let prev = install_renderer(Box::new(rec));

    let outer = Owner::new(None);
    let r = outer.with(ElementRef::<()>::new);

    let observed = Rc::new(RefCell::new(Vec::<bool>::new()));
    let observed_clone = observed.clone();

    outer.with(|| {
        let bound = r.bound();
        effect(move || {
            observed_clone.borrow_mut().push(bound.get());
        });
    });
    flush();
    assert_eq!(*observed.borrow(), vec![false], "initial: unbound");

    let inner = Owner::new(None);
    inner.with(|| {
        let _h = render! { XRefTarget(element_ref: r, value: "x") };
    });
    flush();
    assert_eq!(
        *observed.borrow(),
        vec![false, true],
        "effect re-runs on bind"
    );

    inner.dispose();
    flush();
    assert_eq!(
        *observed.borrow(),
        vec![false, true, false],
        "effect re-runs on unbind"
    );

    outer.dispose();
    uninstall_renderer(prev);
}

#[test]
fn command_on_unbound_ref_returns_not_bound() {
    use whisker::platform_module::WhiskerValue;
    with_test_env(|| {
        let r = ElementRef::<()>::new();
        assert_eq!(
            r.command("play", WhiskerValue::Null),
            Err(RefError::NotBound)
        );
    });
}

#[test]
fn try_from_whisker_value_f64_rejects_string() {
    use whisker::platform_module::WhiskerValue;
    // `TryFrom<WhiskerValue>`'s primitive conversions are a public
    // module-result surface: a String must not silently coerce to f64.
    let bad_payload = WhiskerValue::String("not-a-number".into());
    let result: Result<f64, _> = f64::try_from(bad_payload);
    let msg = result.expect_err("String can't convert to f64");
    assert!(
        msg.contains("expected Float"),
        "TryFrom<WhiskerValue> for f64 should reject String: {msg}"
    );
}

#[test]
fn try_from_whisker_value_primitives_roundtrip() {
    use whisker::platform_module::WhiskerValue;

    assert_eq!(<()>::try_from(WhiskerValue::Null), Ok(()));
    assert_eq!(bool::try_from(WhiskerValue::Bool(true)), Ok(true));
    assert_eq!(i64::try_from(WhiskerValue::Int(42)), Ok(42));
    assert_eq!(i32::try_from(WhiskerValue::Int(42)), Ok(42));
    assert!(i32::try_from(WhiskerValue::Int(i64::MAX)).is_err());
    assert_eq!(f64::try_from(WhiskerValue::Float(2.5)), Ok(2.5));
    assert_eq!(f64::try_from(WhiskerValue::Int(3)), Ok(3.0));
    assert_eq!(
        String::try_from(WhiskerValue::String("hi".into())),
        Ok("hi".to_string())
    );
    assert_eq!(
        Vec::<u8>::try_from(WhiskerValue::Bytes(vec![1, 2, 3])),
        Ok(vec![1, 2, 3])
    );

    let err = bool::try_from(WhiskerValue::Int(1)).unwrap_err();
    assert!(err.contains("expected Bool"), "got {err:?}");
}

#[test]
fn element_ref_is_copy() {
    with_test_env(|| {
        let r = ElementRef::<()>::new();
        let r2 = r; // would be a use-of-moved-value error if not Copy
        assert_eq!(r.element(), r2.element());
    });
}

#[test]
fn disposed_ref_rejects_commands_and_reports_unbound() {
    with_test_env(|| {
        let owner = Owner::new(None);
        let input = owner.with(|| {
            let input = ElementRef::new();
            let _ = render! { XRefTarget(element_ref: input, value: "x") };
            input
        });
        assert!(input.is_bound());
        owner.dispose();

        assert_eq!(
            input.command("blur", whisker::WhiskerValue::Null),
            Err(RefError::NotBound)
        );
        assert_eq!(
            input.command("focus", whisker::WhiskerValue::Null),
            Err(RefError::NotBound)
        );
        assert_eq!(input.element(), None);
        assert!(!input.is_bound());
        assert_eq!(format!("{input:?}"), "ElementRef { element: None }");
    });
}

/// Mounts one built-in element bound to the given ref.
type Mount = fn(ElementRef) -> Element;

fn builtin_mounts() -> [(&'static str, Mount); 3] {
    [
        ("View", |r| render! { View(element_ref: r) }),
        ("Text", |r| render! { Text(element_ref: r, value: "x") }),
        ("ScrollView", |r| render! { ScrollView(element_ref: r) }),
    ]
}

#[test]
fn unmounting_a_builtin_element_unbinds_its_ref() {
    for (name, mount) in builtin_mounts() {
        with_test_env(|| {
            let r = ElementRef::<()>::new();
            let bound = r.bound();
            let shown = RwSignal::new(true);
            let _root = render! {
                View() {
                    Show(when: move || shown.get()) { {mount(r)} }
                }
            };
            flush();
            assert!(r.is_bound(), "{name} binds on mount");

            shown.set(false);
            flush();
            assert_eq!(r.element(), None, "{name} unbinds on unmount");
            assert!(!bound.get(), "{name} reports the unmount reactively");
            assert_eq!(
                r.command("scrollTo", whisker::WhiskerValue::Null),
                Err(RefError::NotBound)
            );
        });
    }
}

#[test]
fn swapping_builtin_branches_keeps_the_shared_ref_on_the_new_branch() {
    for (name, mount) in builtin_mounts() {
        with_test_env(|| {
            let r = ElementRef::<()>::new();
            let first = RwSignal::new(true);
            let mounted = Rc::new(RefCell::new(Vec::new()));
            let branch = {
                let mounted = Rc::clone(&mounted);
                move || {
                    let element = mount(r);
                    mounted.borrow_mut().push(element);
                    element
                }
            };
            let other = branch.clone();
            let _root = render! {
                View() {
                    Show(when: move || first.get(), fallback: other) { {branch()} }
                }
            };
            flush();
            assert_eq!(r.element(), mounted.borrow().last().copied());

            first.set(false);
            flush();
            assert_eq!(mounted.borrow().len(), 2, "{name} branch swapped");
            assert_eq!(r.element(), mounted.borrow().last().copied(), "{name}");

            first.set(true);
            flush();
            assert_eq!(mounted.borrow().len(), 3, "{name} branch swapped back");
            assert_eq!(r.element(), mounted.borrow().last().copied(), "{name}");
        });
    }
}
