//! The UI thread's looper, reached through a file descriptor it watches.

use std::ffi::{c_int, c_uint, c_void};
use std::ptr;

use super::{Notify, run_next};

#[link(name = "android")]
unsafe extern "C" {
    fn ALooper_forThread() -> *mut c_void;
    fn ALooper_addFd(
        looper: *mut c_void,
        fd: c_int,
        ident: c_int,
        events: c_int,
        callback: extern "C" fn(c_int, c_int, *mut c_void) -> c_int,
        data: *mut c_void,
    ) -> c_int;
}

unsafe extern "C" {
    fn eventfd(initial: c_uint, flags: c_int) -> c_int;
    fn read(fd: c_int, buffer: *mut c_void, count: usize) -> isize;
    fn write(fd: c_int, buffer: *const c_void, count: usize) -> isize;
}

const ALOOPER_POLL_CALLBACK: c_int = -2;
const ALOOPER_EVENT_INPUT: c_int = 1;
const EFD_CLOEXEC: c_int = 0o2_000_000;
const EFD_NONBLOCK: c_int = 0o4_000;
const KEEP_WATCHING: c_int = 1;

pub(super) fn connect() -> Notify {
    extern "C" fn ready(fd: c_int, _: c_int, _: *mut c_void) -> c_int {
        let mut count = 0u64;
        // SAFETY: an eventfd reads into eight bytes. The descriptor is never closed.
        unsafe { read(fd, (&raw mut count).cast(), size_of::<u64>()) };
        run_next();
        KEEP_WATCHING
    }
    // SAFETY: the looper belongs to the calling thread, and the descriptor stays open for the process.
    let fd = unsafe {
        let looper = ALooper_forThread();
        assert!(!looper.is_null(), "the UI thread has a looper");
        let fd = eventfd(0, EFD_CLOEXEC | EFD_NONBLOCK);
        let added = ALooper_addFd(
            looper,
            fd,
            ALOOPER_POLL_CALLBACK,
            ALOOPER_EVENT_INPUT,
            ready,
            ptr::null_mut(),
        );
        assert_eq!(added, 1, "the looper watches the descriptor");
        fd
    };
    Box::new(move || {
        let one = 1u64;
        // SAFETY: an eventfd writes from eight bytes. The descriptor is never closed.
        unsafe { write(fd, (&raw const one).cast(), size_of::<u64>()) };
    })
}
