//! Safe FFI Host adapter for Whisker's retained Rust runtime.
//!
//! Android and iOS link this crate at their native boundary. It owns the
//! runtime instance behind an opaque C handle, translates borrowed ABI values,
//! and adapts native callbacks to core's [`whisker_runtime`] Host interfaces.
//! The Linux Host uses those interfaces directly and takes only the shared
//! runtime and the event loop from here. The Web Host does not need this crate.

#[doc(hidden)]
pub mod abi;
#[doc(hidden)]
pub mod ffi_app;
#[doc(hidden)]
pub mod ffi_module;
#[doc(hidden)]
pub mod ffi_object;
#[doc(hidden)]
pub mod ffi_runtime;
#[doc(hidden)]
pub mod host_loop;
#[doc(hidden)]
pub mod shared_runtime;
mod value_codec;

/// Forces Android's JNI glue archive into the final application library.
#[cfg(target_os = "android")]
#[doc(hidden)]
pub fn ensure_mobile_bridge_linked() {
    unsafe { whisker_driver_sys::whisker_mobile_bridge_anchor() }
}

#[cfg(not(target_os = "android"))]
#[doc(hidden)]
pub fn ensure_mobile_bridge_linked() {}
