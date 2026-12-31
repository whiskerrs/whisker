//! Runs the app of a test in real windows, which a process can do once.

use std::cell::RefCell;
use std::ffi::c_void;
use std::io::Write;
use std::time::Duration;

use whisker::__driver_runtime::{run_next, use_event_loop};
use whisker_windows_host_conformance::{
    WhiskerWindowsAppOptions, whisker_windows_post, whisker_windows_run,
};

const WM_CLOSE: u32 = 0x0010;

#[link(name = "user32")]
unsafe extern "system" {
    fn FindWindowW(class: *const u16, title: *const u16) -> *mut c_void;
    fn GetAwarenessFromDpiAwarenessContext(context: *mut c_void) -> i32;
    fn GetClientRect(window: *mut c_void, rect: *mut [i32; 4]) -> i32;
    fn GetDpiForWindow(window: *mut c_void) -> u32;
    fn GetWindowDpiAwarenessContext(window: *mut c_void) -> *mut c_void;
    fn IsWindowVisible(window: *mut c_void) -> i32;
    fn PostMessageW(window: *mut c_void, message: u32, first: usize, second: isize) -> i32;
    #[allow(dead_code)]
    fn ShowWindow(window: *mut c_void, command: i32) -> i32;
}

thread_local!(static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) });

pub fn log(line: impl Into<String>) {
    LOG.with_borrow_mut(|log| log.push(line.into()));
}

/// Runs the `#[whisker::main]` of the test until it ends, and returns what it logged.
pub fn run(title: &str) -> Vec<String> {
    // SAFETY: posting is allowed from any thread.
    use_event_loop(|| Box::new(|| unsafe { whisker_windows_post(run_next) }));
    let options = WhiskerWindowsAppOptions {
        title: title.as_ptr(),
        title_len: title.len(),
        background_rgb: [255; 3],
    };
    // SAFETY: `options` and the title outlive the call.
    let result = unsafe { whisker_windows_run(&options) };
    assert!(result >= 0, "HRESULT {result:#010x}");
    LOG.take()
}

pub async fn until(done: impl Fn() -> bool) {
    for _ in 0..1000 {
        if done() {
            return;
        }
        whisker::time::sleep(Duration::from_millis(10)).await;
    }
    // Neither a panic nor captured output leaves the event loop.
    let log = LOG.take();
    let sizes = log.iter().filter_map(|line| {
        let title = line.strip_prefix("open ")?.rsplit_once(' ')?.0;
        Some((title.to_owned(), Shown::find(title)?.content_size()))
    });
    let sizes: Vec<_> = sizes.collect();
    let _ = writeln!(
        std::io::stderr(),
        "waited for 10 seconds after {log:#?}, windows: {sizes:?}"
    );
    std::process::exit(1);
}

pub async fn logged(line: &str) {
    until(|| LOG.with_borrow(|log| log.iter().any(|logged| logged == line))).await;
}

/// A window that is on the screen or minimized.
#[derive(Clone, Copy)]
pub struct Shown(*mut c_void);

#[allow(dead_code)]
impl Shown {
    pub fn find(title: &str) -> Option<Self> {
        let title: Vec<u16> = title.encode_utf16().chain([0]).collect();
        // SAFETY: the title ends with zero.
        let window = unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) };
        // SAFETY: a null window is not visible.
        (unsafe { IsWindowVisible(window) } != 0).then_some(Self(window))
    }

    /// In logical pixels.
    pub fn content_size(self) -> (i32, i32) {
        let mut rect = [0; 4];
        // SAFETY: `rect` has the layout of a `RECT`. A closed window leaves it empty.
        let dpi = unsafe {
            GetClientRect(self.0, &mut rect);
            GetDpiForWindow(self.0).max(1) as i32
        };
        (rect[2] * 96 / dpi, rect[3] * 96 / dpi)
    }

    /// Whether it draws at the scale of its display, instead of being stretched by Windows.
    pub fn follows_display_scale(self) -> bool {
        // SAFETY: a closed window has no context, which is not `DPI_AWARENESS_PER_MONITOR_AWARE`.
        unsafe { GetAwarenessFromDpiAwarenessContext(GetWindowDpiAwarenessContext(self.0)) == 2 }
    }

    /// What its close button does.
    pub fn close(self) {
        // SAFETY: a message to a closed window fails.
        unsafe { PostMessageW(self.0, WM_CLOSE, 0, 0) };
    }

    pub fn minimize(self) {
        // SAFETY: as above, `6` is `SW_MINIMIZE`.
        unsafe { ShowWindow(self.0, 6) };
    }

    pub fn restore(self) {
        // SAFETY: as above, `9` is `SW_RESTORE`.
        unsafe { ShowWindow(self.0, 9) };
    }
}
