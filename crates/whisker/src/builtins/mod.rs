use crate::__view::{Named, PointsAt, bind};
use crate::{ElementRef, ElementTag, TextQueryError, TextRange, TextRect};
use whisker_runtime::event::{
    AnimationEvent, ScrollEvent, SelectionChangeEvent, TextLayoutEvent, TouchEvent, WheelEvent,
    bind_typed, bind_unit,
};
use whisker_runtime::reactive::{Signal, effect};
use whisker_runtime::text_query::{TextQuery, TextQueryOutput};
use whisker_runtime::value::WhiskerValue;
use whisker_runtime::view::{
    BindType, Element, append_child, apply_accessibility, apply_attr, apply_attr_bool,
    apply_element_id, apply_text_max_lines, create_element, create_phantom_element,
    enable_text_geometry, request_text_query, set_attribute_bool, set_attribute_object,
    set_text_selection, try_invoke_element_command,
};

// A trait, not `macro_rules!`: RA's method-completion does NOT
// surface methods produced by a `macro_rules!` expansion inside an
// `impl` block, whereas trait methods are first-class items it
// indexes — provided the trait is in scope. `render!` imports it through
// `__tags` for built-ins and through the common `__element_builder`
// re-export for module components. End-to-end guard:
// `crates/whisker-macros/tests/ra_completion.rs`.

/// Shared builder methods for built-in and module element tags.
///
/// Each method consumes `self` and returns it, so calls chain:
/// `View::builder().style(…).on_tap(…).build()`. Reactive-capable
/// attributes accept any `Into<Signal<T>>` (a static value, a
/// `ReadSignal`, an `RwSignal`, …) and re-apply on change.
pub trait ElementBuilder: Sized {
    /// The underlying runtime element handle. Implemented by each
    /// tag struct as `self.handle`.
    #[doc(hidden)]
    fn __element(&self) -> Element;

    // ---- Styling ----------------------------------------------------

    /// Structured CSS declarations.
    ///
    /// Accepts any value that converts into [`crate::Style`] — a
    /// [`whisker_css::Css`] builder, or a reactive
    /// [`ReadSignal`](crate::ReadSignal) / [`RwSignal`](crate::RwSignal)
    /// carrying `Css`. Reactive variants re-apply the declarations via the
    /// element's internal `effect` whenever the underlying
    /// signal changes.
    ///
    /// ```ignore
    /// View(style: css!(padding: px(8), background_color: Color::hex(0xff0000)))
    /// View(style: Css::new().padding(px(8)).background_color(Color::hex(0xff0000)))
    /// View(style: computed(move || Css::new().opacity(alpha.get())))
    /// ```
    fn style<V>(self, v: V) -> Self
    where
        V: Into<crate::Style>,
    {
        crate::apply_style(self.__element(), v);
        self
    }

    // ---- Common semantics (shared by all elements) ------------------

    /// Stable identifier surfaced through event target metadata.
    fn id<V>(self, v: V) -> Self
    where
        V: Into<Signal<String>>,
    {
        apply_element_id(self.__element(), v);
        self
    }

    /// Common accessibility semantics for built-in and module elements.
    fn accessibility<V>(self, v: V) -> Self
    where
        V: Into<Signal<crate::Accessibility>>,
    {
        apply_accessibility(self.__element(), v);
        self
    }

    // Capture listeners fire root-to-target and bubble listeners fire
    // target-to-root. `catch` stops propagation at that listener. The
    // retained Rust scene performs hit testing and event propagation, so
    // these semantics are identical on every Host.

    /// `tap` — pointer-source-independent activation (won't fire if the
    /// pointer moved far). Mouse, touch, and pen input all reach this handler,
    /// so it is the normal cross-Host choice for buttons and navigation.
    /// Bubble phase, lets the event continue up the chain.
    ///
    /// The closure receives a [`TouchEvent`] with the tap
    /// coordinates and target metadata. For "stop propagation"
    /// semantics use [`on_tap_catch`](Self::on_tap_catch);
    /// for the down-pass capture phase, the `on_capture_tap*`
    /// variants.
    ///
    /// ```ignore
    /// View(on_tap: move |e| println!("tap at {:?}", e.detail))
    /// ```
    fn on_tap<F: Fn(TouchEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "tap", BindType::Bind, f);
        self
    }
    /// `tap`, bubble phase — **stops** propagation at this element.
    fn on_tap_catch<F: Fn(TouchEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "tap", BindType::Catch, f);
        self
    }
    /// `tap`, capture phase (fires before descendants) — doesn't stop.
    fn on_capture_tap<F: Fn(TouchEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "tap", BindType::CaptureBind, f);
        self
    }
    /// `tap`, capture phase — **stops** propagation before it reaches
    /// the target.
    fn on_capture_tap_catch<F: Fn(TouchEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "tap", BindType::CaptureCatch, f);
        self
    }

    /// `longpress` — fires while the pointer remains held past the hold
    /// threshold without moving far. Receives the touch coordinates and
    /// target metadata. Bubble phase, lets the event continue up the chain.
    ///
    /// ```ignore
    /// View(on_longpress: move |e| println!("held at {:?}", e.detail))
    /// ```
    fn on_longpress<F: Fn(TouchEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "longpress", BindType::Bind, f);
        self
    }
    /// `longpress`, bubble phase — **stops** propagation at this element.
    fn on_longpress_catch<F: Fn(TouchEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "longpress", BindType::Catch, f);
        self
    }
    /// `longpress`, capture phase — doesn't stop propagation.
    fn on_capture_longpress<F: Fn(TouchEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "longpress", BindType::CaptureBind, f);
        self
    }
    /// `longpress`, capture phase — **stops** propagation before it reaches
    /// the target.
    fn on_capture_longpress_catch<F: Fn(TouchEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "longpress", BindType::CaptureCatch, f);
        self
    }

    /// `click` — mouse-compatible activation on the nearest listening node.
    /// A mouse activation emits `tap` first and then `click`; touch and pen
    /// activation emit only `tap`.
    fn on_click<F: Fn(TouchEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "click", BindType::Bind, f);
        self
    }
    /// `click`, bubble phase — **stops** propagation here.
    fn on_click_catch<F: Fn(TouchEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "click", BindType::Catch, f);
        self
    }
    /// `click`, capture phase — doesn't stop.
    fn on_capture_click<F: Fn(TouchEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "click", BindType::CaptureBind, f);
        self
    }
    /// `click`, capture phase — **stops** propagation.
    fn on_capture_click_catch<F: Fn(TouchEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "click", BindType::CaptureCatch, f);
        self
    }

    /// `wheel` — a mouse wheel or trackpad scroll over the element. A catching listener on the
    /// path keeps the Host from scrolling the page or a native scroll view for it; a native
    /// scroll view under the pointer that can still scroll that way takes the wheel first, so
    /// its ancestors do not see it.
    fn on_wheel<F: Fn(WheelEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "wheel", BindType::Bind, f);
        self
    }
    /// `wheel`, bubble phase — **stops** propagation here.
    fn on_wheel_catch<F: Fn(WheelEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "wheel", BindType::Catch, f);
        self
    }
    /// `wheel`, capture phase — doesn't stop.
    fn on_capture_wheel<F: Fn(WheelEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "wheel", BindType::CaptureBind, f);
        self
    }
    /// `wheel`, capture phase — **stops** propagation.
    fn on_capture_wheel_catch<F: Fn(WheelEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "wheel", BindType::CaptureCatch, f);
        self
    }

    /// `touchstart` — finger touches the surface.
    fn on_touchstart<F: Fn(TouchEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "touchstart", BindType::Bind, f);
        self
    }
    /// `touchstart`, bubble phase — **stops** propagation here.
    fn on_touchstart_catch<F: Fn(TouchEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "touchstart", BindType::Catch, f);
        self
    }
    /// `touchstart`, capture phase — doesn't stop.
    fn on_capture_touchstart<F: Fn(TouchEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "touchstart", BindType::CaptureBind, f);
        self
    }
    /// `touchstart`, capture phase — **stops** propagation.
    fn on_capture_touchstart_catch<F: Fn(TouchEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "touchstart", BindType::CaptureCatch, f);
        self
    }

    /// `touchmove` — finger moves on the surface.
    fn on_touchmove<F: Fn(TouchEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "touchmove", BindType::Bind, f);
        self
    }
    /// `touchmove`, bubble phase — **stops** propagation here.
    fn on_touchmove_catch<F: Fn(TouchEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "touchmove", BindType::Catch, f);
        self
    }
    /// `touchmove`, capture phase — doesn't stop.
    fn on_capture_touchmove<F: Fn(TouchEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "touchmove", BindType::CaptureBind, f);
        self
    }
    /// `touchmove`, capture phase — **stops** propagation.
    fn on_capture_touchmove_catch<F: Fn(TouchEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "touchmove", BindType::CaptureCatch, f);
        self
    }

    /// `touchend` — finger leaves the surface.
    fn on_touchend<F: Fn(TouchEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "touchend", BindType::Bind, f);
        self
    }
    /// `touchend`, bubble phase — **stops** propagation here.
    fn on_touchend_catch<F: Fn(TouchEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "touchend", BindType::Catch, f);
        self
    }
    /// `touchend`, capture phase — doesn't stop.
    fn on_capture_touchend<F: Fn(TouchEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "touchend", BindType::CaptureBind, f);
        self
    }
    /// `touchend`, capture phase — **stops** propagation.
    fn on_capture_touchend_catch<F: Fn(TouchEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "touchend", BindType::CaptureCatch, f);
        self
    }

    /// `touchcancel` — touch interrupted by the system / a gesture.
    fn on_touchcancel<F: Fn(TouchEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "touchcancel", BindType::Bind, f);
        self
    }
    /// `touchcancel`, bubble phase — **stops** propagation here.
    fn on_touchcancel_catch<F: Fn(TouchEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "touchcancel", BindType::Catch, f);
        self
    }
    /// `touchcancel`, capture phase — doesn't stop.
    fn on_capture_touchcancel<F: Fn(TouchEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "touchcancel", BindType::CaptureBind, f);
        self
    }
    /// `touchcancel`, capture phase — **stops** propagation.
    fn on_capture_touchcancel_catch<F: Fn(TouchEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "touchcancel", BindType::CaptureCatch, f);
        self
    }

    // ---- Events: animation / transition → `AnimationEvent` ----------

    /// `animationstart` — keyframe animation began.
    fn on_animationstart<F: Fn(AnimationEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "animationstart", BindType::Bind, f);
        self
    }

    /// `animationend` — keyframe animation completed.
    fn on_animationend<F: Fn(AnimationEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "animationend", BindType::Bind, f);
        self
    }

    /// `animationcancel` — keyframe animation interrupted.
    fn on_animationcancel<F: Fn(AnimationEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "animationcancel", BindType::Bind, f);
        self
    }

    /// `animationiteration` — keyframe animation cycle boundary.
    fn on_animationiteration<F: Fn(AnimationEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "animationiteration", BindType::Bind, f);
        self
    }

    /// `transitionstart` — transition animation began.
    fn on_transitionstart<F: Fn(AnimationEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "transitionstart", BindType::Bind, f);
        self
    }

    /// `transitionend` — transition animation completed.
    fn on_transitionend<F: Fn(AnimationEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "transitionend", BindType::Bind, f);
        self
    }

    /// `transitioncancel` — transition animation interrupted.
    fn on_transitioncancel<F: Fn(AnimationEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.__element(), "transitioncancel", BindType::Bind, f);
        self
    }

    // ---- Children ---------------------------------------------------

    /// Append a child handle.
    fn child(self, child: Element) -> Self {
        append_child(self.__element(), child);
        self
    }

    // ---- Ref --------------------------------------------------------

    /// Lets an [`ElementRef`] point at this element. `render!` passes the `element_ref:` argument
    /// here (`View(element_ref: my_ref) { … }`).
    fn element_ref(self, r: ElementRef) -> Self {
        bind(r, self.__element());
        self
    }
}

/// `<view>` — Whisker's basic layout primitive:
/// a rectangular box that lays out children with CSS flexbox
/// (`<View>` in React Native, `<div>` on the web).
///
/// Use `view` for any non-text grouping or layout. `view` is also the
/// right tag for touch targets; attach `on_tap` or `on_click` there.
///
/// ```ignore
/// render! {
///     View(
///         style: css!(flex_direction: FlexDirection::Column, padding: px(16)),
///         on_tap: move |_| println!("tapped"),
///     ) {
///         Text(value: "Title")
///         Text(value: "Subtitle")
///     }
/// }
/// ```
pub struct View {
    handle: Element,
}
impl View {
    pub fn builder() -> Self {
        Self {
            handle: create_element(ElementTag::View),
        }
    }

    pub fn build(self) -> Element {
        self.handle
    }

    pub fn body(self, compose: impl FnOnce(&mut crate::ChildrenBuilder)) -> Self {
        let mut body = crate::ChildrenBuilder::new();
        compose(&mut body);
        body.finish().attach_to(self.handle);
        self
    }
}
impl ElementBuilder for View {
    fn __element(&self) -> Element {
        self.handle
    }
}

/// A paragraph containing styled Text runs and atomic View or Image children.
///
/// `value` precedes children. Nested Text shares this paragraph's line layout;
/// a View inside Text starts an independent layout subtree. Set box and paragraph
/// properties on the outer Text, and font, color, background, and decoration on
/// inner Text. Selection and range commands address the outer paragraph only.
///
/// ```no_run
/// # use whisker::prelude::*;
/// # use whisker::css::FontWeight;
/// render! {
///     Text(selectable: true) {
///         Text(value: "Hello ")
///         Text(value: "world", style: Css::new().font_weight(FontWeight::Bold))
///         View(style: Css::new().width(px(16)).height(px(16))) {
///             Text(value: "!")
///         }
///     }
/// };
/// ```
///
/// An [`ElementRef`] of this type selects text and asks for it. Ranges are in UTF-16 code units
/// of the paragraph.
#[derive(Clone, Copy)]
pub struct Text {
    placed: ElementRef,
}

impl Text {
    pub fn builder() -> TextBuilder {
        let handle = create_element(ElementTag::Text);
        let value_node = create_element(ElementTag::RawText);
        append_child(handle, value_node);
        TextBuilder { handle, value_node }
    }

    /// Selects `range` with the next frame.
    pub fn set_selection(&self, range: TextRange) -> Result<(), TextQueryError> {
        set_text_selection(self.element()?, Some(range))
    }

    /// Removes the selection with the next frame.
    pub fn clear_selection(&self) -> Result<(), TextQueryError> {
        set_text_selection(self.element()?, None)
    }

    /// The selected text of what is on screen.
    pub async fn selected_text(&self) -> Result<String, TextQueryError> {
        match request_text_query(self.element()?, TextQuery::SelectedText).await? {
            TextQueryOutput::Text(text) => Ok(text),
            _ => Err(unexpected_text_output()),
        }
    }

    /// The visible rectangles of `range`, relative to the content of the paragraph.
    pub async fn bounding_rects(&self, range: TextRange) -> Result<Vec<TextRect>, TextQueryError> {
        match request_text_query(self.element()?, TextQuery::BoundingRects(range)).await? {
            TextQueryOutput::Rects(rects) => Ok(rects),
            _ => Err(unexpected_text_output()),
        }
    }

    fn element(&self) -> Result<Element, TextQueryError> {
        self.placed.element().ok_or(TextQueryError::NotBound)
    }
}

fn unexpected_text_output() -> TextQueryError {
    TextQueryError::Host("unexpected text query result".into())
}

impl Named for Text {
    fn create() -> Self {
        Self {
            placed: ElementRef::new(),
        }
    }
}

/// Returned by [`Text::builder`].
pub struct TextBuilder {
    handle: Element,
    value_node: Element,
}

impl TextBuilder {
    pub fn build(self) -> Element {
        self.handle
    }

    /// Appends inline content after the optional `value` prefix.
    pub fn body(self, compose: impl FnOnce(&mut crate::ChildrenBuilder)) -> Self {
        let mut body = crate::ChildrenBuilder::new();
        compose(&mut body);
        body.finish().attach_to(self.handle);
        self
    }
}
impl ElementBuilder for TextBuilder {
    fn __element(&self) -> Element {
        self.handle
    }
}
impl TextBuilder {
    /// `value` — the text string (reactive-capable).
    pub fn value<V>(self, v: V) -> Self
    where
        V: ::std::convert::Into<Signal<::std::string::String>>,
    {
        apply_attr(self.value_node, "text", v);
        self
    }

    /// Reports visible UTF-16 line ranges after the Host accepts a changed layout.
    pub fn on_text_layout<F: Fn(TextLayoutEvent) + 'static>(self, callback: F) -> Self {
        bind_typed(self.handle, "textlayout", BindType::Bind, callback);
        self
    }

    /// Lets a reference point at this element, and keeps the geometry of the paragraph for
    /// [`Text::bounding_rects`].
    pub fn element_ref(self, reference: impl PointsAt<Text>) -> Self {
        enable_text_geometry(self.handle);
        let (reference, text) = reference.parts();
        bind(reference, self.handle);
        if let Some(text) = text {
            bind(text.placed, self.handle);
        }
        self
    }

    /// Enables native text selection on this paragraph.
    pub fn selectable<V: Into<Signal<bool>>>(self, value: V) -> Self {
        apply_attr_bool(self.handle, "selectable", value);
        self
    }

    /// Reports the paragraph selection in UTF-16 offsets.
    pub fn on_selection_change<F: Fn(SelectionChangeEvent) + 'static>(self, callback: F) -> Self {
        bind_typed(self.handle, "selectionchange", BindType::Bind, callback);
        self
    }

    /// Maximum displayed line count. `0` restores the unlimited default.
    pub fn max_lines<V>(self, value: V) -> Self
    where
        V: ::std::convert::Into<Signal<u32>>,
    {
        apply_text_max_lines(self.handle, value);
        self
    }
}

/// `<scroll-view>` — scrollable container.
///
/// Use `ScrollView` for content the user should be able to pan
/// past the viewport. For long, *virtualised* lists where only
/// the visible items should hold platform views, reach for
/// [`List`] instead — `ScrollView` keeps every child mounted.
/// Direction defaults to `Vertical`; flip with
/// [`axis`](ScrollViewBuilder::axis). A vertical `ScrollView` can offer the platform's
/// pull-to-refresh gesture through [`on_refresh`](ScrollViewBuilder::on_refresh).
///
/// ```ignore
/// render! {
///     ScrollView {
///         style: css!(flex_grow: 1.0),
///         axis: ScrollAxis::Vertical,
///         on_scroll: |e| println!("y = {}", e.detail.scroll_top),
///         View { /* ... long content ... */ }
///     }
/// }
/// ```
///
/// An [`ElementRef`] of this type scrolls it from code. Both functions do nothing while it is
/// not on screen.
///
/// ```ignore
/// let page = ElementRef::<ScrollView>::new();
/// render! {
///     ScrollView(element_ref: page) { /* ... */ }
///     Text(value: "Top", on_tap: move |_| page.scroll_to(0.0, true))
/// }
/// ```
#[derive(Clone, Copy)]
pub struct ScrollView {
    placed: ElementRef,
}

impl ScrollView {
    pub fn builder() -> ScrollViewBuilder {
        ScrollViewBuilder {
            handle: create_element(ElementTag::ScrollView),
            refresh: RefreshBinding::default(),
        }
    }

    /// Scrolls to `offset` along the axis, in logical pixels. `smooth` animates it.
    pub fn scroll_to(&self, offset: f64, smooth: bool) {
        self.scroll("scrollTo", offset, smooth);
    }

    /// Scrolls by `offset` from the current position along the axis, in logical pixels. `smooth`
    /// animates it.
    pub fn scroll_by(&self, offset: f64, smooth: bool) {
        self.scroll("scrollBy", offset, smooth);
    }

    fn scroll(&self, command: &str, offset: f64, smooth: bool) {
        if let Some(element) = self.placed.element() {
            let _ = try_invoke_element_command(
                element,
                command,
                WhiskerValue::map([
                    ("offset", WhiskerValue::Float(offset)),
                    ("smooth", WhiskerValue::Bool(smooth)),
                ]),
            );
        }
    }
}

impl Named for ScrollView {
    fn create() -> Self {
        Self {
            placed: ElementRef::new(),
        }
    }
}

/// Returned by [`ScrollView::builder`].
pub struct ScrollViewBuilder {
    handle: Element,
    refresh: RefreshBinding,
}

impl ScrollViewBuilder {
    /// Lets a reference point at this element.
    pub fn element_ref(self, reference: impl PointsAt<ScrollView>) -> Self {
        let (reference, view) = reference.parts();
        bind(reference, self.handle);
        if let Some(view) = view {
            bind(view.placed, self.handle);
        }
        self
    }

    pub fn build(self) -> Element {
        self.handle
    }

    pub fn body(self, compose: impl FnOnce(&mut crate::ChildrenBuilder)) -> Self {
        let mut body = crate::ChildrenBuilder::new();
        compose(&mut body);
        body.finish().attach_to(self.handle);
        self
    }
}
impl ElementBuilder for ScrollViewBuilder {
    fn __element(&self) -> Element {
        self.handle
    }
}
impl ScrollViewBuilder {
    /// Logical scroll axis (vertical by default).
    pub fn axis<V>(self, v: V) -> Self
    where
        V: ::std::convert::Into<Signal<crate::ScrollAxis>>,
    {
        apply_attr(self.handle, "scroll-orientation", v);
        self
    }

    /// Enables item-aligned settling for carousels and pagers.
    pub fn snap<V>(self, snap: V) -> Self
    where
        V: ::std::convert::Into<Signal<crate::ScrollSnap>>,
    {
        let apply = |snap: crate::ScrollSnap| {
            set_attribute_object(
                self.handle,
                "item-snap",
                &[
                    ("factor".to_string(), snap.factor()),
                    ("offset".to_string(), snap.offset()),
                ],
            );
        };
        match snap.into() {
            Signal::Stored(value) => value.with(|value| apply(*value)),
            Signal::Dynamic(value) => {
                let handle = self.handle;
                effect(move || {
                    let snap = value.get();
                    set_attribute_object(
                        handle,
                        "item-snap",
                        &[
                            ("factor".to_string(), snap.factor()),
                            ("offset".to_string(), snap.offset()),
                        ],
                    );
                });
            }
        }
        self
    }

    /// Controls whether one scroll gesture may pass intermediate snap
    /// points. [`ScrollSnapStop::Always`](crate::attrs::ScrollSnapStop::Always)
    /// is useful for pagers and manga readers that advance one page at a time.
    pub fn scroll_snap_stop<V>(self, value: V) -> Self
    where
        V: ::std::convert::Into<Signal<crate::attrs::ScrollSnapStop>>,
    {
        apply_attr(self.handle, "scroll-snap-stop", value);
        self
    }

    /// Enables or disables user-driven scrolling.
    pub fn scroll_enabled<V>(self, v: V) -> Self
    where
        V: ::std::convert::Into<Signal<bool>>,
    {
        apply_attr_bool(self.handle, "enable-scroll", v);
        self
    }

    /// Shows or hides the platform scroll indicator (shown by default).
    pub fn show_scroll_indicator<V>(self, v: V) -> Self
    where
        V: ::std::convert::Into<Signal<bool>>,
    {
        apply_attr_bool(self.handle, "show-scroll-indicator", v);
        self
    }

    // ---- scroll events (bind only) ------------------------------

    /// `scroll` — fired continuously while scrolling. The
    /// [`ScrollEvent`] `detail` carries the current offset, content
    /// size, per-event delta, and drag state. Android/iOS also notify at drag
    /// begin/end without offset movement, with release velocity and cancellation
    /// in [`crate::event::ScrollDetail`]. This allows app-owned paging with an instant
    /// [`ScrollView::scroll_to`].
    pub fn on_scroll<F: Fn(ScrollEvent) + 'static>(self, f: F) -> Self {
        bind_typed(self.handle, "scroll", BindType::Bind, f);
        self
    }

    /// Enables the platform's native pull-to-refresh control and calls `f`
    /// when the user triggers it.
    ///
    /// iOS attaches a `UIRefreshControl` and Android wraps the scroller in a
    /// `SwipeRefreshLayout`; both appear only while the axis is vertical.
    /// Web and desktop Hosts accept the configuration without showing a
    /// control. The indicator stays visible while [`refreshing`](Self::refreshing)
    /// is `true` after `f` returns, so start asynchronous work in `f`, set the
    /// bound signal to `true`, and reset it to `false` when the work finishes.
    /// Without a `refreshing` binding the indicator hides as soon as `f`
    /// returns.
    ///
    /// ```ignore
    /// let refreshing = RwSignal::new(false);
    /// render! {
    ///     ScrollView(
    ///         refreshing: refreshing,
    ///         on_refresh: move || {
    ///             refreshing.set(true);
    ///             whisker::task::spawn_local(async move {
    ///                 reload().await;
    ///                 refreshing.set(false);
    ///             });
    ///         },
    ///     ) { /* ... */ }
    /// }
    /// ```
    pub fn on_refresh<F: Fn() + 'static>(self, f: F) -> Self {
        self.refresh.on_refresh(self.handle, f);
        self
    }

    /// Shows the native refresh indicator while `true`.
    ///
    /// Setting it to `true` outside a pull starts the indicator
    /// programmatically. It has a visible effect only together with
    /// [`on_refresh`](Self::on_refresh).
    pub fn refreshing<V>(self, v: V) -> Self
    where
        V: ::std::convert::Into<Signal<bool>>,
    {
        self.refresh.refreshing(self.handle, v);
        self
    }
}

/// Pull-to-refresh wiring shared by [`ScrollView`] and [`List`], whose
/// handle is the same ScrollView element.
#[derive(Clone, Default)]
struct RefreshBinding(::std::rc::Rc<::std::cell::Cell<Option<Signal<bool>>>>);

impl RefreshBinding {
    fn on_refresh<F: Fn() + 'static>(&self, handle: Element, f: F) {
        set_attribute_bool(handle, "enable-refresh", true);
        let refreshing = self.0.clone();
        bind_unit(handle, "refresh", BindType::Bind, move || {
            // The Host is already refreshing; recording that lets the
            // `false` written below survive the scene's unchanged-value
            // coalescing instead of leaving the indicator spinning.
            set_attribute_bool(handle, "refreshing", true);
            f();
            let current = refreshing
                .get()
                .and_then(|value| value.try_get_untracked())
                .unwrap_or(false);
            set_attribute_bool(handle, "refreshing", current);
        });
    }

    fn refreshing<V>(&self, handle: Element, v: V)
    where
        V: ::std::convert::Into<Signal<bool>>,
    {
        let value = v.into();
        self.0.set(Some(value));
        apply_attr_bool(handle, "refreshing", value);
    }
}

#[path = "list.rs"]
mod virtual_list;
pub use virtual_list::*;

/// `<fragment>` — *transparent grouping container*. Mounts as a
/// phantom element ([`create_phantom_element`]) the runtime
/// tracks in its mirror but never forwards to Host. Children
/// appended under a fragment are hoisted to the fragment's
/// nearest non-phantom ancestor in the Host tree, in source
/// order — so on screen the fragment is *invisible*, while in
/// user code it serves as a stable grouping point for reactive
/// children.
///
/// **What it's for**: Whisker's `For` / `Show` control flow
/// (`for_each` / `show`) both `return` a fragment. Any
/// user-defined control flow follows the same pattern — a
/// function that allocates a fragment, installs an effect, and
/// mutates the fragment's children — so a custom control flow
/// looks and feels exactly like the built-in `For` / `Show`.
///
/// **Restrictions**: a fragment carries no styling, attributes,
/// or event listeners — those would have no Host element to
/// attach to. The builder exposes only `.child(...)`. Fragments
/// inside a `<list>` are not supported (use the list builder's
/// `each` / `key` / `children` render-props instead).
pub struct Fragment {
    handle: Element,
}
impl Fragment {
    pub fn builder() -> Self {
        Self {
            handle: create_phantom_element(),
        }
    }

    pub fn build(self) -> Element {
        self.handle
    }

    pub fn body(self, compose: impl FnOnce(&mut crate::ChildrenBuilder)) -> Self {
        let mut body = crate::ChildrenBuilder::new();
        compose(&mut body);
        body.finish().attach_to(self.handle);
        self
    }
}
impl ElementBuilder for Fragment {
    fn __element(&self) -> Element {
        self.handle
    }
}

/// Inline content replacing a paragraph's hidden suffix when it overflows.
pub struct InlineTruncation {
    handle: Element,
}

impl InlineTruncation {
    pub fn builder() -> Self {
        let handle = create_element(ElementTag::View);
        whisker_runtime::view::mark_inline_truncation(handle);
        Self { handle }
    }

    pub fn build(self) -> Element {
        self.handle
    }

    pub fn body(self, compose: impl FnOnce(&mut crate::ChildrenBuilder)) -> Self {
        let paragraph = Text::builder().body(compose).build();
        append_child(self.handle, paragraph);
        self
    }
}

impl ElementBuilder for InlineTruncation {
    fn __element(&self) -> Element {
        self.handle
    }
}
