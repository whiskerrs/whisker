//! Adapter between generated module glue and the runtime's module objects.

use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::OnceLock;

use whisker_driver_sys::{
    CallModuleCallback, MODULE_ANSWER_BYTES, MODULE_ANSWER_NONE, MODULE_ANSWER_UTF8,
    MODULE_ANSWER_UTF16, MODULE_ARGUMENT_BOOL, MODULE_ARGUMENT_BORROWED, MODULE_ARGUMENT_BYTES,
    MODULE_ARGUMENT_NUMBER, MODULE_ARGUMENT_OBJECT, MODULE_ARGUMENT_TEXT, MODULE_ARGUMENT_WINDOW,
    MobileModuleAnswer, MobileModuleArgument, MobileModuleClass, ModuleReplyCallback,
    ModuleResultCallback, ResolveModuleCallback, WhiskerStringRef, WhiskerValueRaw,
};
use whisker_runtime::RuntimeDispatcher;
use whisker_runtime::module_object::{
    Answer, Argument, ClassHandler, ModuleError, NativeClass, Thrown, cancel_request,
};

use crate::shared_runtime::{shared_dispatcher, shared_runtime};
use crate::value_codec::{RawValueArena, decode_value};

#[path = "native_surface.rs"]
mod native_surface;

static RESOLVE: OnceLock<ResolveModuleCallback> = OnceLock::new();

/// Installs the Host's lookup of generated glue. Later calls do nothing.
pub fn set_module_resolver(resolve: ResolveModuleCallback) {
    let _ = RESOLVE.set(resolve);
    whisker_runtime::module_object::set_native_resolver(|name| {
        let mut class = MobileModuleClass {
            data: std::ptr::null_mut(),
            check: 0,
            call: None,
            view: 0,
        };
        if !RESOLVE.get()?(name.as_ptr(), name.len(), &mut class) {
            return None;
        }
        if class.view != 0 {
            return Some(Box::leak(Box::new(ViewClass {
                check: class.check,
                number: class.view,
            })));
        }
        // The runtime resolves each class once and keeps it for the process.
        Some(Box::leak(Box::new(Glue {
            data: class.data,
            check: class.check,
            call: class.call?,
        })))
    });
}

struct ViewClass {
    check: u64,
    number: u32,
}

impl NativeClass for ViewClass {
    fn check(&self) -> u64 {
        self.check
    }

    fn call(&self, _: u32, _: &[Argument<'_>]) -> Result<Answer, Thrown> {
        Err(ModuleError::Unavailable.into())
    }

    fn view(&self) -> u32 {
        self.number
    }
}

struct Glue {
    data: *mut c_void,
    check: u64,
    call: CallModuleCallback,
}

/// The whole argument list lives on the stack, so a call allocates nothing for it.
const MAX_ARGUMENTS: usize = 16;

impl NativeClass for Glue {
    fn check(&self) -> u64 {
        self.check
    }

    fn call(&self, method: u32, arguments: &[Argument<'_>]) -> Result<Answer, Thrown> {
        let mut raw = [EMPTY; MAX_ARGUMENTS];
        for (raw, argument) in raw[..arguments.len()].iter_mut().zip(arguments) {
            *raw = encode(argument);
        }
        let mut received = Received::default();
        let mut answer = MobileModuleAnswer {
            failed: false,
            integer: 0,
            data: (&raw mut received).cast(),
            reserve,
        };
        (self.call)(
            self.data,
            method,
            raw.as_ptr(),
            arguments.len(),
            &mut answer,
        );
        received.decode(answer.failed, answer.integer)
    }
}

/// Gives an `async` call its result, on the UI thread.
///
/// # Safety
///
/// `data` holds `count` units of `kind`, aligned for it.
pub unsafe fn finish_module_call(
    call: i64,
    failed: bool,
    integer: i64,
    kind: u32,
    data: *const c_void,
    count: usize,
) {
    let mut received = Received::default();
    if kind != MODULE_ANSWER_NONE {
        let into = reserve((&raw mut received).cast(), kind, count);
        let size = if kind == MODULE_ANSWER_UTF16 { 2 } else { 1 };
        if count > 0 {
            // SAFETY: both sides hold `count` units of this size.
            unsafe { into.copy_from_nonoverlapping(data, count * size) };
        }
    }
    whisker_runtime::module_object::finish(call, received.decode(failed, integer));
}

/// Queues a call of a handler, from any thread.
///
/// # Safety
///
/// `arguments` holds `count` bytes.
pub unsafe fn notify_module(object: i64, handler: u32, arguments: *const u8, count: usize) {
    let arguments = match count {
        0 => Vec::new(),
        // SAFETY: the caller guarantees `count` readable bytes.
        _ => unsafe { std::slice::from_raw_parts(arguments, count) }.to_vec(),
    };
    whisker_runtime::module_object::notify_packed(object, handler, arguments);
}

/// Calls a handler with an answer, on the UI thread. Returns its packed answer, whose length goes
/// to `answered`, or null when the object is gone. The answer is valid until the next call.
///
/// # Safety
///
/// `arguments` holds `count` bytes, and `answered` can be written.
pub unsafe fn ask_module(
    object: i64,
    handler: u32,
    arguments: *const u8,
    count: usize,
    answered: *mut usize,
) -> *const u8 {
    // SAFETY: the caller guarantees `count` readable bytes.
    let arguments = unsafe { bytes(arguments, count) };
    let answer =
        whisker_runtime::module_object::ask_packed(object, handler, arguments, None, |answer| {
            (answer.as_ptr(), answer.len())
        });
    let (data, length) = answer.unwrap_or((std::ptr::null(), 0));
    // SAFETY: the caller guarantees that it can be written.
    unsafe { *answered = length };
    data
}

unsafe fn bytes<'a>(start: *const u8, count: usize) -> &'a [u8] {
    match count {
        0 => &[],
        // SAFETY: the caller guarantees `count` readable bytes.
        _ => unsafe { std::slice::from_raw_parts(start, count) },
    }
}

/// Calls a handler that takes a surface and returns `Done`, on the UI thread.
///
/// # Safety
///
/// `arguments` holds `count` bytes. `surface` is an `ANativeWindow`, a `CAMetalLayer`, or a
/// DirectComposition surface handle, and is valid during the call.
pub unsafe fn ask_module_with_surface(
    object: i64,
    handler: u32,
    arguments: *const u8,
    count: usize,
    surface: *mut c_void,
) {
    // SAFETY: the caller guarantees `count` readable bytes.
    let arguments = unsafe { bytes(arguments, count) };
    let surface = NonNull::new(surface).expect("the Host passes a surface");
    // SAFETY: the caller guarantees that it is valid.
    let surface = unsafe { native_surface::retain(surface) };
    whisker_runtime::module_object::ask_packed(object, handler, arguments, Some(&surface), |_| ());
}

/// Creates the runtime unless it exists, on the UI thread.
pub fn start_runtime() {
    shared_runtime();
}

/// Works from any thread, so it needs a runtime that exists.
fn dispatcher() -> RuntimeDispatcher {
    shared_dispatcher().expect("the Host starts the runtime first")
}

/// # Safety
///
/// `module` holds `module_len` bytes.
unsafe fn class_handler(
    module: *const u8,
    module_len: usize,
    check: u64,
    handler: u32,
) -> ClassHandler {
    // SAFETY: the caller guarantees the readable bytes.
    let module = std::str::from_utf8(unsafe { bytes(module, module_len) });
    ClassHandler::find(module.expect("the Host passes UTF-8"), check, handler)
}

/// Queues a call of a handler without `&self`, from any thread.
///
/// # Safety
///
/// `module` holds `module_len` bytes and `arguments` holds `count`.
pub unsafe fn notify_class(
    module: *const u8,
    module_len: usize,
    check: u64,
    handler: u32,
    arguments: *const u8,
    count: usize,
) {
    // SAFETY: the caller guarantees the readable bytes.
    let (handler, arguments) = unsafe {
        (
            class_handler(module, module_len, check, handler),
            bytes(arguments, count),
        )
    };
    handler.notify(&dispatcher(), arguments.to_vec());
}

/// Calls a handler without `&self`, on the UI thread. As [`ask_module`], but null means that Rust
/// is already running.
///
/// # Safety
///
/// As [`notify_class`], and `answered` can be written.
pub unsafe fn ask_class(
    module: *const u8,
    module_len: usize,
    check: u64,
    handler: u32,
    arguments: *const u8,
    count: usize,
    answered: *mut usize,
) -> *const u8 {
    // SAFETY: the caller guarantees the readable bytes.
    let (handler, arguments) = unsafe {
        (
            class_handler(module, module_len, check, handler),
            bytes(arguments, count),
        )
    };
    let answer = handler.ask(&shared_runtime(), arguments, |answer| {
        (answer.as_ptr(), answer.len())
    });
    let (data, length) = answer.unwrap_or((std::ptr::null(), 0));
    // SAFETY: the caller guarantees that it can be written.
    unsafe { *answered = length };
    data
}

/// Starts an `async` handler, from any thread.
///
/// # Safety
///
/// As [`notify_class`].
#[allow(clippy::too_many_arguments)]
pub unsafe fn request_class(
    module: *const u8,
    module_len: usize,
    check: u64,
    handler: u32,
    arguments: *const u8,
    count: usize,
    call: i64,
    reply: ModuleReplyCallback,
) {
    // SAFETY: the caller guarantees the readable bytes.
    let (handler, arguments) = unsafe {
        (
            class_handler(module, module_len, check, handler),
            bytes(arguments, count),
        )
    };
    let reply = move |answer: Option<&[u8]>| match answer {
        Some(answer) => reply(call, answer.as_ptr(), answer.len()),
        None => reply(call, std::ptr::null(), 0),
    };
    handler.request(&dispatcher(), call, arguments.to_vec(), Box::new(reply));
}

/// Drops the work of an `async` handler, from any thread.
pub fn cancel_class_request(call: i64) {
    cancel_request(&dispatcher(), call);
}

/// Calls a handler with an answer for a View written in C++, on the UI thread. Calls `result` with
/// the answer, unless the object is gone.
///
/// # Safety
///
/// `handler` holds `handler_len` bytes of UTF-8 and `arguments` a well-formed value. `surface` is
/// null or as in [`ask_module_with_surface`].
pub unsafe fn ask_module_named(
    object: i64,
    handler: *const u8,
    handler_len: usize,
    arguments: *const WhiskerValueRaw,
    surface: *mut c_void,
    result: ModuleResultCallback,
    result_data: *mut c_void,
) {
    // SAFETY: the caller guarantees all three.
    let (handler, arguments, surface) = unsafe {
        (
            bytes(handler, handler_len),
            decode_value(arguments),
            NonNull::new(surface).map(|surface| native_surface::retain(surface)),
        )
    };
    let handler = std::str::from_utf8(handler).expect("the Host passes UTF-8");
    let answer =
        whisker_runtime::module_object::ask_named(object, handler, &arguments, surface.as_ref());
    if let Some(answer) = answer {
        result(result_data, &RawValueArena::default().encode(&answer));
    }
}

const EMPTY: MobileModuleArgument = MobileModuleArgument {
    kind: MODULE_ARGUMENT_OBJECT,
    integer: 0,
    text: WhiskerStringRef {
        ptr: std::ptr::null(),
        len: 0,
    },
};

fn encode(argument: &Argument<'_>) -> MobileModuleArgument {
    match argument {
        Argument::Object(id) => MobileModuleArgument {
            integer: id.number(),
            ..EMPTY
        },
        // The glue reads these the way it reads an object's id.
        Argument::Case(position) => MobileModuleArgument {
            integer: i64::from(*position),
            ..EMPTY
        },
        Argument::Integer(number) | Argument::Call(number) => MobileModuleArgument {
            integer: *number,
            ..EMPTY
        },
        Argument::Window => MobileModuleArgument {
            kind: MODULE_ARGUMENT_WINDOW,
            integer: whisker_runtime::window_host() as i64,
            ..EMPTY
        },
        Argument::Number(value) => MobileModuleArgument {
            kind: MODULE_ARGUMENT_NUMBER,
            integer: value.to_bits() as i64,
            ..EMPTY
        },
        Argument::Bool(value) => MobileModuleArgument {
            kind: MODULE_ARGUMENT_BOOL,
            integer: i64::from(*value),
            ..EMPTY
        },
        Argument::Text(value) => MobileModuleArgument {
            kind: MODULE_ARGUMENT_TEXT,
            text: WhiskerStringRef {
                ptr: value.as_ptr().cast(),
                len: value.len(),
            },
            ..EMPTY
        },
        Argument::Bytes(value) | Argument::Borrowed(value) => MobileModuleArgument {
            kind: match argument {
                Argument::Bytes(_) => MODULE_ARGUMENT_BYTES,
                _ => MODULE_ARGUMENT_BORROWED,
            },
            text: WhiskerStringRef {
                ptr: value.as_ptr().cast(),
                len: value.len(),
            },
            ..EMPTY
        },
    }
}

#[derive(Default)]
struct Received {
    kind: Option<u32>,
    units8: Vec<u8>,
    units16: Vec<u16>,
}

impl Received {
    fn decode(self, failed: bool, integer: i64) -> Result<Answer, Thrown> {
        if failed {
            return Err(decode_error(&self.units8));
        }
        let mut answer = Answer {
            integer,
            number: f64::from_bits(integer as u64),
            ..Answer::default()
        };
        match self.kind {
            Some(MODULE_ANSWER_BYTES) => answer.bytes = self.units8,
            Some(MODULE_ANSWER_UTF8) => {
                answer.text = Some(String::from_utf8_lossy(&self.units8).into_owned());
            }
            Some(MODULE_ANSWER_UTF16) => {
                answer.text = Some(String::from_utf16_lossy(&self.units16));
            }
            _ => {}
        }
        Ok(answer)
    }
}

extern "C" fn reserve(data: *mut c_void, kind: u32, count: usize) -> *mut c_void {
    // SAFETY: `data` is the `Received` that `call` keeps on its stack until the glue returns.
    let received = unsafe { &mut *data.cast::<Received>() };
    received.kind = Some(kind);
    if kind == MODULE_ANSWER_UTF16 {
        received.units16 = vec![0; count];
        received.units16.as_mut_ptr().cast()
    } else {
        received.units8 = vec![0; count];
        received.units8.as_mut_ptr().cast()
    }
}

fn decode_error(bytes: &[u8]) -> Thrown {
    let host = |message: &[u8]| ModuleError::Host {
        message: String::from_utf8_lossy(message).into_owned(),
    };
    let error = match bytes.split_first() {
        Some((0, _)) => ModuleError::Unavailable,
        Some((1, _)) => ModuleError::Detached,
        Some((3, typed)) => return Thrown::unpack(typed),
        Some((_, message)) => host(message),
        None => host(b"the Host reported an error without a description"),
    };
    error.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    extern "C" fn echo(
        _: *mut c_void,
        method: u32,
        arguments: *const MobileModuleArgument,
        count: usize,
        answer: *mut MobileModuleAnswer,
    ) {
        // SAFETY: `Glue::call` passes `count` live arguments and one live answer.
        let (arguments, answer) =
            unsafe { (std::slice::from_raw_parts(arguments, count), &mut *answer) };
        let text = arguments[1].text;
        // SAFETY: the text is borrowed for this call.
        let text = unsafe { std::slice::from_raw_parts(text.ptr.cast::<u8>(), text.len) };
        answer.integer = arguments[0].integer;
        match method {
            2 => {
                let units: Vec<u16> = std::str::from_utf8(text).unwrap().encode_utf16().collect();
                let into = (answer.reserve)(answer.data, MODULE_ANSWER_UTF16, units.len());
                // SAFETY: `reserve` returned room for this many units.
                unsafe { into.cast::<u16>().copy_from(units.as_ptr(), units.len()) };
            }
            3 => {}
            _ => {
                answer.failed = true;
                let into = (answer.reserve)(answer.data, MODULE_ANSWER_BYTES, text.len() + 1);
                // SAFETY: `reserve` returned room for the case and the text.
                unsafe {
                    *into.cast::<u8>() = 2;
                    into.cast::<u8>()
                        .add(1)
                        .copy_from(text.as_ptr(), text.len());
                }
            }
        }
    }

    const GLUE: Glue = Glue {
        data: std::ptr::null_mut(),
        check: 0,
        call: echo,
    };

    #[test]
    fn texts_and_errors_survive_the_c_types() {
        let arguments = [Argument::Bool(true), Argument::Text("a\0é🎵")];
        let answer = GLUE.call(2, &arguments).unwrap();
        assert_eq!(answer.integer, 1);
        assert_eq!(answer.text.as_deref(), Some("a\0é🎵"));
        assert_eq!(GLUE.call(3, &arguments).unwrap().text, None);
        assert_eq!(
            GLUE.call(4, &arguments).unwrap_err(),
            Thrown::Module(ModuleError::Host {
                message: "a\0é🎵".into()
            })
        );
    }

    #[test]
    fn a_typed_error_comes_with_its_check_value_and_description() {
        let bytes = [
            &[3][..],
            &2_u32.to_le_bytes(),
            b"no",
            &7_u64.to_le_bytes(),
            &[1],
        ]
        .concat();
        assert_eq!(
            decode_error(&bytes),
            Thrown::Typed {
                check: 7,
                message: "no".into(),
                value: vec![1],
            }
        );
    }
}
