//! The run loop, in its common modes, so that bodies go on while the user scrolls or a dialog is open.

use std::ffi::c_void;
use std::ptr;

use super::{Notify, run_next};

#[repr(C)]
struct SourceContext {
    version: isize,
    info: *mut c_void,
    retain: Option<extern "C" fn(*const c_void) -> *const c_void>,
    release: Option<extern "C" fn(*const c_void)>,
    describe: Option<extern "C" fn(*const c_void) -> *const c_void>,
    equal: Option<extern "C" fn(*const c_void, *const c_void) -> u8>,
    hash: Option<extern "C" fn(*const c_void) -> usize>,
    schedule: Option<extern "C" fn(*mut c_void, *mut c_void, *const c_void)>,
    cancel: Option<extern "C" fn(*mut c_void, *mut c_void, *const c_void)>,
    perform: extern "C" fn(*mut c_void),
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFRunLoopCommonModes: *const c_void;
    fn CFRetain(object: *const c_void) -> *const c_void;
    fn CFRunLoopGetCurrent() -> *mut c_void;
    fn CFRunLoopSourceCreate(
        allocator: *const c_void,
        order: isize,
        context: *mut SourceContext,
    ) -> *mut c_void;
    fn CFRunLoopAddSource(run_loop: *mut c_void, source: *mut c_void, mode: *const c_void);
    fn CFRunLoopSourceSignal(source: *mut c_void);
    fn CFRunLoopWakeUp(run_loop: *mut c_void);
}

/// Both objects are kept for the process, because a waker can outlive every body.
struct Source {
    run_loop: *mut c_void,
    source: *mut c_void,
}

// SAFETY: signalling a source and waking a run loop are documented as safe from any thread.
unsafe impl Send for Source {}
// SAFETY: as above.
unsafe impl Sync for Source {}

impl Source {
    fn signal(&self) {
        // SAFETY: neither object is ever released.
        unsafe {
            CFRunLoopSourceSignal(self.source);
            CFRunLoopWakeUp(self.run_loop);
        }
    }
}

pub(super) fn connect() -> Notify {
    extern "C" fn perform(_: *mut c_void) {
        run_next();
    }
    let mut context = SourceContext {
        version: 0,
        info: ptr::null_mut(),
        retain: None,
        release: None,
        describe: None,
        equal: None,
        hash: None,
        schedule: None,
        cancel: None,
        perform,
    };
    // SAFETY: the source copies the context, and the run loop is the calling thread's own.
    let source = unsafe {
        let run_loop = CFRunLoopGetCurrent();
        CFRetain(run_loop);
        let source = CFRunLoopSourceCreate(ptr::null(), 0, &mut context);
        CFRunLoopAddSource(run_loop, source, kCFRunLoopCommonModes);
        Source { run_loop, source }
    };
    Box::new(move || source.signal())
}
