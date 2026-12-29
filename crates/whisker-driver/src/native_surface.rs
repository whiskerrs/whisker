//! A [`NativeSurface`] with a reference of its own to what the Host passed.

use std::ffi::c_void;
use std::ptr::NonNull;
use std::rc::Rc;

use whisker_runtime::{NativeSurface, SurfaceHandle};

struct Owned(NonNull<c_void>);

/// # Safety
///
/// `surface` is what the Host of this platform passes and is valid during the call.
pub(super) unsafe fn retain(surface: NonNull<c_void>) -> NativeSurface {
    // SAFETY: the caller guarantees that it is valid.
    let own = unsafe { platform::retain(surface) };
    NativeSurface::__new(platform::handle(own), Some(Rc::new(Owned(own))))
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: `retain` made this reference, and only this value has it.
        unsafe { platform::release(self.0) };
    }
}

#[cfg(target_os = "android")]
mod platform {
    use super::*;

    #[link(name = "android")]
    unsafe extern "C" {
        fn ANativeWindow_acquire(window: *mut c_void);
        fn ANativeWindow_release(window: *mut c_void);
    }

    pub unsafe fn retain(window: NonNull<c_void>) -> NonNull<c_void> {
        // SAFETY: the caller passes a valid `ANativeWindow`.
        unsafe { ANativeWindow_acquire(window.as_ptr()) };
        window
    }

    pub unsafe fn release(window: NonNull<c_void>) {
        // SAFETY: the caller has a reference from `retain`.
        unsafe { ANativeWindow_release(window.as_ptr()) };
    }

    pub fn handle(window: NonNull<c_void>) -> SurfaceHandle {
        SurfaceHandle::AndroidNativeWindow(window)
    }
}

#[cfg(any(target_os = "ios", target_os = "macos"))]
mod platform {
    use super::*;

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_retain(object: *mut c_void) -> *mut c_void;
        fn objc_release(object: *mut c_void);
    }

    pub unsafe fn retain(layer: NonNull<c_void>) -> NonNull<c_void> {
        // SAFETY: the caller passes a valid `CAMetalLayer`.
        unsafe { objc_retain(layer.as_ptr()) };
        layer
    }

    pub unsafe fn release(layer: NonNull<c_void>) {
        // SAFETY: the caller has a reference from `retain`.
        unsafe { objc_release(layer.as_ptr()) };
    }

    pub fn handle(layer: NonNull<c_void>) -> SurfaceHandle {
        SurfaceHandle::CoreAnimationLayer(layer)
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use super::*;

    const DUPLICATE_SAME_ACCESS: u32 = 2;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn DuplicateHandle(
            source_process: *mut c_void,
            source: *mut c_void,
            target_process: *mut c_void,
            target: *mut *mut c_void,
            access: u32,
            inherit: i32,
            options: u32,
        ) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }

    pub unsafe fn retain(surface: NonNull<c_void>) -> NonNull<c_void> {
        let mut own = std::ptr::null_mut();
        // SAFETY: the caller passes a valid handle of this process, and `own` can be written.
        unsafe {
            let process = GetCurrentProcess();
            DuplicateHandle(
                process,
                surface.as_ptr(),
                process,
                &mut own,
                0,
                0,
                DUPLICATE_SAME_ACCESS,
            );
        }
        NonNull::new(own).expect("the Host passes a valid surface handle")
    }

    pub unsafe fn release(surface: NonNull<c_void>) {
        // SAFETY: the caller has a handle from `retain`.
        unsafe { CloseHandle(surface.as_ptr()) };
    }

    pub fn handle(surface: NonNull<c_void>) -> SurfaceHandle {
        SurfaceHandle::DCompSurfaceHandle(surface)
    }
}

/// The Rust Hosts of these platforms make a [`NativeSurface`] themselves.
#[cfg(not(any(
    target_os = "android",
    target_os = "ios",
    target_os = "macos",
    target_os = "windows"
)))]
mod platform {
    use super::*;

    pub unsafe fn retain(surface: NonNull<c_void>) -> NonNull<c_void> {
        surface
    }

    pub unsafe fn release(_: NonNull<c_void>) {}

    pub fn handle(_: NonNull<c_void>) -> SurfaceHandle {
        unreachable!("this platform has no C boundary")
    }
}
