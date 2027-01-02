//! Core runtime for Whisker.
//!
//! Public surface:
//!
//! - [`element`] — the [`ElementTag`] enum that
//!   the macro emit and the C bridge agree on.
//! - [`reactive`] — Leptos-style fine-grained reactivity: signals,
//!   effects, memos, owner tree, component lifecycle, context.
//! - [`view`] — element-handle + type-erased renderer (`DynRenderer`)
//!   the `render!` macro emits against. Includes `Show` / `For`
//!   control flow.
//! - [`runtime_wake`] — Host's "wake up" callback, pinged by the reactive
//!   scheduler when new work appears.
//! - `dispatch` — instance-scoped posting back to the Host-owned runtime
//!   thread from background work.

pub mod anim_hook;
#[doc(hidden)]
pub mod app_host;
mod background_resources;
mod dispatch;
#[cfg(target_os = "linux")]
mod dmabuf;
pub mod element;
mod element_registry;
pub mod event;
mod frame_timing;
#[doc(hidden)]
pub mod lifetime;
pub mod module;
#[doc(hidden)]
pub mod module_object;
mod native_surface;
pub mod reactive;
mod running_method;
mod runtime_context;
mod runtime_instance;
#[doc(hidden)]
pub mod runtime_local;
pub mod runtime_wake;
mod standard_ui;
mod surface_runtime;
pub mod task;
#[doc(hidden)]
pub mod text_query;
pub mod time;
mod transform_interpolation;
pub mod value;
pub mod view;
mod viewport;
mod window;

/// Link-time registration hooks for Views that have a C++ implementation.
///
/// This is macro plumbing rather than application API.
#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub mod __linked_elements {
    pub use crate::element_registry::LINKED_ELEMENT_PROVIDERS;
    pub use linkme::*;
}

#[doc(hidden)]
pub use dispatch::drain_runtime_dispatches;
pub use dispatch::{RuntimeDispatcher, runtime_dispatcher};
#[cfg(target_os = "linux")]
#[doc(hidden)]
pub use dmabuf::DmabufPresenter;
#[cfg(target_os = "linux")]
pub use dmabuf::{DmabufFrame, DmabufPlane, DmabufSink};
pub use element::ElementTag;
pub use element_registry::{
    ElementAuthoringBinding, ElementProviderMetadata, ElementRegistry, ElementRegistryBuilder,
    ElementRegistryError,
};
pub use frame_timing::FrameTiming;
pub use module_object::ModuleError;
pub use native_surface::{NativeSurface, SurfaceHandle};
pub use runtime_context::RuntimeContext;
#[doc(hidden)]
pub use runtime_context::{WeakRuntimeContext, current_runtime_context};
pub use runtime_instance::{
    RuntimeDrive, RuntimeDriveError, RuntimeEventError, RuntimeInstance, RuntimeLifecycle,
    RuntimeLifecycleError,
};
pub use runtime_wake::{RuntimeWake, RuntimeWakeHandle};
pub use standard_ui::{
    MODULE_CONTAINER_ELEMENT_NAME, MODULE_VIEW_ELEMENT_NAME, REFRESH_ENABLED_PROPERTY,
    REFRESHING_PROPERTY, SCROLL_BY_COMMAND, SCROLL_ENABLED_PROPERTY, SCROLL_TO_COMMAND,
    SCROLL_VIEW_ELEMENT_NAME, TEXT_ELEMENT_NAME, VIEW_ELEMENT_NAME, scroll_view_element_binding,
    text_element_binding, view_element_binding,
};
pub use surface_runtime::{
    InputDispatch, ResourceEventApply, RuntimeBindingError, RuntimeFrame, RuntimeFrameError,
    RuntimeInputError, RuntimeLayoutError, RuntimePresentError, RuntimeResourceError,
    SurfaceRuntime, standard_element_registrations,
};
pub use viewport::{Viewport, viewport};
#[doc(hidden)]
pub use window::window_host;
