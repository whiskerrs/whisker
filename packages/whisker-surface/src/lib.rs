//! Native GPU render targets for Whisker elements.
//!
//! `whisker-surface` does not draw. It hands a [`SurfaceDelegate`] the platform's native render
//! target, its size, and display-synchronized frames, so any graphics API (wgpu, Vulkan, Metal,
//! WebGPU) can draw into a Whisker element:
//!
//! ```ignore
//! let surface = Surface::new(MyRenderer::default());
//! surface.set_continuous(true);
//! render! { SurfaceView(surface: surface.clone(), style: css!(width: percent(100), height: px(300))) }
//! ```
//!
//! | Host | [`SurfaceHandle`] |
//! |---|---|
//! | iOS, macOS | [`SurfaceHandle::CoreAnimationLayer`] (a `CAMetalLayer`) |
//! | Android | [`SurfaceHandle::AndroidNativeWindow`] (an `ANativeWindow` from a `SurfaceView`, or a `TextureView` with [`AndroidView::TextureView`]) |
//! | Web | `SurfaceHandle::WebCanvas` (an `HTMLCanvasElement`) |
//! | Windows | [`SurfaceHandle::DCompSurfaceHandle`] |
//! | Linux | `SurfaceHandle::Dmabuf`, which takes finished frames instead of giving a window |

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::{Rc, Weak};
use std::time::Duration;

use whisker::prelude::*;
use whisker::runtime::{WeakRuntimeContext, current_runtime_context};
use whisker::{Done, Owner, Style, on_cleanup};

#[cfg(all(target_os = "linux", feature = "gtk"))]
mod linux;

#[cfg(target_os = "linux")]
pub use whisker::{DmabufFrame, DmabufPlane, DmabufSink};
pub use whisker::{NativeSurface, SurfaceHandle};

/// Physical pixel size of a surface and its pixels per logical pixel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceSize {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
}

/// One display-synchronized frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameInfo {
    /// Monotonic Host time of the frame.
    pub timestamp: Duration,
}

/// Receives a [`Surface`]'s native target and frames, always on the main thread.
///
/// A call never interrupts another one. What the Host reports during a call arrives right after it.
pub trait SurfaceDelegate: 'static {
    /// The target stays valid until [`SurfaceDelegate::destroyed`] returns. Called again after
    /// each `destroyed` when the Host recreates its target, for example on Android resume.
    fn created(&mut self, target: NativeSurface, size: SurfaceSize);
    fn resized(&mut self, size: SurfaceSize);
    fn frame(&mut self, frame: FrameInfo);
    /// Everything that references the target must be released before this returns.
    fn destroyed(&mut self);
}

/// A render target that a [`SurfaceView`] element shows.
///
/// Frames are delivered after creation, after each resize, after [`Surface::request_frame`], and
/// on every display refresh while [`Surface::set_continuous`] is on.
///
/// Only one `SurfaceView` can show it. When a second one appears, the first stops drawing.
#[derive(Clone)]
pub struct Surface {
    inner: Rc<Inner>,
}

struct Inner {
    /// An app can call from outside Whisker's runtime, where the View cannot be reached.
    context: Option<WeakRuntimeContext>,
    /// Has the signals that the delegate creates, which can stay longer than a View.
    owner: Owner,
    delegate: RefCell<Box<dyn SurfaceDelegate>>,
    /// Not delivered yet, because the delegate was running.
    waiting: RefCell<VecDeque<Event>>,
    /// Kept until the delegate has released it.
    target: RefCell<Option<NativeSurface>>,
    shown: RefCell<Option<Rc<Shown>>>,
    continuous: Cell<bool>,
    pending: Cell<bool>,
    /// Whether the Host calls `frame` without a request.
    ticking: Cell<bool>,
}

enum Event {
    Created(NativeSurface, SurfaceSize),
    Resized(SurfaceSize),
    Destroyed,
}

impl Surface {
    pub fn new(delegate: impl SurfaceDelegate) -> Self {
        Self {
            inner: Rc::new(Inner {
                context: current_runtime_context(),
                owner: Owner::detached_root(),
                delegate: RefCell::new(Box::new(delegate)),
                waiting: RefCell::default(),
                target: RefCell::default(),
                shown: RefCell::default(),
                continuous: Cell::new(false),
                pending: Cell::new(false),
                ticking: Cell::new(false),
            }),
        }
    }

    /// Delivers one more frame.
    pub fn request_frame(&self) {
        self.inner.pending.set(true);
        self.inner.wake();
    }

    /// Delivers a frame on every display refresh while on.
    pub fn set_continuous(&self, continuous: bool) {
        self.inner.continuous.set(continuous);
        if continuous {
            self.inner.wake();
        }
    }

    /// A handle that does not keep the surface alive, for use inside its own delegate.
    pub fn downgrade(&self) -> WeakSurface {
        WeakSurface(Rc::downgrade(&self.inner))
    }
}

/// A [`Surface`] that may have been dropped.
#[derive(Clone)]
pub struct WeakSurface(Weak<Inner>);

impl WeakSurface {
    pub fn upgrade(&self) -> Option<Surface> {
        self.0.upgrade().map(|inner| Surface { inner })
    }
}

impl Inner {
    fn wake(&self) {
        let Some(shown) = self.shown.borrow().clone() else {
            return;
        };
        if !self.ticking.replace(true) {
            self.in_context(|| shown.view.request_frame());
        }
    }

    fn in_context<R>(&self, f: impl FnOnce() -> R) -> R {
        let mut f = Some(f);
        let mut result = None;
        if let Some(context) = &self.context {
            context.enter(|| result = f.take().map(|f| f()));
        }
        result.unwrap_or_else(|| f.take().expect("the context did not run it")())
    }

    fn deliver(&self, event: Event) {
        self.waiting.borrow_mut().push_back(event);
        // The call that is running delivers it otherwise.
        if let Ok(mut delegate) = self.delegate.try_borrow_mut() {
            self.with_owner(|| self.deliver_waiting(&mut **delegate));
        }
    }

    fn with_owner<R>(&self, f: impl FnOnce() -> R) -> R {
        self.in_context(|| {
            // It is gone while the runtime shuts down.
            if self.owner.is_alive() {
                self.owner.with(f)
            } else {
                f()
            }
        })
    }

    fn deliver_waiting(&self, delegate: &mut dyn SurfaceDelegate) {
        loop {
            let event = self.waiting.borrow_mut().pop_front();
            match event {
                Some(Event::Created(target, size)) => {
                    self.target.replace(Some(target.clone()));
                    delegate.created(target, size);
                }
                Some(Event::Resized(size)) => delegate.resized(size),
                Some(Event::Destroyed) => {
                    delegate.destroyed();
                    self.target.take();
                }
                None => return,
            }
        }
    }

    /// Returns whether the Host should deliver another frame.
    fn frame(&self, frame: FrameInfo) -> bool {
        let Ok(mut delegate) = self.delegate.try_borrow_mut() else {
            return true;
        };
        self.pending.set(false);
        self.with_owner(|| {
            delegate.frame(frame);
            self.deliver_waiting(&mut **delegate);
        });
        let more = self.shown.borrow().is_some() && (self.continuous.get() || self.pending.get());
        self.ticking.set(more);
        more
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.in_context(|| self.owner.dispose());
    }
}

/// The Android view a [`SurfaceView`] draws into. Other Hosts ignore it.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum AndroidView {
    /// A `SurfaceView`: its own compositor layer behind the window, so Whisker elements behind it
    /// and transparent pixels in it are not visible.
    #[default]
    SurfaceView,
    /// A `TextureView`: composited like any other view, at the cost of an extra copy per frame.
    TextureView,
}

/// Shows a [`Surface`] in the element's box.
#[whisker::component]
pub fn surface_view(
    surface: Surface,
    style: Style,
    #[prop(default = AndroidView::default().into())] android_view: Signal<AndroidView>,
) -> Element {
    let view = ElementRef::<TargetView>::new();
    let shown = Rc::new(Shown {
        surface: surface.clone(),
        view: *view,
    });
    view.shown.set(Some(shown.clone()));
    on_cleanup(move || shown.leave());
    let texture_view = computed(move || android_view.get() == AndroidView::TextureView);
    render! {
        TargetView(element_ref: view, texture_view: texture_view, style: style.clone())
    }
}

/// What connects one [`SurfaceView`] with its [`Surface`].
struct Shown {
    surface: Surface,
    view: TargetView,
}

impl Shown {
    fn is_current(&self) -> bool {
        let shown = self.surface.inner.shown.borrow();
        shown
            .as_ref()
            .is_some_and(|shown| std::ptr::eq(&**shown, self))
    }

    fn enter(self: Rc<Self>, target: NativeSurface, size: SurfaceSize) {
        let inner = &self.surface.inner;
        if inner.shown.replace(Some(self.clone())).is_some() {
            inner.deliver(Event::Destroyed);
        }
        inner.ticking.set(true);
        inner.deliver(Event::Created(target, size));
    }

    fn leave(&self) {
        if self.is_current() {
            let inner = &self.surface.inner;
            inner.shown.take();
            inner.ticking.set(false);
            inner.deliver(Event::Destroyed);
        }
    }
}

/// The View of the platform. It reports a target, and then asks for frames as long as `frame`
/// returns true, starting with the frame in which it reported `created` or `resized`.
#[doc(hidden)]
#[whisker::view]
pub struct TargetView {
    shown: RwSignal<Option<Rc<Shown>>>,
}

#[doc(hidden)]
#[whisker::methods(TargetView)]
pub trait TargetViewSpec {
    /// Whether to draw into a `TextureView`, on Android.
    #[prop(default = false)]
    fn set_texture_view(&self, texture_view: bool);

    /// Asks for calls of `frame`.
    fn request_frame(&self);
}

#[whisker::handlers]
impl TargetView {
    fn created(&self, surface: NativeSurface, width: i32, height: i32, scale: f32) -> Done {
        if let Some(shown) = self.shown.get() {
            shown.enter(surface, size(width, height, scale));
        }
        Done
    }

    fn resized(&self, width: i32, height: i32, scale: f32) -> Done {
        if let Some(shown) = self.shown.get().filter(|shown| shown.is_current()) {
            let inner = &shown.surface.inner;
            inner.ticking.set(true);
            inner.deliver(Event::Resized(size(width, height, scale)));
        }
        Done
    }

    /// Returns whether the Host should deliver another frame. `time` is in seconds.
    fn frame(&self, time: f64) -> bool {
        let shown = self.shown.get().filter(|shown| shown.is_current());
        shown.is_some_and(|shown| {
            shown.surface.inner.frame(FrameInfo {
                timestamp: Duration::from_secs_f64(time.max(0.0)),
            })
        })
    }

    fn destroyed(&self) -> Done {
        if let Some(shown) = self.shown.get() {
            shown.leave();
        }
        Done
    }
}

fn size(width: i32, height: i32, scale: f32) -> SurfaceSize {
    SurfaceSize {
        width: width.max(0) as u32,
        height: height.max(0) as u32,
        scale,
    }
}

#[cfg(test)]
mod tests;
