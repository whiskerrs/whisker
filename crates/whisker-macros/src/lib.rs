//! Procedural macros for Whisker.
//!
//! - [`main`] — designates the user's app entry. Generates typed Rust
//!   entry points for Desktop and the retained `whisker_view_*` ABI for
//!   mobile Hosts; the user writes `fn app() -> Element`.
//! - [`compose!`] — common named-argument/body syntax lowered to public
//!   builders. [`render!`] is its UI-named adapter; [`css!`] and [`routes!`]
//!   reuse the same syntax model.
//! - [`component`] — wraps a function so it runs inside a fresh
//!   reactive owner. The owner is registered against the function's
//!   fn pointer so the hot-reload remount path can find it. See
//!   `docs/reactivity-design.md`.

use proc_macro::TokenStream;
use quote::quote;
use syn::{ItemFn, parse_macro_input};

mod component;
mod compose;
mod contract;
mod css;
mod render;
mod routes;

/// Compose a declarative route tree using the same named-argument syntax as
/// [`render!`](macro@render) and [`css!`](macro@css).
#[proc_macro]
pub fn routes(input: TokenStream) -> TokenStream {
    let parsed = parse_macro_input!(input as routes::Routes);
    routes::expand(parsed).into()
}

fn expanded(result: syn::Result<proc_macro2::TokenStream>) -> TokenStream {
    result.unwrap_or_else(syn::Error::into_compile_error).into()
}

/// Pairs a struct with a Kotlin or Swift class of the same name.
///
/// [`methods`](macro@methods) declares what Rust can call on it. The value is
/// `Copy` and ends with the Owner that created it.
///
/// A field is an `RwSignal`, which starts with the `Default` of its type and
/// stays readable after the object has ended. The Host changes it through
/// [`handlers`](macro@handlers).
///
/// The CLI reads the source to generate the Host code, so write the attribute
/// with its full path, outside `#[cfg]` and other macros.
///
/// ```ignore
/// #[whisker::module]
/// pub struct Notes {}
///
/// #[whisker::methods(Notes)]
/// pub trait NotesSpec {
///     fn new(folder: &str) -> Result<Self, ModuleError>;
///     fn read(&self, name: &str) -> Result<Option<String>, ModuleError>;
/// }
/// ```
#[proc_macro_attribute]
pub fn module(attribute: TokenStream, item: TokenStream) -> TokenStream {
    parse_macro_input!(attribute as contract::NoArguments);
    expanded(contract::module(parse_macro_input!(item)))
}

/// Declares an object that can be placed on screen.
///
/// `render! { Video(…) }` creates it, and an `ElementRef::<Video>` reaches it. The trait marked
/// with [`methods`](macro@methods) has its props and operations:
///
/// ```ignore
/// #[whisker::view]
/// pub struct Video {
///     on_ended: EventCallback<f64>,
///     pub position: RwSignal<f64>,
/// }
///
/// #[whisker::methods(Video)]
/// pub trait VideoSpec {
///     #[prop]
///     fn set_src(&self, src: &str);
///     #[prop(default = false)]
///     fn set_looping(&self, looping: bool);
///     fn seek(&self, seconds: f64);
/// }
/// ```
///
/// - A `#[prop]` is a function of the builder: `Video(src: "a.mp4")`. It takes a value or a
///   signal, and it is required unless it has a `default`.
/// - Another method is an operation, `video.seek(1.0)`. It runs with the next frame, after the
///   props that changed before it, and does nothing while the View is not on screen.
/// - An `EventCallback` field is an event of the builder: `Video(on_ended: move |at| …)`.
/// - Another field is an `RwSignal`. It has the default value of its type until a
///   [`handler`](macro@handlers) sets it, and again when the reference moves to another element.
///
/// With `#[whisker::view(children)]` the View contains other elements, which Rust lays out and
/// its size comes from: `Card { Text("Hello") }`. The Host class places `context.container`,
/// which shows them, inside its own view.
///
/// On a platform without an implementation, the View is an empty box that shows its children.
#[proc_macro_attribute]
pub fn view(attribute: TokenStream, item: TokenStream) -> TokenStream {
    let arguments = parse_macro_input!(attribute);
    expanded(contract::view(arguments, parse_macro_input!(item)))
}

/// Declares the methods the Host class of a [`module`](macro@module) or a
/// [`view`](macro@view) implements.
///
/// Each method also becomes a method of the struct, with the visibility of the
/// trait. `new` returns `Result<Self, ModuleError>`, and so does every method
/// that returns a value, because an object can end at any time.
///
/// A Rust implementation, such as a fake in a test, implements the trait. Its
/// `new` receives a `ModuleContext` before the declared arguments.
#[proc_macro_attribute]
pub fn methods(attribute: TokenStream, item: TokenStream) -> TokenStream {
    expanded(contract::methods(
        parse_macro_input!(attribute),
        parse_macro_input!(item),
    ))
}

/// Declares what the Host tells an object of a [`module`](macro@module).
///
/// The Host class calls each handler as a method of its base class, and a Rust
/// implementation through `ModuleContext::handlers`, from any thread. It does
/// not wait: the handler runs later on the UI thread, in the order of the
/// calls. What a constructor sends is applied before `new` returns.
///
/// ```ignore
/// #[whisker::module]
/// pub struct Player { pub playing: RwSignal<bool> }
///
/// #[whisker::handlers]
/// impl Player {
///     fn on_playing(&self, playing: bool) { self.playing.set(playing); }
/// }
/// ```
///
/// A panic reaches the error boundary around the code that created the object.
#[proc_macro_attribute]
pub fn handlers(attribute: TokenStream, item: TokenStream) -> TokenStream {
    parse_macro_input!(attribute as contract::NoArguments);
    expanded(contract::handlers(parse_macro_input!(item)))
}

/// Marks a struct as a value that is copied between Rust and the Host.
///
/// It becomes a `data class` in Kotlin and a `struct` in Swift. Nothing is
/// derived for the Rust type.
#[proc_macro_attribute]
pub fn data(attribute: TokenStream, item: TokenStream) -> TokenStream {
    parse_macro_input!(attribute as contract::NoArguments);
    expanded(contract::data(parse_macro_input!(item)))
}

/// Runs an `async fn` as a test inside a new Whisker runtime.
///
/// Requires the `test-util` feature of `whisker`.
#[proc_macro_attribute]
pub fn test(attribute: TokenStream, item: TokenStream) -> TokenStream {
    parse_macro_input!(attribute as contract::NoArguments);
    expanded(contract::test(parse_macro_input!(item)))
}

/// Annotates the user's app function and generates the native Host entry points.
///
/// A function that returns `whisker::Element` fills one window, and the app ends with the last
/// window. A function that returns nothing opens no window, and the app runs until
/// `whisker::app::exit()`. It opens its windows with `whisker::window::open`. Only macOS, Linux, and
/// Windows have the second form. The others need a function under `#[cfg]` that returns an
/// `Element`.
///
/// ```ignore
/// use whisker::prelude::*;
///
/// #[whisker::main]
/// fn app() -> Element {
///     render! { View(style: css!(flex_grow: 1.0)) { Text(value: "Hello") } }
/// }
/// ```
///
/// Expands to (roughly):
///
/// ```ignore
/// fn app() -> Element { /* user body */ }
///
/// pub fn __whisker_application() -> Element { /* hot-patch dispatch to app */ }
/// pub fn __whisker_application_hash() -> u64 { /* root-remount signal */ }
///
/// // Android, iOS, and macOS only: retained-runtime C ABI.
/// #[unsafe(no_mangle)]
/// pub unsafe extern "C" fn whisker_view_create(/* Host callbacks */) -> *mut c_void;
/// #[unsafe(no_mangle)]
/// pub unsafe extern "C" fn whisker_view_tick(/* instance handle + viewport */) -> bool;
/// #[unsafe(no_mangle)]
/// pub unsafe extern "C" fn whisker_view_destroy(/* instance handle */);
/// ```
///
/// `request_frame` is the host's "wake up the render loop" callback. The
/// runtime invokes it when a signal update marks the tree dirty so the
/// host can unpause its `CADisplayLink` (or equivalent) to schedule the
/// next tick.
///
/// `whisker_view_tick` returns `true` when the runtime is idle after the tick;
/// the host can pause its render loop until the next `request_frame`
/// fires.
#[proc_macro_attribute]
pub fn main(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let mut func = parse_macro_input!(item as ItemFn);
    // A `#[cfg]` below this attribute has to remove what this generates, too.
    let is_cfg = |attribute: &syn::Attribute| attribute.path().is_ident("cfg");
    if func.attrs.iter().any(is_cfg) {
        let (cfgs, others) = func.attrs.into_iter().partition(is_cfg);
        func.attrs = others;
        let cfgs: Vec<_> = cfgs;
        return quote!(#(#cfgs)* #[::whisker::main] #func).into();
    }
    let fn_name = &func.sig.ident;
    let returns_nothing = match &func.sig.output {
        syn::ReturnType::Default => true,
        syn::ReturnType::Type(_, ty) => {
            matches!(&**ty, syn::Type::Tuple(tuple) if tuple.elems.is_empty())
        }
    };
    let entry = if returns_nothing {
        quote! {
            #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
            ::core::compile_error!(
                "`app()` has to return an `Element` on this platform, which always has a window"
            );

            #[doc(hidden)]
            pub const __WHISKER_APP: ::whisker::__main_runtime::Application =
                ::whisker::__main_runtime::Application::Startup(|| {
                    ::whisker::__main_runtime::call_user_startup(#fn_name)
                });
        }
    } else {
        quote! {
            // `call_user_app` is `#[inline(always)]` so the wrapper body
            // lands in the USER crate's compilation unit. Whether it
            // dispatches through `subsecond::call` or invokes `#fn_name()`
            // directly is decided by `whisker`'s own `hot-reload` feature,
            // so the user crate needs no matching feature.
            fn __whisker_app_dispatch() -> ::whisker::runtime::view::Element {
                ::whisker::__main_runtime::call_user_app(#fn_name)
            }

            #[doc(hidden)]
            pub const __WHISKER_APP: ::whisker::__main_runtime::Application =
                ::whisker::__main_runtime::Application::Window(__whisker_app_dispatch);

            // Typed Rust entry used by the native Desktop composition root. The
            // generated executable links the application rlib directly, so this
            // path needs neither a C ABI nor an encoded bridge payload.
            #[doc(hidden)]
            pub fn __whisker_application() -> ::whisker::runtime::view::Element {
                __whisker_app_dispatch()
            }
        }
    };

    // Deterministic hash of the app fn's token stream, so the
    // hot-reload runtime can ask "did the `app()` source change in this
    // patch?". FNV-1a over the token string: stable across compilations
    // of identical tokens (unlike `DefaultHasher`), and token-level so
    // formatting-only edits don't shift it.
    let body_hash = fnv1a64(&quote!(#func).to_string());

    let expanded = quote! {
        #func

        #entry

        /// Source hash read through the same hot-patch dispatch as the app
        /// body. Native Hosts use a changed value as the root-remount signal.
        #[doc(hidden)]
        pub fn __whisker_application_hash() -> u64 {
            __whisker_app_hash_dispatch()
        }

        // Source-hash pair for the full-remount trigger. The dispatch
        // wrapper routes through `call_app_hash`, so after a patch the
        // runtime reads the *patch dylib's* hash. A changed value means
        // the user edited `app()` itself — which no `#[component]`
        // remount can reflect — and the bootstrap re-runs it.
        #[doc(hidden)]
        fn __whisker_app_body_hash() -> u64 {
            #body_hash
        }

        #[doc(hidden)]
        fn __whisker_app_hash_dispatch() -> u64 {
            ::whisker::__main_runtime::call_app_hash(__whisker_app_body_hash)
        }

        // `#[unsafe(no_mangle)]`, not bare `#[no_mangle]`: this macro
        // expands in the USER crate's edition, and a bare `#[no_mangle]`
        // is a hard error under edition 2024.
        // Platform-neutral retained renderer entry points. Android and iOS
        // provide only wake/present callbacks; application construction,
        // layout, and frame production stay in shared Rust.
        #[cfg(any(target_os = "android", target_os = "ios", target_os = "macos", target_os = "windows"))]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn whisker_view_create(
            width: f32,
            height: f32,
            scale: f32,
            capabilities: *const ::whisker::__driver_abi::MobileHostCapabilities,
            request_frame: extern "C" fn(*mut ::std::ffi::c_void),
            request_frame_data: *mut ::std::ffi::c_void,
            bootstrap: ::whisker::__driver_abi::BootstrapCallback,
            bootstrap_data: *mut ::std::ffi::c_void,
            measure: ::whisker::__driver_abi::MeasureCallback,
            measure_data: *mut ::std::ffi::c_void,
            present_frame: ::whisker::__driver_abi::PresentFrameCallback,
            present_frame_data: *mut ::std::ffi::c_void,
            resource_command: ::whisker::__driver_abi::ResourceCommandCallback,
            resource_data: *mut ::std::ffi::c_void,
            invoke_module: ::whisker::__driver_abi::InvokeModuleCallback,
            observe_module: ::whisker::__driver_abi::ObserveModuleCallback,
            module_data: *mut ::std::ffi::c_void,
        ) -> *mut ::std::ffi::c_void {
            unsafe { ::whisker::__driver_runtime::create(
                width,
                height,
                scale,
                capabilities,
                request_frame,
                request_frame_data,
                bootstrap,
                bootstrap_data,
                measure,
                measure_data,
                present_frame,
                present_frame_data,
                resource_command,
                resource_data,
                invoke_module,
                observe_module,
                module_data,
                __WHISKER_APP,
                __whisker_app_hash_dispatch,
            ) }
        }

        #[cfg(any(target_os = "android", target_os = "ios", target_os = "macos", target_os = "windows"))]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn whisker_view_present_bytes(
            handle: *mut ::std::ffi::c_void,
            present: ::whisker::__driver_abi::PresentBytesCallback,
            data: *mut ::std::ffi::c_void,
        ) {
            // SAFETY: The Host passes its live runtime handle on the UI thread.
            unsafe { ::whisker::__driver_runtime::present_bytes(handle, present, data) }
        }

        #[cfg(any(target_os = "android", target_os = "ios", target_os = "macos", target_os = "windows"))]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn whisker_view_tick(
            handle: *mut ::std::ffi::c_void,
            timestamp_ms: f64,
            width: f32,
            height: f32,
            scale: f32,
        ) -> bool {
            unsafe {
                ::whisker::__driver_runtime::tick(
                    handle,
                    timestamp_ms,
                    width,
                    height,
                    scale,
                )
            }
        }

        #[cfg(any(target_os = "android", target_os = "ios", target_os = "macos", target_os = "windows"))]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn whisker_view_drive_background(handle: *mut ::std::ffi::c_void) {
            // SAFETY: The Host passes its live runtime handle on the UI thread.
            unsafe { ::whisker::__driver_runtime::drive_background(handle) }
        }

        #[cfg(any(target_os = "android", target_os = "ios", target_os = "macos", target_os = "windows"))]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn whisker_view_pause(
            handle: *mut ::std::ffi::c_void,
        ) -> bool {
            unsafe { ::whisker::__driver_runtime::pause(handle) }
        }

        #[cfg(any(target_os = "android", target_os = "ios", target_os = "macos", target_os = "windows"))]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn whisker_view_resume(
            handle: *mut ::std::ffi::c_void,
        ) -> bool {
            unsafe { ::whisker::__driver_runtime::resume(handle) }
        }

        #[cfg(any(target_os = "android", target_os = "ios", target_os = "macos", target_os = "windows"))]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn whisker_view_destroy(
            handle: *mut ::std::ffi::c_void,
        ) {
            unsafe { ::whisker::__driver_runtime::destroy(handle) }
        }

        #[cfg(any(target_os = "android", target_os = "ios", target_os = "macos", target_os = "windows"))]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn whisker_view_dispatch_event(
            handle: *mut ::std::ffi::c_void,
            timestamp_ms: f64,
            node: u64,
            name: *const u8,
            name_len: usize,
            detail: *const ::whisker::__driver_abi::WhiskerValueRaw,
        ) -> bool {
            unsafe {
                ::whisker::__driver_runtime::dispatch_event(
                    handle,
                    timestamp_ms,
                    node,
                    name,
                    name_len,
                    detail,
                )
            }
        }

        #[cfg(any(target_os = "android", target_os = "ios", target_os = "macos", target_os = "windows"))]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn whisker_view_dispatch_wheel(
            handle: *mut ::std::ffi::c_void,
            timestamp_ms: f64,
            x: f32,
            y: f32,
            delta_x: f64,
            delta_y: f64,
            ctrl_key: bool,
            scroller: u64,
            scroll_nodes: *const u64,
            scroll_offsets: *const f32,
            scroll_count: usize,
        ) -> bool {
            unsafe {
                ::whisker::__driver_runtime::dispatch_wheel(
                    handle,
                    timestamp_ms,
                    x,
                    y,
                    delta_x,
                    delta_y,
                    ctrl_key,
                    scroller,
                    scroll_nodes,
                    scroll_offsets,
                    scroll_count,
                )
            }
        }

        #[cfg(any(target_os = "android", target_os = "ios", target_os = "macos", target_os = "windows"))]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn whisker_view_dispatch_pointer(
            handle: *mut ::std::ffi::c_void,
            timestamp_ms: f64,
            event: u32,
            pointer_id: u64,
            pointer_kind: u32,
            x: f32,
            y: f32,
            buttons: u32,
            changed_button: i16,
            scroll_nodes: *const u64,
            scroll_offsets: *const f32,
            scroll_count: usize,
        ) -> bool {
            unsafe {
                ::whisker::__driver_runtime::dispatch_pointer(
                    handle,
                    timestamp_ms,
                    event,
                    pointer_id,
                    pointer_kind,
                    x,
                    y,
                    buttons,
                    changed_button,
                    scroll_nodes,
                    scroll_offsets,
                    scroll_count,
                )
            }
        }

        #[cfg(any(target_os = "android", target_os = "ios", target_os = "macos", target_os = "windows"))]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn whisker_view_dispatch_module_event(
            handle: *mut ::std::ffi::c_void,
            module: *const u8,
            module_len: usize,
            event: *const u8,
            event_len: usize,
            payload: *const ::whisker::__driver_abi::WhiskerValueRaw,
        ) -> bool {
            unsafe {
                ::whisker::__driver_runtime::dispatch_module_event(
                    handle,
                    module,
                    module_len,
                    event,
                    event_len,
                    payload,
                )
            }
        }

        #[cfg(any(target_os = "android", target_os = "ios", target_os = "macos", target_os = "windows"))]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn whisker_view_dispatch_resource_event(
            handle: *mut ::std::ffi::c_void,
            event: *const ::whisker::__driver_abi::MobileResourceEvent,
        ) -> bool {
            unsafe {
                ::whisker::__driver_runtime::dispatch_resource_event(handle, event)
            }
        }

        #[cfg(any(target_os = "android", target_os = "macos", target_os = "windows"))]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn whisker_app_set_host(
            host: *const ::whisker::__driver_abi::MobileAppHost,
        ) {
            unsafe { ::whisker::__driver_runtime::set_app_host(host) }
        }

        #[cfg(any(target_os = "macos", target_os = "windows"))]
        #[unsafe(no_mangle)]
        pub extern "C" fn whisker_app_start() -> bool {
            ::whisker::__driver_runtime::start_app(__WHISKER_APP)
        }

        #[cfg(target_os = "windows")]
        #[unsafe(no_mangle)]
        pub extern "C" fn whisker_app_end() {
            ::whisker::__driver_runtime::end_app()
        }

        #[cfg(any(target_os = "macos", target_os = "windows"))]
        #[unsafe(no_mangle)]
        pub extern "C" fn whisker_app_reopen() -> bool {
            ::whisker::__driver_runtime::reopen_app()
        }

        #[cfg(any(target_os = "android", target_os = "ios", target_os = "macos"))]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn whisker_module_set_resolver(
            resolve: ::whisker::__driver_abi::ResolveModuleCallback,
        ) {
            ::whisker::__driver_runtime::use_platform_loop();
            ::whisker::__driver_runtime::set_module_resolver(resolve)
        }

        #[cfg(any(target_os = "android", target_os = "ios", target_os = "macos"))]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn whisker_module_finish(
            call: i64,
            failed: bool,
            integer: i64,
            kind: u32,
            data: *const ::std::ffi::c_void,
            count: usize,
        ) {
            unsafe {
                ::whisker::__driver_runtime::finish_module_call(
                    call, failed, integer, kind, data, count,
                )
            }
        }

        #[cfg(any(target_os = "android", target_os = "ios", target_os = "macos"))]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn whisker_module_notify(
            object: i64,
            handler: u32,
            arguments: *const u8,
            count: usize,
        ) {
            unsafe {
                ::whisker::__driver_runtime::notify_module(object, handler, arguments, count)
            }
        }

        #[cfg(any(target_os = "android", target_os = "ios", target_os = "macos"))]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn whisker_module_ask(
            object: i64,
            handler: u32,
            arguments: *const u8,
            count: usize,
            answered: *mut usize,
        ) -> *const u8 {
            unsafe {
                ::whisker::__driver_runtime::ask_module(
                    object, handler, arguments, count, answered,
                )
            }
        }

        #[cfg(any(target_os = "android", target_os = "ios", target_os = "macos"))]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn whisker_module_ask_with_surface(
            object: i64,
            handler: u32,
            arguments: *const u8,
            count: usize,
            surface: *mut ::std::ffi::c_void,
        ) {
            unsafe {
                ::whisker::__driver_runtime::ask_module_with_surface(
                    object, handler, arguments, count, surface,
                )
            }
        }

        #[cfg(any(target_os = "android", target_os = "ios", target_os = "macos"))]
        #[unsafe(no_mangle)]
        pub extern "C" fn whisker_module_start_runtime() {
            ::whisker::__driver_runtime::start_runtime();
        }

        #[cfg(any(target_os = "android", target_os = "ios", target_os = "macos"))]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn whisker_module_notify_class(
            module: *const u8,
            module_len: usize,
            check: u64,
            handler: u32,
            arguments: *const u8,
            count: usize,
        ) {
            unsafe {
                ::whisker::__driver_runtime::notify_class(
                    module, module_len, check, handler, arguments, count,
                )
            }
        }

        #[cfg(any(target_os = "android", target_os = "ios", target_os = "macos"))]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn whisker_module_ask_class(
            module: *const u8,
            module_len: usize,
            check: u64,
            handler: u32,
            arguments: *const u8,
            count: usize,
            answered: *mut usize,
        ) -> *const u8 {
            unsafe {
                ::whisker::__driver_runtime::ask_class(
                    module, module_len, check, handler, arguments, count, answered,
                )
            }
        }

        #[cfg(any(target_os = "android", target_os = "ios", target_os = "macos"))]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn whisker_module_request(
            module: *const u8,
            module_len: usize,
            check: u64,
            handler: u32,
            arguments: *const u8,
            count: usize,
            call: i64,
            reply: ::whisker::__driver_abi::ModuleReplyCallback,
        ) {
            unsafe {
                ::whisker::__driver_runtime::request_class(
                    module, module_len, check, handler, arguments, count, call, reply,
                )
            }
        }

        #[cfg(any(target_os = "android", target_os = "ios", target_os = "macos"))]
        #[unsafe(no_mangle)]
        pub extern "C" fn whisker_module_cancel_request(call: i64) {
            ::whisker::__driver_runtime::cancel_class_request(call);
        }

        #[cfg(target_os = "windows")]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn whisker_module_ask_named(
            object: i64,
            handler: *const u8,
            handler_len: usize,
            arguments: *const ::whisker::__driver_abi::WhiskerValueRaw,
            surface: *mut ::std::ffi::c_void,
            result: ::whisker::__driver_abi::ModuleResultCallback,
            result_data: *mut ::std::ffi::c_void,
        ) {
            unsafe {
                ::whisker::__driver_runtime::ask_module_named(
                    object, handler, handler_len, arguments, surface, result, result_data,
                )
            }
        }

        // Anchor symbol the vendored subsecond fork uses to compute
        // the ASLR slide between this dylib's static layout and its
        // runtime load address. Both the host dylib and every patch
        // dylib must export it so
        // `dlsym(RTLD_DEFAULT, "whisker_aslr_anchor")` resolves inside
        // the user's `.so`.
        //
        // A unique name rather than upstream subsecond's `main`
        // sentinel: on Android the process linker namespace already
        // holds several `main` symbols (`app_process64`'s, plus prior
        // memfd patches), so a dlsym for `main` returns the wrong one
        // and the slide math computes garbage.
        //
        // The stub never runs — it only needs to exist in the export
        // list at a known static address.
        #[cfg(not(target_arch = "wasm32"))]
        #[unsafe(no_mangle)]
        pub extern "C" fn whisker_aslr_anchor() -> ::std::ffi::c_int { 0 }
    };

    expanded.into()
}

/// FNV-1a 64-bit over a string. Used for the `#[whisker::main]`
/// app-body hash and the `#[component]` props-layout hash, both of
/// which must produce the same value for the same token string in every
/// rustc process (host fat build AND thin patch build) — which rules
/// out `DefaultHasher`.
pub(crate) fn fnv1a64(s: &str) -> u64 {
    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0000_0100_0000_01B3;
    let mut h = FNV_OFFSET;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(FNV_PRIME);
    }
    h
}

/// Fine-grained renderer macro. Emits imperative element-creation
/// code that calls into `whisker::runtime::view` through the
/// thread-local installed renderer, and returns an `Element`.
///
/// ```ignore
/// use whisker::prelude::*;
///
/// let handle = render! {
///     View(
///         style: css!(padding: px(16)),
///         on_tap: move |_| println!("tapped"),
///     ) {
///         Text(value: "Hello, world")
///     }
/// };
/// ```
///
/// Every node resolves as an ordinary Rust path with `builder`, setter,
/// optional `body`, and `build` methods. Children may be builder nodes, string
/// literals, `{expr}` values, or `..iterable` spreads.
#[proc_macro]
pub fn render(input: TokenStream) -> TokenStream {
    render::expand(input)
}

/// Compose one public builder tree. `render!` is the UI-named adapter over
/// this same lowering.
#[proc_macro]
pub fn compose(input: TokenStream) -> TokenStream {
    compose::expand_root(input.into()).into()
}

/// `css!(name: value, …)` — kwarg syntax for the `Css` builder.
///
/// Lowers to a `Css::builder()` method chain (`Css::builder().name(value)
/// .…`). `Css` is taken from the call site's scope, so
/// `use whisker::prelude::*` (which re-exports `Css`) is the only
/// import callers need.
///
/// The proc-macro implementation tolerates partial input from
/// rust-analyzer's completion engine: a kwarg whose value hasn't
/// been typed yet (`css!(back|`) is expanded as
/// `.<name>(())` so RA still sees a real method-call site and
/// fires its method-name completion. The unit `()` is intentionally
/// type-incorrect; the program already doesn't compile while the
/// user is mid-typing.
///
/// ```ignore
/// use whisker::prelude::*;
///
/// let s = css!(
///     background_color: Color::hex(0x1A1330),
///     padding: (px(8), px(16)),
///     border: Border::new().width(px(1)).style(BorderStyle::Solid),
/// );
/// ```
///
#[proc_macro]
pub fn css(input: TokenStream) -> TokenStream {
    css::expand(input.into()).into()
}

/// Mark a function as a Whisker reactive component.
///
/// The macro takes the user's `fn xxx(a: A, b: B) -> Element`
/// and emits both:
///
/// 1. A `XxxProps` struct plus a public PascalCase marker and hand-rolled
///    builder, so callers can use `Xxx::builder().a(...).b(...).build()`.
///    Each setter accepts `impl Into<T>` for `Into` coercion on the
///    call side (`&str` → `String`, `i32` → `f64`, …).
///    `Option<T>` props get a strip-option setter (accept the inner
///    `T`) and default to `None` when omitted. `Children` props get
///    a default empty closure. A `#[prop(default = expr)]` attribute
///    on a parameter inserts `expr` as the field's default at `.build()`.
///    Const-bool type state makes every required field a compile-time check.
///
/// 2. A rewritten `fn xxx(__props: XxxProps) -> Element` whose
///    body destructures the props back into local variables and runs
///    the user's original `#block` inside the existing
///    `mount_component_remountable` machinery (per-component
///    remount + subsecond hot-reload integration).
///
/// The generated marker is a normal public Rust API. `render!`'s
/// `Xxx(a: …, b: …)` syntax lowers to the same builder chain and adds no
/// component-specific execution path.
///
/// ```ignore
/// use whisker::prelude::*;
///
/// #[component]
/// fn counter(initial: i32) -> Element {
///     let count = signal(initial);
///     render! { /* ... */ }
/// }
///
/// // Macro and direct-builder call sites are equivalent:
/// render! { Counter(initial: 0) }
/// Counter::builder().initial(0).build();
/// ```
#[proc_macro_attribute]
pub fn component(_attr: TokenStream, item: TokenStream) -> TokenStream {
    component::expand(item.into()).into()
}
