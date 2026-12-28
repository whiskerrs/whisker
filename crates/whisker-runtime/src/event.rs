//! Typed event objects deserialized from the [`WhiskerValue`] body the Rust
//! runtime or a Host hands an event handler.
//!
//!   - [`Event`] — base shape every event carries (`type`,
//!     `timestamp`, `target`, `currentTarget`).
//!   - [`TouchEvent`] — `tap` / `click` / `touchstart` /
//!     `touchmove` / `touchend` / `touchcancel` / `click`. Adds the
//!     primary-touch [`Point`] `detail` plus `touches` /
//!     `changedTouches` arrays.
//!   - [`WheelEvent`] — `wheel`. The pointer's [`Point`] `detail` plus
//!     the scroll deltas.
//!   - [`AnimationEvent`] — `animationstart` / `animationend` / … /
//!     `transitionend`. Adds the animation `detail`.
//!   - [`CustomEvent`] — component state-change events (`scroll`,
//!     input `change`, …). Carries an opaque [`WhiskerValue`]
//!     `detail`.
//!
//! A built-in builder's `on_<event>` method, or a
//! `#[whisker::module_element]` `on_<event>: TouchEvent` prop,
//! receives the event body as a [`WhiskerValue`] and recovers the
//! struct via [`WhiskerValue::deserialize_into`]. Every field is
//! `#[serde(default)]` so a body missing an optional key (or an
//! engine that names one slightly differently) degrades to a
//! zero-valued field rather than dropping the handler call.

use std::collections::BTreeMap;
use std::fmt;

use serde::Deserialize;
use serde::de::{self, DeserializeOwned, Deserializer, MapAccess, Visitor};

use crate::value::WhiskerValue;
use crate::view::{Element, set_event_listener};

/// Re-export so `event::BindType` sits next to `event::bind_typed` /
/// `event::bind_unit` — the propagation type these take. Canonical
/// definition lives in [`crate::view`].
pub use crate::view::BindType;

/// Structured application metadata attached to an element.
///
/// Values use [`WhiskerValue`] so event metadata has the same type model on
/// every Host instead of stringifying booleans and numbers.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(transparent)]
pub struct Dataset(BTreeMap<String, WhiskerValue>);

impl Dataset {
    /// Creates an empty dataset.
    pub const fn new() -> Self {
        Self(BTreeMap::new())
    }

    /// Inserts an arbitrary universal value.
    pub fn value(mut self, key: impl Into<String>, value: WhiskerValue) -> Self {
        self.0.insert(key.into(), value);
        self
    }

    /// Inserts a string value.
    pub fn string(self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.value(key, WhiskerValue::String(value.into()))
    }

    /// Inserts a boolean value.
    pub fn bool(self, key: impl Into<String>, value: bool) -> Self {
        self.value(key, WhiskerValue::Bool(value))
    }

    /// Inserts an integer value.
    pub fn int(self, key: impl Into<String>, value: i64) -> Self {
        self.value(key, WhiskerValue::Int(value))
    }

    /// Inserts a floating-point value.
    pub fn float(self, key: impl Into<String>, value: f64) -> Self {
        self.value(key, WhiskerValue::Float(value))
    }

    /// Returns one value by key.
    pub fn get(&self, key: &str) -> Option<&WhiskerValue> {
        self.0.get(key)
    }

    /// Iterates over entries in stable key order.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &WhiskerValue)> {
        self.0.iter()
    }

    pub(crate) fn as_map(&self) -> &BTreeMap<String, WhiskerValue> {
        &self.0
    }
}

/// Register a **typed** event handler on `handle`.
///
/// The event body crosses the bridge as a [`WhiskerValue`]; this
/// deserializes it into `E` before calling `handler`. Used by the
/// built-in builders' `on_<event>` methods and by
/// `#[whisker::module_element]` for typed `on_<event>: E` props.
///
/// **The handler always fires when the event fires.** "The event
/// happened" is the primary signal; the typed payload is
/// supplementary. So if the body is absent (a bodyless event arrives
/// as [`WhiskerValue::Null`]) or its shape doesn't match `E`, the
/// handler is still called with `E::default()`, and the mismatch is
/// logged with the raw value rather than silently swallowing the whole
/// event.
pub fn bind_typed<E, F>(handle: Element, event_name: &'static str, bind_type: BindType, handler: F)
where
    E: DeserializeOwned + Default + 'static,
    F: Fn(E) + 'static,
{
    set_event_listener(
        handle,
        event_name,
        bind_type,
        Box::new(move |value: WhiskerValue| {
            let ev = value.deserialize_into::<E>().unwrap_or_else(|err| {
                eprintln!(
                    "[whisker] event `{event_name}`: payload did not deserialize into `{}`: \
                     {err} (raw: {value:?}); calling handler with default",
                    std::any::type_name::<E>(),
                );
                E::default()
            });
            handler(ev);
        }),
    );
}

/// Register an event handler that ignores the payload.
///
/// For `on_<event>: ()` props / call sites that only care that the
/// event fired. Wraps a `Fn()` into the value-carrying primitive.
pub fn bind_unit<F>(handle: Element, event_name: &str, bind_type: BindType, handler: F)
where
    F: Fn() + 'static,
{
    set_event_listener(
        handle,
        event_name,
        bind_type,
        Box::new(move |_value: WhiskerValue| handler()),
    );
}

/// The element an event targets / is listening on. Shared by
/// `target` (where the event originated) and `currentTarget` (the
/// element whose handler is firing).
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct Target {
    /// The element's `id` attribute (empty when unset).
    pub id: String,
    /// The Host's unique element identifier.
    pub uid: i64,
    /// Structured application metadata attached to the element.
    pub dataset: Dataset,
}

// Host adapters may encode `target` and `currentTarget` as either a plain
// integer identifier or the richer `{id, dataset, uid}` object. `Target`
// therefore accepts either form — a hard
// "expected struct, got number" here fails the *whole* event struct and
// blanks every field, `detail` included.
impl<'de> Deserialize<'de> for Target {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct TargetVisitor;
        impl<'de> Visitor<'de> for TargetVisitor {
            type Value = Target;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("an element sign (integer) or a target object")
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Target, E> {
                Ok(Target {
                    uid: v,
                    ..Default::default()
                })
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Target, E> {
                Ok(Target {
                    uid: v as i64,
                    ..Default::default()
                })
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Target, E> {
                Ok(Target {
                    uid: v as i64,
                    ..Default::default()
                })
            }
            fn visit_unit<E: de::Error>(self) -> Result<Target, E> {
                Ok(Target::default())
            }
            fn visit_none<E: de::Error>(self) -> Result<Target, E> {
                Ok(Target::default())
            }
            fn visit_map<A>(self, map: A) -> Result<Target, A::Error>
            where
                A: MapAccess<'de>,
            {
                #[derive(Deserialize)]
                struct Obj {
                    #[serde(default)]
                    id: String,
                    #[serde(default)]
                    uid: i64,
                    #[serde(default)]
                    dataset: Dataset,
                }
                let o = Obj::deserialize(de::value::MapAccessDeserializer::new(map))?;
                Ok(Target {
                    id: o.id,
                    uid: o.uid,
                    dataset: o.dataset,
                })
            }
        }
        deserializer.deserialize_any(TargetVisitor)
    }
}

/// A 2-D point in surface coordinates — the `detail` of a
/// [`TouchEvent`] (position of the first touch point).
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[non_exhaustive]
pub struct Point {
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
}

/// A single active touch point inside a [`TouchEvent`].
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Touch {
    /// Stable id for the lifetime of one finger's touch sequence.
    #[serde(default)]
    pub identifier: i64,
    /// Position in the touched element's coordinate space.
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    /// Position in surface coordinates.
    #[serde(default)]
    pub page_x: f64,
    #[serde(default)]
    pub page_y: f64,
    /// Position in window coordinates.
    #[serde(default)]
    pub client_x: f64,
    #[serde(default)]
    pub client_y: f64,
}

/// Base event shape — fields present on every Whisker event.
#[derive(Debug, Clone, Default, Deserialize)]
#[non_exhaustive]
pub struct Event {
    /// Event name (`"tap"`, `"touchstart"`, …).
    #[serde(rename = "type", default)]
    pub kind: String,
    /// Milliseconds since the event was generated.
    #[serde(default)]
    pub timestamp: f64,
    /// The element the event originated on.
    #[serde(default)]
    pub target: Target,
    /// The element whose listener is firing.
    #[serde(rename = "currentTarget", default)]
    pub current_target: Target,
}

/// Touch / tap / click event. The `detail` is the first touch
/// point's surface-coordinate position; `touches` /
/// `changed_touches` carry the full per-finger detail.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct TouchEvent {
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub timestamp: f64,
    #[serde(default)]
    pub target: Target,
    #[serde(default)]
    pub current_target: Target,
    /// Position of the current pointer in surface coordinates.
    #[serde(default)]
    pub detail: Point,
    /// Position of the current pointer relative to the `currentTarget`
    /// element's border box, after inverting ancestor transforms and scroll
    /// offsets. `None` when the element has no laid-out box (for example an
    /// inline text span) or the event carries no pointer.
    #[serde(default)]
    pub offset: Option<Point>,
    /// Border-box size of the `currentTarget` element, reported alongside
    /// [`Self::offset`].
    #[serde(default)]
    pub size: Option<Size>,
    /// Stable id for one pointer stream.
    #[serde(default)]
    pub pointer_id: i64,
    /// `"mouse"`, `"touch"`, `"pen"`, or `"unknown"`.
    #[serde(default)]
    pub pointer_type: String,
    /// Host button bitset active for this sample.
    #[serde(default)]
    pub buttons: u32,
    /// Button changed by this sample, or `-1` when not applicable.
    #[serde(default)]
    pub button: i16,
    /// All touch points currently on the surface.
    #[serde(default)]
    pub touches: Vec<Touch>,
    /// Touch points whose state changed in this event.
    #[serde(default)]
    pub changed_touches: Vec<Touch>,
}

/// Mouse wheel or trackpad scroll over an element.
///
/// Shaped like [`TouchEvent`]: `detail` is the pointer's surface-coordinate position and
/// `offset` / `size` are relative to the `currentTarget`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct WheelEvent {
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub timestamp: f64,
    #[serde(default)]
    pub target: Target,
    #[serde(default)]
    pub current_target: Target,
    /// Position of the pointer in surface coordinates.
    #[serde(default)]
    pub detail: Point,
    /// Position of the pointer relative to the `currentTarget` element's border box.
    #[serde(default)]
    pub offset: Option<Point>,
    /// Border-box size of the `currentTarget` element.
    #[serde(default)]
    pub size: Option<Size>,
    /// `"mouse"`, `"touch"`, `"pen"`, or `"unknown"`.
    #[serde(default)]
    pub pointer_type: String,
    /// Scroll distance in logical pixels, positive to the right.
    #[serde(default)]
    pub delta_x: f64,
    /// Scroll distance in logical pixels, positive downward.
    #[serde(default)]
    pub delta_y: f64,
    /// Set for a trackpad pinch, which hosts report as a wheel with Control held.
    #[serde(default)]
    pub ctrl_key: bool,
}

/// Keyframe / transition animation lifecycle event emitted by the Rust-owned
/// timeline.
#[derive(Debug, Clone, Default, Deserialize)]
#[non_exhaustive]
pub struct AnimationEvent {
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub timestamp: f64,
    #[serde(default)]
    pub target: Target,
    #[serde(rename = "currentTarget", default)]
    pub current_target: Target,
    /// `"keyframe-animation"` or `"transition-animation"`.
    #[serde(rename = "animation_type", default)]
    pub animation_type: String,
    /// `@keyframes` name or the transitioned CSS property.
    #[serde(rename = "animation_name", default)]
    pub animation_name: String,
    #[serde(rename = "new_animator", default)]
    pub new_animator: bool,
}

/// A component state-change event (`scroll`, input `change`, …).
/// The payload shape is component-specific, so `detail` stays an
/// opaque [`WhiskerValue`] the handler inspects itself.
#[derive(Debug, Clone, Default, Deserialize)]
#[non_exhaustive]
pub struct CustomEvent {
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub timestamp: f64,
    #[serde(default)]
    pub target: Target,
    #[serde(rename = "currentTarget", default)]
    pub current_target: Target,
    /// Component-supplied state. `WhiskerValue::Null` when absent.
    #[serde(default)]
    pub detail: WhiskerValue,
}

/// A 2-D size — `width` / `height` in px.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[non_exhaustive]
pub struct Size {
    #[serde(default)]
    pub width: f64,
    #[serde(default)]
    pub height: f64,
}

impl Size {
    pub const fn new(width: f64, height: f64) -> Self {
        Self { width, height }
    }
}

// scroll_view events.

/// `<scroll_view>` scroll events — `scroll`, `scrolltoupper`,
/// `scrolltolower`, `scrollend`, `contentsizechanged`. The `detail`
/// carries the current scroll geometry. These events use the current
/// target-only dispatch contract and have no catch/capture variants.
#[derive(Debug, Clone, Default, Deserialize)]
#[non_exhaustive]
pub struct ScrollEvent {
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub timestamp: f64,
    #[serde(default)]
    pub target: Target,
    #[serde(rename = "currentTarget", default)]
    pub current_target: Target,
    #[serde(default)]
    pub detail: ScrollDetail,
}

/// Scroll geometry carried by a [`ScrollEvent`]'s `detail` map.
///
/// Android/iOS also emit when dragging begins or ends without an offset change.
/// A `true` → `false` transition in `is_dragging` identifies release/cancellation;
/// release velocity is a one-event snapshot, not a continuous velocity stream.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ScrollDetail {
    /// Horizontal content offset (logical pixels).
    #[serde(default)]
    pub scroll_left: f64,
    /// Vertical content offset (logical pixels).
    #[serde(default)]
    pub scroll_top: f64,
    /// Total scrollable content width (logical pixels).
    #[serde(default)]
    pub scroll_width: f64,
    /// Total scrollable content height (logical pixels).
    #[serde(default)]
    pub scroll_height: f64,
    /// Visible content width in logical pixels.
    #[serde(default)]
    pub viewport_width: f64,
    /// Visible content height in logical pixels.
    #[serde(default)]
    pub viewport_height: f64,
    /// Horizontal delta since the previous scroll event (logical pixels).
    #[serde(default)]
    pub delta_x: f64,
    /// Vertical delta since the previous scroll event (logical pixels).
    #[serde(default)]
    pub delta_y: f64,
    /// Whether the user's finger is currently dragging the scroll view.
    #[serde(default)]
    pub is_dragging: bool,
    /// Content velocity at drag release, in logical pixels per second.
    /// Positive values increase `scroll_left`. Android/iOS supply this only on
    /// the event ending a drag; other events and unsupported hosts use zero.
    #[serde(default)]
    pub velocity_x: f64,
    /// Vertical release velocity, with the same contract as [`Self::velocity_x`].
    /// Positive values increase `scroll_top`.
    #[serde(default)]
    pub velocity_y: f64,
    /// True on an Android/iOS drag cancellation (with zero release velocity).
    /// False on a normal release and on all other scroll events.
    #[serde(default)]
    pub is_drag_cancelled: bool,
}

// list events (beyond the shared `ScrollEvent` used for
// `scroll` / `scrolltoupper` / `scrolltolower`).

/// `<list>` `scrollstatechange` — fired when the scroll state changes
/// (idle / dragging / fling / animated). The exact `state` codes are
/// platform-reported; treat unknown values defensively.
#[derive(Debug, Clone, Default, Deserialize)]
#[non_exhaustive]
pub struct ScrollStateChangeEvent {
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub timestamp: f64,
    #[serde(default)]
    pub target: Target,
    #[serde(rename = "currentTarget", default)]
    pub current_target: Target,
    #[serde(default)]
    pub detail: ScrollStateChangeDetail,
}

/// State carried by a [`ScrollStateChangeEvent`]. Field set confirmed
/// on-device (see `docs/list-design.md` § On-device verifications).
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ScrollStateChangeDetail {
    /// Scroll state code (e.g. stationary / dragging / inertial /
    /// animated). Raw platform value.
    #[serde(default)]
    pub state: i64,
}

/// `<list>` `snap` — fired when a paginated (`item-snap`) scroll begins
/// settling toward a target item.
#[derive(Debug, Clone, Default, Deserialize)]
#[non_exhaustive]
pub struct SnapEvent {
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub timestamp: f64,
    #[serde(default)]
    pub target: Target,
    #[serde(rename = "currentTarget", default)]
    pub current_target: Target,
    #[serde(default)]
    pub detail: SnapDetail,
}

/// Snap target carried by a [`SnapEvent`].
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SnapDetail {
    /// Target item index the list is snapping to.
    #[serde(default)]
    pub position: i64,
    /// Pixel offset of the snap target.
    #[serde(default)]
    pub current_scroll_left: f64,
    /// Pixel offset of the snap target (vertical).
    #[serde(default)]
    pub current_scroll_top: f64,
}

/// `<list>` `layoutcomplete` — fired after the list finishes a layout
/// pass. Carries the `layout-id` of the data update it completed (and,
/// when `need-layout-complete-info` is set, diff details).
#[derive(Debug, Clone, Default, Deserialize)]
#[non_exhaustive]
pub struct LayoutCompleteEvent {
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub timestamp: f64,
    #[serde(default)]
    pub target: Target,
    #[serde(rename = "currentTarget", default)]
    pub current_target: Target,
    #[serde(default)]
    pub detail: LayoutCompleteDetail,
}

/// Layout info carried by a [`LayoutCompleteEvent`].
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct LayoutCompleteDetail {
    /// The `layout-id` of the completed data update.
    #[serde(default)]
    pub layout_id: i64,
}

// text events.

/// `layout` on `<text>` — fired after text layout completes.
#[derive(Debug, Clone, Default, Deserialize)]
#[non_exhaustive]
pub struct TextLayoutEvent {
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub timestamp: f64,
    #[serde(default)]
    pub target: Target,
    #[serde(rename = "currentTarget", default)]
    pub current_target: Target,
    #[serde(default)]
    pub detail: TextLayoutDetail,
}

/// Layout info carried by a [`TextLayoutEvent`].
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct TextLayoutDetail {
    /// Number of laid-out lines.
    #[serde(default)]
    pub line_count: i64,
    /// Per-line ranges (and ellipsis info for truncated lines).
    #[serde(default)]
    pub lines: Vec<TextLineInfo>,
    /// Laid-out content size.
    #[serde(default)]
    pub size: Size,
}

/// One laid-out text line inside a [`TextLayoutDetail`].
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct TextLineInfo {
    /// UTF-16 offset of the line's first glyph.
    #[serde(default)]
    pub start: i64,
    /// UTF-16 offset just past the line's last glyph.
    #[serde(default)]
    pub end: i64,
    /// Number of UTF-16 units replaced by the truncation ellipsis.
    #[serde(default)]
    pub ellipsis_count: i64,
}

/// `selectionchange` on `<text>` — the selected text range changed.
#[derive(Debug, Clone, Default, Deserialize)]
#[non_exhaustive]
pub struct SelectionChangeEvent {
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub timestamp: f64,
    #[serde(default)]
    pub target: Target,
    #[serde(rename = "currentTarget", default)]
    pub current_target: Target,
    #[serde(default)]
    pub detail: SelectionDetail,
}

/// Selection range carried by a [`SelectionChangeEvent`].
#[derive(Debug, Clone, Default, Deserialize)]
#[non_exhaustive]
pub struct SelectionDetail {
    /// Start UTF-16 offset, or -1 when there is no selection.
    #[serde(default)]
    pub start: i64,
    /// End UTF-16 offset, or -1 when there is no selection.
    #[serde(default)]
    pub end: i64,
    /// `"forward"` or `"backward"`.
    #[serde(default)]
    pub direction: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touch_event_from_value_tree() {
        // Representative Host payload for a tap.
        let v = WhiskerValue::map([
            ("type", WhiskerValue::String("tap".into())),
            ("timestamp", WhiskerValue::Float(123.0)),
            (
                "detail",
                WhiskerValue::map([
                    ("x", WhiskerValue::Float(10.5)),
                    ("y", WhiskerValue::Float(20.0)),
                ]),
            ),
            (
                "target",
                WhiskerValue::map([
                    ("id", WhiskerValue::String("btn".into())),
                    ("uid", WhiskerValue::Int(7)),
                ]),
            ),
            (
                "touches",
                WhiskerValue::Array(vec![WhiskerValue::map([
                    ("identifier", WhiskerValue::Int(0)),
                    ("pageX", WhiskerValue::Float(10.5)),
                    ("pageY", WhiskerValue::Float(20.0)),
                ])]),
            ),
        ]);

        let e: TouchEvent = v.deserialize_into().expect("deserialize TouchEvent");
        assert_eq!(e.kind, "tap");
        assert_eq!(e.detail.x, 10.5);
        assert_eq!(e.target.id, "btn");
        assert_eq!(e.target.uid, 7);
        assert_eq!(e.touches.len(), 1);
        assert_eq!(e.touches[0].page_x, 10.5);
        assert!(e.offset.is_none());
        assert!(e.size.is_none());
    }

    #[test]
    fn touch_event_reads_current_target_local_geometry() {
        let e: TouchEvent = WhiskerValue::map([
            ("type", WhiskerValue::String("touchstart".into())),
            (
                "offset",
                WhiskerValue::map([
                    ("x", WhiskerValue::Float(4.0)),
                    ("y", WhiskerValue::Float(6.5)),
                ]),
            ),
            (
                "size",
                WhiskerValue::map([
                    ("width", WhiskerValue::Float(80.0)),
                    ("height", WhiskerValue::Float(40.0)),
                ]),
            ),
        ])
        .deserialize_into()
        .expect("deserialize local geometry");
        let offset = e.offset.expect("offset");
        let size = e.size.expect("size");
        assert_eq!((offset.x, offset.y), (4.0, 6.5));
        assert_eq!((size.width, size.height), (80.0, 40.0));
    }

    #[test]
    fn missing_fields_default_rather_than_fail() {
        let e: TouchEvent = WhiskerValue::map([("type", WhiskerValue::String("touchend".into()))])
            .deserialize_into()
            .expect("partial body deserializes");
        assert_eq!(e.kind, "touchend");
        assert!(e.touches.is_empty());
        assert_eq!(e.detail.x, 0.0);
    }

    #[test]
    fn custom_event_keeps_opaque_detail() {
        let v = WhiskerValue::map([(
            "detail",
            WhiskerValue::map([("scrollTop", WhiskerValue::Int(42))]),
        )]);
        let e: CustomEvent = v.deserialize_into().expect("deserialize CustomEvent");
        match e.detail {
            WhiskerValue::Map(m) => assert_eq!(m.get("scrollTop"), Some(&WhiskerValue::Int(42))),
            other => panic!("expected Map detail, got {other:?}"),
        }
    }

    #[test]
    fn scroll_event_detail_camel_case_mapping() {
        // Mirrors the native scroll event payload shape.
        let v = WhiskerValue::map([
            ("type", WhiskerValue::String("scroll".into())),
            (
                "detail",
                WhiskerValue::map([
                    ("scrollLeft", WhiskerValue::Float(0.0)),
                    ("scrollTop", WhiskerValue::Float(120.0)),
                    ("scrollHeight", WhiskerValue::Float(2000.0)),
                    ("scrollWidth", WhiskerValue::Float(375.0)),
                    ("deltaY", WhiskerValue::Float(12.0)),
                    ("isDragging", WhiskerValue::Bool(true)),
                ]),
            ),
        ]);
        let e: ScrollEvent = v.deserialize_into().expect("deserialize ScrollEvent");
        assert_eq!(e.kind, "scroll");
        assert_eq!(e.detail.scroll_top, 120.0);
        assert_eq!(e.detail.scroll_height, 2000.0);
        assert_eq!(e.detail.delta_y, 12.0);
        assert!(e.detail.is_dragging);
        assert_eq!(e.detail.delta_x, 0.0);
    }

    #[test]
    fn text_layout_event_nested_lines_and_size() {
        let v = WhiskerValue::map([
            ("type", WhiskerValue::String("layout".into())),
            (
                "detail",
                WhiskerValue::map([
                    ("lineCount", WhiskerValue::Int(2)),
                    (
                        "size",
                        WhiskerValue::map([
                            ("width", WhiskerValue::Float(300.0)),
                            ("height", WhiskerValue::Float(40.0)),
                        ]),
                    ),
                    (
                        "lines",
                        WhiskerValue::Array(vec![
                            WhiskerValue::map([
                                ("start", WhiskerValue::Int(0)),
                                ("end", WhiskerValue::Int(10)),
                                ("ellipsisCount", WhiskerValue::Int(0)),
                            ]),
                            WhiskerValue::map([
                                ("start", WhiskerValue::Int(10)),
                                ("end", WhiskerValue::Int(18)),
                                ("ellipsisCount", WhiskerValue::Int(3)),
                            ]),
                        ]),
                    ),
                ]),
            ),
        ]);
        let e: TextLayoutEvent = v.deserialize_into().expect("deserialize TextLayoutEvent");
        assert_eq!(e.detail.line_count, 2);
        assert_eq!(e.detail.size.width, 300.0);
        assert_eq!(e.detail.lines.len(), 2);
        assert_eq!(e.detail.lines[1].end, 18);
        assert_eq!(e.detail.lines[1].ellipsis_count, 3);
    }

    #[test]
    fn integer_target_signs_dont_blank_the_event() {
        // The real reporter body carries integer signs, not objects; a
        // type mismatch there fails the whole struct and zeroes the
        // sibling `detail`.
        let v = WhiskerValue::map([
            ("type", WhiskerValue::String("scroll".into())),
            ("target", WhiskerValue::Int(33)),
            ("currentTarget", WhiskerValue::Int(33)),
            (
                "detail",
                WhiskerValue::map([
                    ("scrollLeft", WhiskerValue::Float(640.0)),
                    ("scrollWidth", WhiskerValue::Float(832.0)),
                    ("isDragging", WhiskerValue::Bool(true)),
                ]),
            ),
        ]);
        let e: ScrollEvent = v
            .deserialize_into()
            .expect("deserialize with integer target");
        assert_eq!(e.target.uid, 33); // sign mapped to uid
        assert_eq!(e.target.id, ""); // raw body carries no id
        assert_eq!(e.current_target.uid, 33);
        assert_eq!(e.detail.scroll_left, 640.0);
        assert_eq!(e.detail.scroll_width, 832.0);
        assert!(e.detail.is_dragging);
    }

    #[test]
    fn native_scroll_release_payload_and_legacy_defaults() {
        let detail: ScrollDetail = WhiskerValue::map([
            ("scrollLeft", WhiskerValue::Float(120.0)),
            ("deltaX", WhiskerValue::Float(-20.0)),
            ("isDragging", WhiskerValue::Bool(false)),
            ("velocityX", WhiskerValue::Float(-1200.0)),
            ("velocityY", WhiskerValue::Float(0.0)),
            ("isDragCancelled", WhiskerValue::Bool(false)),
        ])
        .deserialize_into()
        .unwrap();
        assert_eq!(detail.scroll_left, 120.0);
        assert_eq!(detail.delta_x, -20.0);
        assert_eq!(detail.velocity_x, -1200.0);
        assert_eq!(detail.velocity_y, 0.0);
        assert!(!detail.is_dragging);
        assert!(!detail.is_drag_cancelled);
        let legacy: ScrollDetail = WhiskerValue::map([("scrollTop", WhiskerValue::Float(40.0))])
            .deserialize_into()
            .unwrap();
        assert_eq!(legacy.scroll_top, 40.0);
        assert_eq!(legacy.velocity_x, 0.0);
        assert_eq!(legacy.velocity_y, 0.0);
        assert!(!legacy.is_drag_cancelled);
        let cancelled: ScrollDetail =
            WhiskerValue::map([("isDragCancelled", WhiskerValue::Bool(true))])
                .deserialize_into()
                .unwrap();
        assert!(cancelled.is_drag_cancelled);
        assert_eq!(cancelled.velocity_x, 0.0);
    }

    #[test]
    fn touch_event_integer_target() {
        let v = WhiskerValue::map([
            ("type", WhiskerValue::String("tap".into())),
            ("target", WhiskerValue::Int(7)),
            (
                "detail",
                WhiskerValue::map([
                    ("x", WhiskerValue::Float(10.0)),
                    ("y", WhiskerValue::Float(20.0)),
                ]),
            ),
        ]);
        let e: TouchEvent = v
            .deserialize_into()
            .expect("deserialize TouchEvent int target");
        assert_eq!(e.target.uid, 7);
        assert_eq!(e.detail.x, 10.0);
    }
}
