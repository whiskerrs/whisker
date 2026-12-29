use std::any::Any;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::rc::Rc;

#[cfg(target_os = "linux")]
use crate::dmabuf::DmabufSink;

/// A GPU render target of the platform, which a View gives to a handler.
///
/// ```ignore
/// #[whisker::handlers]
/// impl Canvas {
///     fn created(&self, surface: NativeSurface) -> Done {
///         match surface.handle() {
///             SurfaceHandle::CoreAnimationLayer(layer) => self.render_to(*layer),
///             _ => {}
///         }
///         Done
///     }
/// }
/// ```
///
/// Every clone keeps the object behind the handle alive. The platform can still take its screen
/// space away, which the View reports with a handler of its own.
#[derive(Clone)]
pub struct NativeSurface {
    handle: SurfaceHandle,
    /// Releases the handle when the last clone is gone.
    _owner: Option<Rc<dyn Any>>,
}

/// What a [`NativeSurface`] is on this platform.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum SurfaceHandle {
    /// A `CAMetalLayer`.
    CoreAnimationLayer(NonNull<c_void>),
    /// An `ANativeWindow`.
    AndroidNativeWindow(NonNull<c_void>),
    /// An `HTMLCanvasElement`.
    #[cfg(target_arch = "wasm32")]
    WebCanvas(wasm_bindgen::JsValue),
    /// A DirectComposition surface handle from `DCompositionCreateSurfaceHandle`.
    DCompSurfaceHandle(NonNull<c_void>),
    #[cfg(target_os = "linux")]
    Dmabuf(DmabufSink),
}

impl NativeSurface {
    pub fn handle(&self) -> &SurfaceHandle {
        &self.handle
    }

    #[doc(hidden)]
    pub fn __new(handle: SurfaceHandle, owner: Option<Rc<dyn Any>>) -> Self {
        Self {
            handle,
            _owner: owner,
        }
    }
}

impl std::fmt::Debug for NativeSurface {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("NativeSurface").field(&self.handle).finish()
    }
}
