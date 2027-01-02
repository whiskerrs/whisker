//! [`ElementRef`], which points at an element.

use std::ops::Deref;

use whisker_runtime::reactive::{RwSignal, Signal, computed};
use whisker_runtime::view::Element;

use crate::__view::{Named, Referent};

/// Points at an element that `render!` places, before and while it is on screen.
///
/// Without a type it can point at any element. `ElementRef::<Video>::new()` points at a
/// [`#[whisker::view]`](macro@crate::view), or at a component that has the parameter
/// `element_ref: ElementRef<Video>`, and gives access to the fields and methods of `Video`. It
/// converts to an untyped one with `into()`.
///
/// ```ignore
/// let video = ElementRef::<Video>::new();
/// render! {
///     Video(element_ref: video, src: "a.mp4")
///     View(on_tap: move |_| video.seek(0.0)) { Text(value: "Restart") }
/// }
/// ```
///
/// One reference cannot be on two elements at once. When it moves to another element, the
/// signals of the View start over.
pub struct ElementRef<T: 'static = ()> {
    inner: RwSignal<Option<Element>>,
    value: T,
}

impl<T: Copy> Copy for ElementRef<T> {}

impl<T: Copy> Clone for ElementRef<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> PartialEq for ElementRef<T> {
    fn eq(&self, other: &Self) -> bool {
        self.inner == other.inner
    }
}

impl<T> Eq for ElementRef<T> {}

impl<T: Named> Deref for ElementRef<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T: Named> From<ElementRef<T>> for ElementRef {
    fn from(reference: ElementRef<T>) -> Self {
        Self {
            inner: reference.inner,
            value: (),
        }
    }
}

impl<T: Referent> ElementRef<T> {
    /// A reference that points at nothing yet. It belongs to the current Owner.
    pub fn new() -> Self {
        Self {
            inner: RwSignal::new(None),
            value: T::create(),
        }
    }
}

impl<T> ElementRef<T> {
    /// Whether the element is placed. Tracked, unlike [`ElementRef::is_bound`].
    pub fn bound(&self) -> Signal<bool> {
        let inner = self.inner;
        Signal::Dynamic(computed(move || inner.with(|element| element.is_some())))
    }

    #[doc(hidden)]
    pub fn __value(self) -> T {
        self.value
    }
}

impl ElementRef {
    /// Currently-bound `Element` handle, or `None` if the ref hasn't
    /// seen a mount yet, has unmounted, or its owner is disposed. Non-reactive
    /// (uses `get_untracked()`), so calling from inside an
    /// `effect(...)` doesn't subscribe the effect to the binding.
    pub fn element(&self) -> Option<Element> {
        self.inner.try_get_untracked().flatten()
    }

    /// `true` iff bound to a live element right now. Non-reactive.
    /// For reactive observation, use [`bound`](Self::bound).
    pub fn is_bound(&self) -> bool {
        self.element().is_some()
    }

    /// Does nothing when the reference is gone, which happens when both share an Owner.
    #[doc(hidden)]
    pub fn __bind(&self, handle: Element) {
        let _ = self.inner.try_set(Some(handle));
    }

    #[doc(hidden)]
    pub fn __unbind(&self) {
        crate::focus::note_blurred(*self);
        let _ = self.inner.try_set(None);
    }
}

impl<T: Referent> Default for ElementRef<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> std::fmt::Debug for ElementRef<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ElementRef")
            .field("element", &self.inner.try_get_untracked().flatten())
            .finish()
    }
}
