//! Float-`Tween` screen transitions built on `whisker-animation`.
//!
//! A transition here uses Whisker's continuous animation engine rather than
//! a declarative keyframe (see `docs/animation-design.md`). It is a pair of
//! pure `progress → Pose` functions driven
//! by an `AnimationController`'s `0..1` value, composed into the screen
//! wrapper's typed `transform` / `opacity` by a `computed`.
//!
//! ## Progress convention
//!
//! For a wrapper, **`progress` is "how present the top screen is"**:
//!
//! - `1.0` → the top (incoming) screen fully on screen, the screen
//!   beneath it transformed out of the way.
//! - `0.0` → the top screen fully off screen (its enter-from edge), the
//!   screen beneath it back at rest.
//!
//! So a **push** drives a fresh top wrapper `0.0 → 1.0`; a **pop** (or
//! swipe-back) drives the leaving top wrapper `1.0 → 0.0`, and the
//! covered wrapper interpolates from "parallaxed" back to "rest" over
//! the same progress. One controller, two posers — the
//! "a gesture spans two routes" problem solved by composition.

use std::rc::Rc;

use whisker::AnimConfig;
use whisker::css::ext::percent;
use whisker::css::{Color, Number, Transform, TransformFn};

/// A user-extensible screen transition: how a route enters and leaves when
/// it becomes / stops being the top of its stack.
///
/// A transition is defined by a [`Transition`] — its timing
/// ([`config`](Transition::config), duration + easing) and its
/// `progress → CSS` posers ([`pose`](Transition::pose)). The built-ins
/// ([`slide`](RouteTransition::slide), [`fade`](RouteTransition::fade),
/// [`modal`](RouteTransition::modal), [`none`](RouteTransition::none)) are just
/// in-crate impls; apps add their own with [`RouteTransition::custom`].
///
/// `Rc`-backed so it is cheap to [`Clone`] and store per-route. Interactive
/// back input is installed internally by the Router's platform driver rather
/// than being part of a transition.
#[derive(Clone)]
pub struct RouteTransition(Rc<dyn Transition>);

/// Defines a [`RouteTransition`]'s timing and per-progress poses. Implement this
/// on your own type and wrap it with [`RouteTransition::custom`] to add a custom
/// screen transition (cf. Flutter's `PageTransitionsBuilder`).
pub trait Transition {
    /// The animation config (duration + easing) for the non-interactive
    /// push/pop run. Duration is owned by the transition here (unlike
    /// Flutter, which keeps it on the route).
    fn config(&self) -> AnimConfig;

    /// The CSS [`Pose`] for the screen described by `ctx`: its [`Role`]
    /// (`Top` = the entering/leaving screen, `Under` = the one beneath), the
    /// `progress` ("presence of the top screen": `1.0` = top fully present,
    /// `0.0` = top fully off), and the [`Direction`] (`Push` = forward,
    /// `Pop` = back).
    ///
    /// `role × direction` gives the four directional cases — `(Top, Push)`
    /// enter, `(Under, Push)` exit, `(Top, Pop)` pop-exit, `(Under, Pop)`
    /// pop-enter — so a single transition can be fully asymmetric. A symmetric
    /// transition (a plain slide/fade) simply ignores `ctx.direction`.
    fn pose(&self, ctx: PoseContext) -> Pose;

    /// Whether the swap is instant (no animation) — the screen is exchanged
    /// in one frame and the controller is settled synchronously. Default
    /// `false`.
    fn is_instant(&self) -> bool {
        false
    }

    /// A short identifier for debugging / tests (e.g. `"slide"`).
    fn name(&self) -> &'static str {
        "custom"
    }

    /// Whether the settled screen fully hides the screens beneath it, so the
    /// stack can drop them from paint (cf. Flutter's `PageRoute.opaque`).
    /// Default `true`.
    fn opaque(&self) -> bool {
        true
    }

    /// The scrim painted between this screen and the one beneath it while it
    /// is presented (cf. Flutter's `ModalRoute.barrierColor`). It fades with
    /// the transition progress instead of moving with the screen. Default
    /// `None`.
    fn barrier_color(&self) -> Option<Color> {
        None
    }
}

impl RouteTransition {
    /// Wrap a custom [`Transition`] as a [`RouteTransition`].
    pub fn custom(imp: impl Transition + 'static) -> Self {
        RouteTransition(Rc::new(imp))
    }

    /// Horizontal iOS slide (the iOS default): the incoming screen slides
    /// in from the right while the covered screen parallax-slides left.
    pub fn slide() -> Self {
        RouteTransition::custom(Slide)
    }

    /// Cross-fade opacity, no translation.
    pub fn fade() -> Self {
        RouteTransition::custom(Fade)
    }

    /// No animation — the screen swaps in one frame.
    pub fn none() -> Self {
        RouteTransition::custom(NoneTransition)
    }

    /// Slide up from the bottom (modal presentation).
    pub fn modal() -> Self {
        RouteTransition::custom(Modal)
    }

    /// A subtle horizontal slide combined with a fade.
    pub fn slide_fade() -> Self {
        RouteTransition::custom(SlideFade)
    }

    /// This transition, leaving the screens beneath visible once it settles
    /// (see [`Transition::opaque`]).
    pub fn translucent(self) -> Self {
        RouteTransition::custom(Configured {
            opaque: false,
            barrier: self.barrier_color(),
            inner: self,
        })
    }

    /// This transition, translucent and with a `color` scrim that fades in
    /// over the screen beneath (see [`Transition::barrier_color`]).
    pub fn barrier(self, color: Color) -> Self {
        RouteTransition::custom(Configured {
            opaque: false,
            barrier: Some(color),
            inner: self,
        })
    }

    /// The animation config (duration + easing) for this transition.
    pub fn config(&self) -> AnimConfig {
        self.0.config()
    }

    /// The pose for the screen described by `ctx`.
    pub fn pose(&self, ctx: PoseContext) -> Pose {
        self.0.pose(ctx)
    }

    /// Whether the swap is instant (no animation).
    pub fn is_instant(&self) -> bool {
        self.0.is_instant()
    }

    /// The transition's short identifier (debugging / tests).
    pub fn name(&self) -> &'static str {
        self.0.name()
    }

    /// Whether the settled screen hides the screens beneath it.
    pub fn opaque(&self) -> bool {
        self.0.opaque()
    }

    /// The scrim color between this screen and the one beneath it, if any.
    pub fn barrier_color(&self) -> Option<Color> {
        self.0.barrier_color()
    }
}

/// A transition with overridden [`Transition::opaque`] / [`Transition::barrier_color`].
struct Configured {
    inner: RouteTransition,
    opaque: bool,
    barrier: Option<Color>,
}

impl Transition for Configured {
    fn config(&self) -> AnimConfig {
        self.inner.config()
    }
    fn pose(&self, ctx: PoseContext) -> Pose {
        self.inner.pose(ctx)
    }
    fn is_instant(&self) -> bool {
        self.inner.is_instant()
    }
    fn name(&self) -> &'static str {
        self.inner.name()
    }
    fn opaque(&self) -> bool {
        self.opaque
    }
    fn barrier_color(&self) -> Option<Color> {
        self.barrier
    }
}

impl std::fmt::Debug for RouteTransition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "RouteTransition({})", self.name())
    }
}

/// Platform defaults: iOS slides, Android uses a small slide and fade,
/// and Web/Desktop swap instantly.
/// Android back gestures use the separate interactive predictive-back pose.
impl Default for RouteTransition {
    fn default() -> Self {
        #[cfg(target_os = "android")]
        {
            RouteTransition::slide_fade()
        }
        #[cfg(target_os = "ios")]
        {
            RouteTransition::slide()
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            RouteTransition::none()
        }
    }
}

/// The visual role of a wrapper within a transition pair.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Role {
    /// The top screen — the one entering on push / leaving on pop.
    Top,
    /// The screen directly beneath the top — covered on push, revealed
    /// on pop.
    Under,
}

/// The direction of a route-transition run: a forward navigation (`Push`)
/// or a back (`Pop`). Combined with [`Role`] it selects which of the four
/// directional cases a [`Transition`] poses (see [`Transition::pose`]).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Direction {
    /// A forward navigation — `navigate` / `replace` / `reset`.
    Push,
    /// A back — `back`, swipe-back, or predictive-back.
    Pop,
}

/// The input to [`Transition::pose`]: the screen's [`Role`], the run
/// `progress` (`0..1`), and the [`Direction`].
///
/// `#[non_exhaustive]` so future pose inputs (e.g. gesture velocity) can be
/// added without breaking custom [`Transition`] impls — read its fields and
/// construct via [`PoseContext::new`].
#[derive(Copy, Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct PoseContext {
    /// `Top` (entering/leaving) or `Under` (the screen beneath).
    pub role: Role,
    /// Presence of the top screen: `1.0` fully present → `0.0` fully off.
    pub progress: f32,
    /// `Push` (forward) or `Pop` (back).
    pub direction: Direction,
}

impl PoseContext {
    /// Build a pose context.
    pub fn new(role: Role, progress: f32, direction: Direction) -> Self {
        PoseContext {
            role,
            progress,
            direction,
        }
    }
}

/// Which screen edge a back gesture started from. Drives the
/// Material-style predictive-back pose: a left-edge swipe shifts the
/// shrinking top card to the **right**; a right-edge swipe keeps it
/// centred. (iOS edge swipe is always treated as `Left`.)
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum SwipeEdge {
    /// Gesture from the left edge — Android `BackEventCompat.EDGE_LEFT`
    /// (`swipeEdge == 0`). The default.
    #[default]
    Left,
    /// Gesture from the right edge — Android `EDGE_RIGHT` (`swipeEdge == 1`).
    Right,
}

impl SwipeEdge {
    /// Decode Android's `BackEventCompat.swipeEdge` (0 = left, 1 = right).
    pub fn from_android(swipe_edge: i64) -> Self {
        if swipe_edge == 1 {
            SwipeEdge::Right
        } else {
            SwipeEdge::Left
        }
    }
}

/// Minimum scale the cards shrink to at full back progress (Android's
/// system preview shrinks to ~0.9).
const PB_MIN_SCALE: f32 = 0.9;
/// Default corner radius (dp) the top card reaches at full progress, used
/// until [`set_device_corner_radius`] overrides it with the real device
/// display radius. iOS keeps this default.
const PB_DEFAULT_RADIUS: f32 = 24.0;
/// How far (fraction of width) the card shifts toward the swipe edge at
/// the preview max (Material shared-element x-shift).
const PB_EDGE_SHIFT: f32 = 0.06;
/// How far (fraction of height) the card's centre drifts toward the finger
/// at the preview max (Material shared-element y-shift / finger follow).
const PB_Y_FOLLOW: f32 = 0.08;
/// Opacity of the black backdrop scrim behind the top card while a
/// predictive-back drag is in progress (held constant during the drag, then
/// faded out on commit — see [`predictive_dim`]).
pub const PB_MAX_DIM: f32 = 0.5;
/// Extra scale the top card loses as the back commits (on top of the
/// preview shrink) so it recedes as the previous screen comes forward.
const PB_COMMIT_SHRINK: f32 = 0.04;
/// How far (fraction of width, %) the under card sits off to the left as a
/// peek during the predictive-back drag.
const PB_UNDER_PEEK_PCT: f32 = 60.0;
/// The controller value at the **preview / dismiss boundary** of the
/// predictive-back timeline: the drag scrubs `1.0 → PB_PREVIEW_SPLIT`
/// (preview), the commit settle drives `PB_PREVIEW_SPLIT → 0.0` (dismiss).
/// `pub(crate)` so the Android gesture maps the drag onto the same split.
pub(crate) const PB_PREVIEW_SPLIT: f32 = 0.5;

/// The corner radius (dp) the predictive-back card rounds to at full
/// progress, stored as `f32` bits. Defaults to [`PB_DEFAULT_RADIUS`]; the
/// Android gesture overrides it once with the real display radius (queried
/// from the `PredictiveBack` module's `getDeviceCornerRadius`).
///
/// **Global** (not thread-local) so a value installed from the gesture
/// event handler is visible to the pose `computed` even if they run on
/// different threads — a thread-local would silently fail to propagate.
static DEVICE_CORNER_RADIUS_BITS: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(PB_DEFAULT_RADIUS.to_bits());

/// Set the device's display corner radius (dp) used for the predictive
/// card. Called once by the Android gesture after querying the host.
pub(crate) fn set_device_corner_radius(dp: f32) {
    if dp.is_finite() && dp >= 0.0 {
        DEVICE_CORNER_RADIUS_BITS.store(dp.to_bits(), std::sync::atomic::Ordering::Relaxed);
    }
}

/// The current device display corner radius (dp).
pub(crate) fn max_corner_radius() -> f32 {
    f32::from_bits(DEVICE_CORNER_RADIUS_BITS.load(std::sync::atomic::Ordering::Relaxed))
}

/// The corner radius (dp) every router screen is clipped to — the
/// router's layout-level rounding, the **device display radius**
/// ([`max_corner_radius`], queried from the host once at init). Read by the
/// stack wrapper's constant clip in [`crate::render::node`].
pub(crate) fn screen_corner_radius() -> f32 {
    max_corner_radius()
}

/// The finger's vertical position during a predictive-back gesture, as a
/// fraction of screen height (0 = top, 1 = bottom), stored as `f32` bits.
/// Defaults to centre (0.5). The Android gesture updates it each frame so
/// the Material shared-element card can follow the finger vertically.
static GESTURE_PIVOT_Y_BITS: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new((0.5f32).to_bits());

/// Set the predictive-back gesture's vertical pivot (0..1 screen fraction).
pub(crate) fn set_gesture_pivot_y(frac: f32) {
    if frac.is_finite() {
        GESTURE_PIVOT_Y_BITS.store(
            frac.clamp(0.0, 1.0).to_bits(),
            std::sync::atomic::Ordering::Relaxed,
        );
    }
}

/// The current predictive-back gesture vertical pivot (0..1).
fn gesture_pivot_y() -> f32 {
    f32::from_bits(GESTURE_PIVOT_Y_BITS.load(std::sync::atomic::Ordering::Relaxed))
}

/// Material's `STANDARD_DECELERATE` easing = `PathInterpolator(0, 0, 0, 1)`
/// (cubic-bezier with both control points pulling the curve up front), so
/// the gesture feedback is "more apparent in the beginning". For this exact
/// bezier the closed form is `y = 3·t^(2/3) − 2·t`.
fn decelerate(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    (3.0 * t.powf(2.0 / 3.0) - 2.0 * t).clamp(0.0, 1.0)
}

/// How far the covered screen parallax-slides while the top screen is
/// fully present (fraction of width). Mirrors `IosSlide`'s 30% feel.
const PARALLAX: f32 = 0.30;

/// How a wrapper poses itself for a given progress: either the normal
/// route [`RouteTransition`] (push/pop/button-back), or the Material
/// **predictive-back** preview (driven live by a back gesture).
///
/// `Clone` (not `Copy`) since [`RouteTransition`] is `Rc`-backed.
#[derive(Clone, Debug)]
pub enum PoseMode {
    /// Normal push/pop/replace transition for this route, in the given
    /// [`Direction`] (`Push` for a forward navigation, `Pop` for a back).
    Transition(RouteTransition, Direction),
    /// Interactive predictive-back preview from `edge`.
    Predictive(SwipeEdge),
}

/// Resolve a wrapper's [`Pose`] for `role` at `progress` under `mode`.
pub fn pose_for(mode: &PoseMode, role: Role, progress: f32) -> Pose {
    match mode {
        PoseMode::Transition(t, dir) => t.pose(PoseContext::new(role, progress, *dir)),
        PoseMode::Predictive(edge) => predictive_pose(role, progress, *edge),
    }
}

/// Opacity of a wrapper's [`Transition::barrier_color`] for `role` at `progress`
/// under `mode`.
///
/// The barrier follows the presence of its own screen and stays fully shown
/// while that screen is beneath another one. A predictive-back preview keeps
/// it until the commit half, matching [`predictive_dim`].
pub(crate) fn barrier_opacity(mode: &PoseMode, role: Role, progress: f32) -> f32 {
    match (role, mode) {
        (Role::Under, _) => 1.0,
        (Role::Top, PoseMode::Transition(..)) => progress.clamp(0.0, 1.0),
        (Role::Top, PoseMode::Predictive(_)) => (progress / PB_PREVIEW_SPLIT).clamp(0.0, 1.0),
    }
}

/// A computed CSS pose for one wrapper: a `transform`, an `opacity`, and
/// the `border-radius` (px) the wrapper's clip view rounds to.
///
/// The corner radius **animates with the gesture** (Material predictive
/// back): `0` at rest (square screen), growing to the device radius as the
/// card shrinks. Normal route transitions keep it `0`. The actual clipping
/// is applied on the inner clip view (see [`crate::render::node`]) by the
/// common Host presentation layer.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive] // a pose may grow fields (filter, scrim) — construct via the ctors
pub struct Pose {
    /// The structured `transform` value.
    pub transform: Transform,
    /// The `opacity` (0..1).
    pub opacity: f32,
    /// The `border-radius` in px the clip view rounds to (0 = square).
    pub radius_px: f32,
}

impl Pose {
    /// A pose with no corner rounding (`radius_px = 0`). The common
    /// constructor for custom [`Transition::pose`] implementations.
    pub fn new(transform: impl Into<Transform>, opacity: f32) -> Self {
        Pose {
            transform: transform.into(),
            opacity,
            radius_px: 0.0,
        }
    }

    /// A pose that also rounds the clip view to `radius_px` (used by the
    /// predictive-back card).
    pub fn with_radius(transform: impl Into<Transform>, opacity: f32, radius_px: f32) -> Self {
        Pose {
            transform: transform.into(),
            opacity,
            radius_px,
        }
    }
}

fn translate_x(x_percent: f32) -> Transform {
    Transform::new().push(TransformFn::TranslateX(percent(x_percent).into()))
}

fn translate_y(y_percent: f32) -> Transform {
    Transform::new().push(TransformFn::TranslateY(percent(y_percent).into()))
}

fn translate_scale(x_percent: f32, scale: f32) -> Transform {
    Transform::new()
        .push(TransformFn::TranslateX(percent(x_percent).into()))
        .push(TransformFn::Scale(
            Number::new(scale).into(),
            Number::new(scale).into(),
        ))
}

/// The Material-style **predictive-back** pose for `role` at controller
/// `value` (1.0 = top present, → 0.0 = committed/dismissed).
///
/// The controller value spans **two phases** that share one timeline (the
/// gesture scrubs only the upper half, the commit/cancel settle drives the
/// rest — see the router gesture scrub implementation):
///
/// - **Preview** (`value` 1.0 → 0.5): present → the Material card preview.
///   Both cards shrink to `PB_MIN_SCALE`, corners round to the device
///   radius, the top nudges per swipe edge, the under peeks from the left.
/// - **Dismiss** (`value` 0.5 → 0.0): preview → committed. The under slides
///   to fully present (and un-rounds), the top fades + shrinks away. This is
///   what makes the *commit* animate smoothly into the previous screen
///   instead of snapping (the iOS slide gets this for free because its
///   `value = 0` already *is* the dismissed state; the Material preview's
///   `value = 0` is only the shrunk card, so it needs this second phase).
pub fn predictive_pose(role: Role, value: f32, edge: SwipeEdge) -> Pose {
    let v = value.clamp(0.0, 1.0);
    // Two phases share the timeline (the drag scrubs only the preview half):
    //  `preview` 0 at present → 1 at preview max (value 0.5), DECELERATED so
    //  the shrink is "more apparent in the beginning" (the official spec).
    //  `dismiss` 0 until value < 0.5 → 1 at value 0 (committed).
    let preview = decelerate(((1.0 - v) / (1.0 - PB_PREVIEW_SPLIT)).clamp(0.0, 1.0));
    let dismiss = ((PB_PREVIEW_SPLIT - v) / PB_PREVIEW_SPLIT).clamp(0.0, 1.0);
    let max_radius = screen_corner_radius();
    let shrink = 1.0 - PB_MIN_SCALE; // 0.1 → scales to 90%
    match role {
        Role::Top => {
            // Material **shared-element** preview: the leaving screen becomes
            // a card that shrinks to 90% and FOLLOWS THE FINGER — shifting
            // toward the swipe edge horizontally and toward the finger's Y
            // vertically. On commit it fades + drifts away.
            let scale = 1.0 - preview * shrink - dismiss * PB_COMMIT_SHRINK;
            let dir = match edge {
                SwipeEdge::Left => 1.0,   // left-edge swipe → card moves right
                SwipeEdge::Right => -1.0, // right-edge swipe → card moves left
            };
            let x = dir * preview * PB_EDGE_SHIFT * 100.0;
            // Follow the finger vertically: the card's centre drifts toward
            // the touch Y, up to ±PB_Y_FOLLOW, capped by the 8dp margin feel.
            let y = (gesture_pivot_y() - 0.5) * preview * PB_Y_FOLLOW * 100.0;
            let opacity = 1.0 - dismiss;
            let radius = max_radius * preview;
            Pose::with_radius(
                Transform::new()
                    .push(TransformFn::TranslateX(percent(x).into()))
                    .push(TransformFn::TranslateY(percent(y).into()))
                    .push(TransformFn::Scale(
                        Number::new(scale).into(),
                        Number::new(scale).into(),
                    )),
                opacity,
                radius,
            )
        }
        Role::Under => {
            // The entering (previous) screen scales together with the top
            // card during the drag (down to 0.9, in lockstep via the same
            // decelerated `preview`), held at a fixed left peek — **scale
            // only, no slide** while the finger is down. On commit it slides
            // in from the peek to fully present while growing back to full
            // screen.
            let scale = 1.0 - preview * shrink + dismiss * shrink; // 1 → 0.9 → 1
            // Fixed at -60% (peek) during the drag; -60% → 0% (present) on
            // commit. No `preview` term ⇒ the drag scales without sliding.
            let x = -PB_UNDER_PEEK_PCT + dismiss * PB_UNDER_PEEK_PCT;
            let radius = max_radius * preview * (1.0 - dismiss);
            Pose::with_radius(translate_scale(x, scale), 1.0, radius)
        }
    }
}

/// The Material predictive-back **backdrop dim** for the controller `value`
/// (1.0 = rest → 0.0 = committed). A black scrim sits behind the top card and
/// darkens the previous (under) screen *while the finger drags*, then fades
/// back out as the back commits and that screen slides forward to present — so
/// the revealed screen ends at full brightness, matching the official Android
/// behaviour (not darkened at the end).
///
/// Shares [`predictive_pose`]'s two-phase timeline but is **constant over the
/// drag, fading only on commit**: it holds at [`PB_MAX_DIM`] across the whole
/// preview half (value 1.0 → 0.5 — the scrim does not deepen as you drag
/// further), then **falls** back to 0 over the dismiss half (value 0.5 → 0,
/// the commit settle). Returns an `opacity` in `0..=PB_MAX_DIM`. (The scrim
/// only ever drives when a gesture is active — at rest its controller is
/// detached, so the layer is fully transparent regardless of this value.)
pub fn predictive_dim(value: f32) -> f32 {
    let v = value.clamp(0.0, 1.0);
    let dismiss = ((PB_PREVIEW_SPLIT - v) / PB_PREVIEW_SPLIT).clamp(0.0, 1.0);
    (1.0 - dismiss) * PB_MAX_DIM
}

/// Push/pop duration (ms) of the iOS [`Slide`].
const SLIDE_MS: u32 = 300;
/// Push/pop duration (ms) of [`SlideFade`].
const SLIDE_FADE_MS: u32 = 280;
/// Push/pop duration (ms) of the [`Modal`] presentation.
const MODAL_MS: u32 = 340;
/// Cross-fade duration (ms) of the [`Fade`].
const FADE_MS: u32 = 220;
/// A (near-)instant controller for [`NoneTransition`] — the swap is settled
/// synchronously via [`Transition::is_instant`]; this only keeps the wiring
/// uniform.
const INSTANT_MS: u32 = 1;

/// [`SlideFade`] top: distance (fraction of width, %) it slides from the
/// right while fading in.
const ANDROID_TOP_SLIDE_PCT: f32 = 8.0;
/// [`SlideFade`] under: distance (%) it reverse-slides as it is covered.
const ANDROID_UNDER_SLIDE_PCT: f32 = 4.0;
/// Horizontal iOS slide: top enters from the right (100% → 0%), under
/// parallaxes left (0% → -30%). The under route stays opaque so the native
/// Host background cannot leak through the transition.
struct Slide;
impl Transition for Slide {
    fn config(&self) -> AnimConfig {
        AnimConfig::ease_out(SLIDE_MS)
    }
    fn name(&self) -> &'static str {
        "slide"
    }
    fn pose(&self, ctx: PoseContext) -> Pose {
        // The built-ins are symmetric: they ignore `ctx.direction`.
        let PoseContext { role, progress, .. } = ctx;
        let p = progress.clamp(0.0, 1.0);
        match role {
            Role::Top => {
                // p=0 → fully right (off), p=1 → centred.
                let x = (1.0 - p) * 100.0;
                Pose::new(translate_x(x), 1.0)
            }
            Role::Under => {
                // p=0 → at rest, p=1 → parallaxed left.
                let x = -(p * PARALLAX * 100.0);
                Pose::new(translate_x(x), 1.0)
            }
        }
    }
}

/// Small horizontal slide plus fade, with an opaque under route.
struct SlideFade;
impl Transition for SlideFade {
    fn config(&self) -> AnimConfig {
        AnimConfig::ease_out(SLIDE_FADE_MS)
    }
    fn name(&self) -> &'static str {
        "slide-fade"
    }
    fn pose(&self, ctx: PoseContext) -> Pose {
        // The built-ins are symmetric: they ignore `ctx.direction`.
        let PoseContext { role, progress, .. } = ctx;
        let p = progress.clamp(0.0, 1.0);
        match role {
            Role::Top => {
                // Small slide: ~8% of width from the right, plus a fade in.
                let x = (1.0 - p) * ANDROID_TOP_SLIDE_PCT;
                Pose::new(translate_x(x), p)
            }
            Role::Under => {
                // A slight reverse slide; opacity remains one because the
                // top route's own fade already provides the visual blend.
                let x = -(p * ANDROID_UNDER_SLIDE_PCT);
                Pose::new(translate_x(x), 1.0)
            }
        }
    }
}

/// Modal: top slides up from the bottom (100% → 0% on Y); the under
/// screen stays put (a modal covers without parallax).
struct Modal;
impl Transition for Modal {
    fn config(&self) -> AnimConfig {
        AnimConfig::ease_out(MODAL_MS)
    }
    fn name(&self) -> &'static str {
        "modal"
    }
    fn pose(&self, ctx: PoseContext) -> Pose {
        // The built-ins are symmetric: they ignore `ctx.direction`.
        let PoseContext { role, progress, .. } = ctx;
        let p = progress.clamp(0.0, 1.0);
        match role {
            Role::Top => {
                let y = (1.0 - p) * 100.0;
                Pose::new(translate_y(y), 1.0)
            }
            Role::Under => Pose::new(Transform::new(), 1.0),
        }
    }
}

/// Cross-fade: top fades in (opacity 0 → 1) over an opaque under route.
struct Fade;
impl Transition for Fade {
    fn config(&self) -> AnimConfig {
        AnimConfig::ease_out(FADE_MS)
    }
    fn name(&self) -> &'static str {
        "fade"
    }
    fn pose(&self, ctx: PoseContext) -> Pose {
        // The built-ins are symmetric: they ignore `ctx.direction`.
        let PoseContext { role, progress, .. } = ctx;
        let p = progress.clamp(0.0, 1.0);
        match role {
            Role::Top => Pose::new(Transform::new(), p),
            Role::Under => Pose::new(Transform::new(), 1.0),
        }
    }
}

/// No animation — the screen swaps in one frame. Marked
/// [`is_instant`](Transition::is_instant) so the reconcile skips the
/// animated run entirely.
struct NoneTransition;
impl Transition for NoneTransition {
    fn config(&self) -> AnimConfig {
        // A (near-)instant controller so the wiring stays uniform.
        AnimConfig::ease_out(INSTANT_MS)
    }
    fn name(&self) -> &'static str {
        "none"
    }
    fn is_instant(&self) -> bool {
        true
    }
    fn pose(&self, ctx: PoseContext) -> Pose {
        // The built-ins are symmetric: they ignore `ctx.direction`.
        let PoseContext { role, progress, .. } = ctx;
        let p = progress.clamp(0.0, 1.0);
        match role {
            // Hide the top until it is at least half in so a swap doesn't
            // flash an off-screen frame.
            Role::Top => Pose::new(Transform::new(), if p > 0.0 { 1.0 } else { 0.0 }),
            Role::Under => Pose::new(Transform::new(), 1.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_default_uses_the_expected_transition() {
        #[cfg(target_os = "android")]
        assert_eq!(RouteTransition::default().name(), "slide-fade");
        #[cfg(target_os = "ios")]
        assert_eq!(RouteTransition::default().name(), "slide");
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        assert_eq!(RouteTransition::default().name(), "none");
    }

    #[test]
    fn built_in_transitions_keep_the_under_route_opaque() {
        for transition in [
            RouteTransition::slide(),
            RouteTransition::slide_fade(),
            RouteTransition::fade(),
            RouteTransition::modal(),
            RouteTransition::none(),
        ] {
            for progress in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let pose =
                    transition.pose(PoseContext::new(Role::Under, progress, Direction::Push));
                assert_eq!(
                    pose.opacity,
                    1.0,
                    "{} exposes the Host background at progress {progress}",
                    transition.name(),
                );
            }
        }
    }

    #[test]
    fn built_in_transitions_are_opaque_without_a_barrier() {
        for transition in [
            RouteTransition::slide(),
            RouteTransition::slide_fade(),
            RouteTransition::fade(),
            RouteTransition::modal(),
            RouteTransition::none(),
        ] {
            assert!(transition.opaque(), "{}", transition.name());
            assert_eq!(transition.barrier_color(), None, "{}", transition.name());
        }
    }

    #[test]
    fn translucent_and_barrier_keep_the_wrapped_motion() {
        let color = Color::rgba(0, 0, 0, 0.5);
        let translucent = RouteTransition::modal().translucent();
        assert!(!translucent.opaque());
        assert_eq!(translucent.barrier_color(), None);

        let barrier = RouteTransition::modal().barrier(color);
        assert!(!barrier.opaque());
        assert_eq!(barrier.barrier_color(), Some(color));
        assert_eq!(barrier.clone().translucent().barrier_color(), Some(color));

        let modal = RouteTransition::modal();
        assert_eq!(barrier.name(), modal.name());
        assert_eq!(barrier.is_instant(), modal.is_instant());
        for role in [Role::Top, Role::Under] {
            for progress in [0.0, 0.5, 1.0] {
                let ctx = PoseContext::new(role, progress, Direction::Push);
                assert_eq!(barrier.pose(ctx), modal.pose(ctx));
            }
        }
    }

    #[test]
    fn barrier_fades_with_its_screen_and_holds_through_a_predictive_preview() {
        let mode = PoseMode::Transition(RouteTransition::modal(), Direction::Push);
        assert_eq!(barrier_opacity(&mode, Role::Top, 0.0), 0.0);
        assert_eq!(barrier_opacity(&mode, Role::Top, 0.25), 0.25);
        assert_eq!(barrier_opacity(&mode, Role::Top, 1.0), 1.0);
        assert_eq!(barrier_opacity(&mode, Role::Under, 0.0), 1.0);

        let predictive = PoseMode::Predictive(SwipeEdge::Left);
        assert_eq!(barrier_opacity(&predictive, Role::Top, 1.0), 1.0);
        assert_eq!(
            barrier_opacity(&predictive, Role::Top, PB_PREVIEW_SPLIT),
            1.0
        );
        assert_eq!(
            barrier_opacity(&predictive, Role::Top, PB_PREVIEW_SPLIT / 2.0),
            0.5
        );
        assert_eq!(barrier_opacity(&predictive, Role::Top, 0.0), 0.0);
    }
}
