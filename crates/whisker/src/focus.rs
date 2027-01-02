//! The field that has the keyboard focus, for code that takes the focus away or gives it back
//! without knowing the component, such as a router during a transition.
//!
//! A component for text input reports with [`note_focused`] and [`note_blurred`], and
//! [`focused`] returns the one that has the focus. Blurring exactly that field cannot reach one
//! that the next screen focused in the meantime.
//!
//! ```ignore
//! impl Focusable for Field {
//!     fn focus(&self) { self.view.focus(); }
//!     fn blur(&self) { self.view.blur(); }
//! }
//!
//! #[component]
//! pub fn field(#[prop(default = ElementRef::new())] element_ref: ElementRef<Field>) -> Element {
//!     render! {
//!         FieldView(
//!             element_ref: element_ref.view,
//!             on_focus: move |()| note_focused(element_ref),
//!             on_blur: move |()| note_blurred(element_ref),
//!         )
//!     }
//! }
//! ```

use std::cell::RefCell;
use std::rc::Rc;

use whisker_runtime::view::Element;

use crate::__view::Named;
use crate::element_ref::ElementRef;

/// A View or a component that can have the keyboard focus.
pub trait Focusable {
    /// Takes the focus, which shows the keyboard on a phone.
    fn focus(&self);
    /// Gives the focus up, if the field has it.
    fn blur(&self);
}

/// The field that had the focus when [`focused`] was called.
///
/// Both operations do nothing once the field has left the screen.
#[derive(Clone)]
pub struct Focused {
    reference: ElementRef,
    target: Rc<dyn Focusable>,
}

impl Focused {
    /// Gives the focus back to the field.
    pub fn focus(&self) {
        self.target.focus();
    }

    /// Takes the focus away from the field.
    pub fn blur(&self) {
        self.target.blur();
    }
}

whisker_runtime::window_local! {
    /// Paired with the element that took focus, because a ref can be rebound
    /// to a replacement element that never had it.
    static FOCUSED_FIELD: RefCell<Option<(Focused, Element)>> = RefCell::default();
}

/// Records that the field `reference` points at has the focus. It does nothing while the
/// reference points at no element.
///
/// # Panics
///
/// Outside a window.
pub fn note_focused<T: Focusable + Named>(reference: ElementRef<T>) {
    let target = Rc::new(reference.__value());
    let reference: ElementRef = reference.into();
    if let Some(element) = reference.element() {
        let focused = Focused { reference, target };
        FOCUSED_FIELD.with(|current| current.replace(Some((focused, element))));
    }
}

/// Records that the field `reference` points at lost the focus. It does nothing when another
/// field already has it.
pub fn note_blurred(reference: impl Into<ElementRef>) {
    let reference = reference.into();
    FOCUSED_FIELD.with_existing(|current| {
        current
            .borrow_mut()
            .take_if(|(focused, _)| focused.reference == reference)
    });
}

/// The field that has the focus in the window that the caller belongs to.
///
/// # Panics
///
/// Outside a window, for example in a value of `runtime_local!`.
pub fn focused() -> Option<Focused> {
    FOCUSED_FIELD.with(|current| {
        let mut current = current.borrow_mut();
        current.take_if(|(focused, element)| focused.reference.element() != Some(*element));
        current.as_ref().map(|(focused, _)| focused.clone())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy)]
    struct Field;

    impl Named for Field {
        fn create() -> Self {
            Self
        }
    }

    impl Focusable for Field {
        fn focus(&self) {}
        fn blur(&self) {}
    }

    fn bound_ref() -> ElementRef<Field> {
        let field = ElementRef::<Field>::new();
        ElementRef::<()>::from(field).__bind(Element::from_raw(42));
        field
    }

    fn focused_element() -> Option<ElementRef> {
        focused().map(|focused| focused.reference)
    }

    fn is_empty() -> bool {
        FOCUSED_FIELD.with(|current| current.borrow().is_none())
    }

    #[test]
    fn unmounting_old_input_preserves_new_focus() {
        crate::test::__in_window(|| {
            let owner = whisker_runtime::reactive::Owner::new(None);
            owner.with(|| {
                let old = bound_ref();
                let current = bound_ref();
                note_focused(old);
                note_focused(current);
                ElementRef::<()>::from(old).__unbind();
                assert_eq!(focused_element(), Some(current.into()));
                note_focused(old);
                assert_eq!(focused_element(), Some(current.into()));
                ElementRef::<()>::from(current).__unbind();
                assert!(is_empty());
                assert_eq!(focused_element(), None);
            });
            owner.dispose();
        });
    }

    #[test]
    fn disposed_input_is_removed_even_without_an_unmount_notification() {
        crate::test::__in_window(|| {
            let owner = whisker_runtime::reactive::Owner::new(None);
            let input = owner.with(bound_ref);
            note_focused(input);
            owner.dispose();
            assert_eq!(focused_element(), None);
            assert!(is_empty());
            note_focused(input);
            assert!(is_empty());
        });
    }
}
