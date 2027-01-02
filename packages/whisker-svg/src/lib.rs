//! `whisker-svg` — inline SVG widget.
//!
//! **API shape — 1 (pure Component).** See
//! [`docs/module-api-design.md`](https://github.com/whiskerrs/whisker/blob/main/docs/module-api-design.md)
//! §"Shape 1". All state is captured by props; no imperative
//! handle. The user-facing surface is [`Svg`] plus
//! [`compile`] / [`Compiled`] / [`CompileError`] for callers who
//! want to drive the compiler directly; everything else under this
//! crate is `#[doc(hidden)]` internal.
//!
//! ```ignore
//! use whisker::prelude::*;
//! use whisker_svg::Svg;
//!
//! #[component]
//! fn check_icon() -> Element {
//!     render! {
//!         Svg(
//!             content: r#"<svg viewBox="0 0 24 24">
//!                 <path d="M 5 12 L 10 17 L 19 7"
//!                       stroke="currentColor" stroke-width="2" fill="none"/>
//!             </svg>"#,
//!             color: "#1d9bf0",
//!             style: css!(width: px(24), height: px(24)),
//!         )
//!     }
//! }
//! ```
//!
//! ## How the bytes flow
//!
//! Rust calls [`compile`] on every change to `content`, producing
//! the v1 display-list byte stream defined in
//! `packages/whisker-svg/SPEC.md`. The bytes are base64-encoded
//! and sent through the standard Whisker `apply_attr` stringified-
//! value path — Whisker's existing module contract doesn't expose
//! a binary Prop channel, and each host replayer accepts the base64
//! directly. A future transport can change this without touching
//! the platform replay logic.
//!
//! ## Tinting
//!
//! `color:` is plumbed unmodified to the platform replayer. When
//! the source SVG uses `fill="currentColor"` (or `stroke="..."`),
//! the compiler emits `OP_PAINT_FILL_TINT` / `OP_PAINT_STROKE_TINT`
//! instead of a literal colour — the replayer substitutes the host's
//! `color:` value at draw time. See `SPEC.md` §"Tint propagation".
//!
//! ## Native source
//!
//! Contributors: the matching platform replayer lives at
//!
//! - iOS and macOS: `packages/whisker-svg/apple/Sources/WhiskerSvg/SvgView.swift`
//!   (decoder: `DisplayListReplayer.swift`)
//! - Android: `packages/whisker-svg/android/src/main/kotlin/rs/whisker/modules/svg/SvgView.kt`
//!   (decoder: `DisplayListReplayer.kt`)
//! - Web: `packages/whisker-svg/web/SvgView.ts`
//! - Linux: `packages/whisker-svg/src/linux.rs` (rasterizes with `raster.rs`)
//! - Windows: `packages/whisker-svg/windows/SvgModule.cpp`

// Modules below are `#[doc(hidden)]` — `pub` for the `tests/` crate
// integration tests, but not part of the SemVer surface. The
// user-facing API is `Svg` + `compile` / `Compiled` / `CompileError`
// re-exported below.
#[doc(hidden)]
pub mod builder;
#[doc(hidden)]
pub mod compile;
#[doc(hidden)]
pub mod format;
#[doc(hidden)]
pub mod path_parse;
#[doc(hidden)]
pub mod replay;

#[cfg(all(target_os = "linux", feature = "gtk"))]
mod linux;
#[cfg(any(test, all(target_os = "linux", feature = "gtk")))]
mod raster;

pub use compile::{CompileError, Compiled, compile};

#[doc(hidden)]
pub use builder::{Color, DisplayListBuilder, LineCap, LineJoin, Transform};
#[doc(hidden)]
pub use replay::{ReplayError, TraceVisitor, Visitor, replay};

use whisker::Style;
use whisker::prelude::*;
use whisker::runtime::view::Element;

/// `<Svg>` widget. Render arbitrary inline SVG inside the host
/// element. Tracks `content` reactively — a content swap recompiles
/// + re-renders.
///
/// Props:
///
/// - `content` — SVG XML source. Must contain a top-level `<svg>`
///   with a `viewBox`. Empty string renders nothing.
/// - `color` — CSS-style colour applied to any `fill="currentColor"` /
///   `stroke="currentColor"` paint inside the SVG. Defaults to the
///   host's inherited foreground colour.
/// - `style` — structured Whisker CSS declarations for the host
///   `<view>`. Width / height MUST be set here (or via flex), the
///   replayer scales the SVG's viewBox to fill these bounds with
///   `preserveAspectRatio="xMidYMid meet"` semantics.
#[component]
pub fn svg(content: Signal<String>, color: Signal<String>, style: Style) -> Element {
    let display_list = computed(move || encode(&content.get()));

    render! {
        SvgView(
            display_list: display_list,
            color: color,
            style: style.clone(),
        )
    }
}

/// The View behind [`Svg`](component@Svg).
#[doc(hidden)]
#[whisker::view]
pub struct SvgView {}

#[doc(hidden)]
#[whisker::methods(SvgView)]
pub trait SvgViewSpec {
    /// The bytes of `SPEC.md`. Nothing is drawn when it is empty.
    #[prop]
    fn set_display_list(&self, display_list: &[u8]);

    /// The CSS color of `currentColor`.
    #[prop]
    fn set_color(&self, color: &str);
}

/// Compile `svg_xml` to a display list. Returns nothing on parse failure (the replayer treats that as
/// "render nothing", same as an empty SVG). A best-effort surface
/// — surfacing the underlying [`CompileError`] to the user would
/// mean threading errors through the reactive graph, which doesn't
/// compose well with `Signal<String>` props. Diagnostics print to
/// stderr via `eprintln!`.
fn encode(svg_xml: &str) -> Vec<u8> {
    if svg_xml.is_empty() {
        return Vec::new();
    }
    match compile(svg_xml) {
        Ok(c) => {
            for w in &c.warnings {
                eprintln!("[whisker-svg] {w}");
            }
            c.bytes
        }
        Err(e) => {
            eprintln!("[whisker-svg] compile failed: {e:?}");
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use whisker::ViewContext;
    use whisker::test::{mount, set_host, settled};

    use super::*;

    const RED: &str = r#"<svg viewBox="0 0 4 4"><rect width="4" height="4" fill="red"/></svg>"#;
    const TINTED: &str =
        r#"<svg viewBox="0 0 4 4"><rect width="4" height="4" fill="currentColor"/></svg>"#;

    thread_local!(static CALLS: RefCell<Vec<Call>> = const { RefCell::new(Vec::new()) });

    #[derive(Debug, PartialEq)]
    enum Call {
        DisplayList(Vec<u8>),
        Color(String),
    }

    struct FakeSvg;

    impl SvgViewSpec for FakeSvg {
        fn new(_context: ViewContext<SvgView>) -> Self {
            Self
        }

        fn set_display_list(&self, display_list: &[u8]) {
            CALLS.with_borrow_mut(|calls| calls.push(Call::DisplayList(display_list.to_vec())));
        }

        fn set_color(&self, color: &str) {
            CALLS.with_borrow_mut(|calls| calls.push(Call::Color(color.into())));
        }
    }

    #[whisker::test]
    async fn the_view_receives_the_compiled_svg() {
        set_host::<SvgView, FakeSvg>();
        let content = signal(String::from(RED));
        let color = signal(String::from("#fff"));
        mount(render! { Svg(content: content, color: color, style: Css::new()) });
        settled().await;
        let compiled = |svg| Call::DisplayList(compile(svg).unwrap().bytes);
        assert_eq!(CALLS.take(), [compiled(RED), Call::Color("#fff".into())]);

        content.set(TINTED.into());
        settled().await;
        assert_eq!(CALLS.take(), [compiled(TINTED)]);

        color.set("blue".into());
        settled().await;
        assert_eq!(CALLS.take(), [Call::Color("blue".into())]);
    }

    #[whisker::test]
    async fn an_svg_that_does_not_parse_is_empty() {
        set_host::<SvgView, FakeSvg>();
        let content = signal(String::from("<svg>"));
        mount(render! { Svg(content: content, color: "", style: Css::new()) });
        settled().await;
        content.set(String::new());
        settled().await;
        assert_eq!(
            CALLS.take(),
            [Call::DisplayList(Vec::new()), Call::Color(String::new())]
        );
    }
}
