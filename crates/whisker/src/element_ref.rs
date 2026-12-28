//! [`ElementRef`], which points at an element, and the handles built on it.

use std::ops::Deref;

use whisker_runtime::reactive::{RwSignal, Signal, computed};
use whisker_runtime::view::Element;

use whisker_runtime::value::WhiskerValue;

use crate::__view::{Named, Referent};

/// Errors that can surface from imperative element-method dispatch.
///
/// Returned by [`ElementRef::command`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RefError {
    /// Ref isn't bound to a mounted element. Either the component
    /// hasn't been rendered yet, or it has unmounted. Most UI
    /// fire-and-forget callers want to silently ignore this — that's
    /// what `let _ = sys.command(...);` inside a bridge `effect`
    /// provides.
    NotBound,
    /// Platform side surfaced a dispatch error (unknown method, type
    /// mismatch, platform-side exception, …). The `message` is the
    /// bridge's verbatim UTF-8 description.
    DispatchFailed {
        /// Command name rejected by the runtime or Host.
        method: String,
        /// Diagnostic supplied by the rejecting layer.
        message: String,
    },
}

impl std::fmt::Display for RefError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RefError::NotBound => f.write_str("ref is not bound to a mounted element"),
            RefError::DispatchFailed { method, message } => {
                write!(f, "platform method `{method}` failed: {message}")
            }
        }
    }
}

impl std::error::Error for RefError {}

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

    /// Queues a one-way command on the bound element.
    ///
    /// The command is schema-validated and ordered with the next frame. A
    /// successful return means it was enqueued; Host execution happens later
    /// and cannot synchronously return a value.
    /// Returns [`RefError::NotBound`] after unmount or owner disposal.
    pub fn command(&self, command: &str, parameters: WhiskerValue) -> Result<(), RefError> {
        let Some(element) = self.element() else {
            return Err(RefError::NotBound);
        };
        if !parameters.is_data() {
            return Err(RefError::DispatchFailed {
                method: command.into(),
                message: "element command parameters cannot contain Error values".into(),
            });
        }
        invoke_element_command(element, command, parameters)
    }

    /// Bind the ref to `handle`. Invoked by `#[whisker::platform_
    /// component]`-generated code after `create_element_by_name`.
    ///
    /// Doesn't enforce uniqueness — if author code passes the
    /// same ref to two different element call sites, the last
    /// mount wins. This matches React's `useRef` semantics for
    /// the same reason (the alternative — error on collision —
    /// is more confusing in conditional render flows).
    ///
    /// Framework-internal; intentionally public so the proc macro
    /// can emit calls but **not** to be invoked from author code.
    ///
    /// Uses `try_set` because the same owner that allocated the
    /// underlying signal may also be the one driving `__bind` (when
    /// the ref is created in a component body and then mounted
    /// inside the same component) — that's not a hot path but the
    /// graceful no-op keeps the API symmetric with `__unbind`.
    #[doc(hidden)]
    pub fn __bind(&self, handle: Element) {
        let _ = self.inner.try_set(Some(handle));
    }

    /// Clear the ref. Invoked at element unmount via the
    /// `on_cleanup(...)` hook emitted by `#[module_element]`
    /// so subsequent commands cannot dispatch against a recycled `Element` ID.
    ///
    /// `try_set` because the underlying signal may have already been
    /// disposed by the time this cleanup fires: `Owner::dispose`
    /// frees the owner's signal nodes (step 4) *before* running
    /// cleanups (step 6). For the typical case (ref allocated in a
    /// parent owner, element mounted in a child owner) this is a
    /// non-issue; for the degenerate case (ref allocated and
    /// mounted in the same owner) `try_set` no-ops gracefully.
    #[doc(hidden)]
    pub fn __unbind(&self) {
        crate::focus::note_blurred(*self);
        let _ = self.inner.try_set(None);
    }
}

fn invoke_element_command(
    handle: Element,
    command: &str,
    parameters: WhiskerValue,
) -> Result<(), RefError> {
    match whisker_runtime::view::try_invoke_element_command(handle, command, parameters) {
        Some(Ok(())) => Ok(()),
        Some(Err(message)) => Err(RefError::DispatchFailed {
            method: command.into(),
            message,
        }),
        None => Err(RefError::DispatchFailed {
            method: command.into(),
            message: format!("element {} has no Host command binding", handle.id()),
        }),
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

/// Imperative handle to a mounted `<scroll-view>`. Allocate with
/// [`ScrollViewHandle::new`], bind via `ScrollView(element_ref: handle.r())`
/// in `render!`, then issue scroll commands.
///
/// `Copy` (the inner `ElementRef` is an arena handle), so it can be
/// captured by value into multiple event closures.
#[derive(Copy, Clone)]
pub struct ScrollViewHandle {
    r: ElementRef,
}

impl ScrollViewHandle {
    /// Allocate a fresh, unbound scroll-view handle.
    pub fn new() -> Self {
        Self {
            r: ElementRef::new(),
        }
    }

    /// The underlying [`ElementRef`] — pass to a `element_ref:` prop to bind
    /// it on mount (`ScrollView(element_ref: handle.r())`).
    pub fn r(&self) -> ElementRef {
        self.r
    }

    /// `scrollTo` — scroll to an absolute `offset` (logical pixels)
    /// along the scroll axis. `smooth` animates the scroll.
    pub fn scroll_to(&self, offset: f64, smooth: bool) {
        let _ = self.r.command(
            "scrollTo",
            WhiskerValue::map([
                ("offset", WhiskerValue::Float(offset)),
                ("smooth", WhiskerValue::Bool(smooth)),
            ]),
        );
    }

    /// `scrollBy` — scroll by a relative `offset` (logical pixels)
    /// from the current position along the scroll axis. `smooth` animates
    /// the scroll.
    pub fn scroll_by(&self, offset: f64, smooth: bool) {
        let _ = self.r.command(
            "scrollBy",
            WhiskerValue::map([
                ("offset", WhiskerValue::Float(offset)),
                ("smooth", WhiskerValue::Bool(smooth)),
            ]),
        );
    }
}

impl Default for ScrollViewHandle {
    fn default() -> Self {
        Self::new()
    }
}

/// Imperative handle to a mounted `<text>`. Allocate with
/// [`TextHandle::new`] and bind via `Text(element_ref: handle.r())` in `render!`.
///
/// `Copy` (the inner `ElementRef` is an arena handle), so it can be
/// captured by value into multiple event closures.
#[derive(Copy, Clone)]
pub struct TextHandle {
    r: ElementRef,
}

impl TextHandle {
    /// Allocate a fresh, unbound text handle.
    pub fn new() -> Self {
        Self {
            r: ElementRef::new(),
        }
    }

    /// Queues a selection in UTF-16 code units on the paragraph root.
    pub fn set_selection(&self, range: crate::TextRange) -> Result<(), crate::TextQueryError> {
        let element = self.r.element().ok_or(crate::TextQueryError::NotBound)?;
        whisker_runtime::view::set_text_selection(element, Some(range))
    }

    /// Clears the paragraph's selection.
    pub fn clear_selection(&self) -> Result<(), crate::TextQueryError> {
        let element = self.r.element().ok_or(crate::TextQueryError::NotBound)?;
        whisker_runtime::view::set_text_selection(element, None)
    }

    /// Reads the selected text from the displayed paragraph without blocking the UI thread.
    pub async fn selected_text(&self) -> Result<String, crate::TextQueryError> {
        use whisker_runtime::text_query::{TextQuery, TextQueryOutput};
        let element = self.r.element().ok_or(crate::TextQueryError::NotBound)?;
        match whisker_runtime::view::request_text_query(element, TextQuery::SelectedText).await? {
            TextQueryOutput::Text(text) => Ok(text),
            _ => Err(crate::TextQueryError::Host(
                "unexpected text query result".into(),
            )),
        }
    }

    /// Returns visible selection rectangles relative to the paragraph's content origin.
    pub async fn bounding_rects(
        &self,
        range: crate::TextRange,
    ) -> Result<Vec<crate::TextRect>, crate::TextQueryError> {
        use whisker_runtime::text_query::{TextQuery, TextQueryOutput};
        let element = self.r.element().ok_or(crate::TextQueryError::NotBound)?;
        match whisker_runtime::view::request_text_query(element, TextQuery::BoundingRects(range))
            .await?
        {
            TextQueryOutput::Rects(rects) => Ok(rects),
            _ => Err(crate::TextQueryError::Host(
                "unexpected text query result".into(),
            )),
        }
    }

    /// The underlying [`ElementRef`] — pass to a `element_ref:` prop to bind it
    /// on mount (`Text(element_ref: handle.r())`).
    pub fn r(&self) -> ElementRef {
        self.r
    }
}

impl Default for TextHandle {
    fn default() -> Self {
        Self::new()
    }
}
