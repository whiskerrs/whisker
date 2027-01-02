//! Firebase Crashlytics for Whisker on Android and iOS (default app).
//!
//! ```ignore
//! use whisker_firebase::crashlytics::Crashlytics;
//!
//! let crashlytics = Crashlytics::instance()?;
//! crashlytics.record_panics(); // report Rust panics as crashes with their message
//! crashlytics.set_user_id("user-42")?;
//! crashlytics.set_custom_key("plan", "pro")?;
//! crashlytics.log("opened settings")?;
//! if let Err(error) = sync_inbox().await {
//!     crashlytics.record_error(&error)?; // non-fatal, with the Rust backtrace
//! }
//! ```
//!
//! Native crashes, including the abort that follows a Rust panic, are reported by the
//! SDKs on the next launch. Adding this crate installs the Crashlytics Gradle plugin and
//! NDK library on Android, and a Release-only dSYM upload phase on iOS.
mod backtrace;
mod plugin;

pub use backtrace::StackFrame;
pub use plugin::{WhiskerFirebaseCrashlytics, WhiskerFirebaseCrashlyticsConfig};
pub use whisker_firebase_core::{FirebaseError, Result};

use std::cell::Cell;
use std::sync::Once;
use whisker::ModuleError;
use whisker_firebase_core::__private::describe;
use whisker_firebase_core::FirebaseApp;

const SERVICE: &str = "crashlytics";

#[whisker::module]
struct CrashlyticsClient {}

#[whisker::methods(CrashlyticsClient)]
trait CrashlyticsClientSpec {
    fn new() -> Result<Self, NativeError>;
    fn log(&self, message: &str) -> Result<(), NativeError>;
    fn set_user_id(&self, id: &str) -> Result<(), NativeError>;
    fn set_custom_key(&self, key: &str, value: CustomValue) -> Result<(), NativeError>;
    fn record_error(&self, report: Report) -> Result<(), NativeError>;
    /// Ends the process.
    fn record_panic(&self, report: Report) -> Result<(), NativeError>;
    fn is_collection_enabled(&self) -> Result<bool, NativeError>;
    fn set_collection_enabled(&self, enabled: bool) -> Result<(), NativeError>;
    async fn check_for_unsent_reports(&self) -> Result<bool, NativeError>;
    fn send_unsent_reports(&self) -> Result<(), NativeError>;
    fn delete_unsent_reports(&self) -> Result<(), NativeError>;
    fn did_crash_on_previous_execution(&self) -> Result<bool, NativeError>;
    fn crash(&self) -> Result<(), NativeError>;
}

/// An [`ErrorReport`] for the Host.
#[whisker::data]
#[derive(Clone, Debug, PartialEq)]
struct Report {
    name: String,
    reason: String,
    frames: Vec<ReportFrame>,
}

#[whisker::data]
#[derive(Clone, Debug, PartialEq)]
struct ReportFrame {
    symbol: String,
    file: Option<String>,
    line: Option<i64>,
}

/// An error of the Host. Its code belongs to [`FirebaseError`].
#[whisker::data]
#[derive(Clone, Debug)]
struct NativeError {
    code: String,
    message: String,
}

impl From<ModuleError> for NativeError {
    fn from(error: ModuleError) -> Self {
        let (code, message) = describe(error);
        Self { code, message }
    }
}

impl From<NativeError> for FirebaseError {
    fn from(error: NativeError) -> Self {
        Self::new(SERVICE, error.code, error.message)
    }
}

whisker::runtime_local! {
    static CLIENT: Result<CrashlyticsClient, NativeError> = CrashlyticsClient::new();
}

thread_local! {
    /// The object in `CLIENT` for the panic hook, in which nothing may panic.
    static PANIC_CLIENT: Cell<Option<CrashlyticsClient>> = const { Cell::new(None) };
}

/// `Crashlytics` can be sent to another thread, where nothing can reach the Host.
fn client() -> Result<CrashlyticsClient, NativeError> {
    if whisker::runtime_dispatcher().is_none() {
        return Err(ModuleError::Unavailable.into());
    }
    CLIENT.with(Clone::clone)
}

/// Firebase Crashlytics for the default app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Crashlytics {
    _private: (),
}

impl Crashlytics {
    /// Initialize the default Firebase app if needed and return its Crashlytics instance.
    pub fn instance() -> Result<Self> {
        FirebaseApp::initialize()?;
        PANIC_CLIENT.set(Some(client()?));
        Ok(Self { _private: () })
    }

    /// Add a breadcrumb included with the next crash or non-fatal report.
    pub fn log(&self, message: &str) -> Result<()> {
        Ok(client()?.log(message)?)
    }

    pub fn set_user_id(&self, id: &str) -> Result<()> {
        Ok(client()?.set_user_id(id)?)
    }

    /// Attach a key/value to later reports (up to 64 keys).
    pub fn set_custom_key(&self, key: &str, value: impl Into<CustomValue>) -> Result<()> {
        Ok(client()?.set_custom_key(key, value.into())?)
    }

    /// Report a non-fatal error with its `source()` chain and the current Rust backtrace.
    pub fn record_error<E: std::error::Error + ?Sized>(&self, error: &E) -> Result<()> {
        let mut reason = error.to_string();
        let mut source = error.source();
        while let Some(cause) = source {
            reason.push_str(&format!("\nCaused by: {cause}"));
            source = cause.source();
        }
        self.record_report(&ErrorReport {
            name: short_type_name::<E>().into(),
            reason,
            frames: backtrace::capture(),
        })
    }

    /// Report a non-fatal error with explicit contents.
    pub fn record_report(&self, report: &ErrorReport) -> Result<()> {
        Ok(client()?.record_error(report.to_native())?)
    }

    /// Report each Rust panic as the app's crash, named `RustPanic` with the panic message,
    /// location, and backtrace, instead of an anonymous abort. Idempotent. The report is
    /// written synchronously through the SDK's crash handler, which then ends the process;
    /// a panic raised while a native call is already in progress may only produce the abort.
    /// A panic an `ErrorBoundary` catches is reported as a non-fatal error instead.
    pub fn record_panics(&self) {
        static INSTALL: Once = Once::new();
        INSTALL.call_once(|| {
            let previous = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                record_panic(info);
                previous(info);
            }));
        });
    }

    /// Whether reports are sent automatically. Persisted across launches.
    pub fn is_collection_enabled(&self) -> Result<bool> {
        Ok(client()?.is_collection_enabled()?)
    }

    /// Persisted across launches. When disabled, crash reports stay on the device until
    /// [`send_unsent_reports`](Self::send_unsent_reports) or collection is re-enabled.
    pub fn set_collection_enabled(&self, enabled: bool) -> Result<()> {
        Ok(client()?.set_collection_enabled(enabled)?)
    }

    /// Whether reports from earlier crashes are waiting to be sent (collection disabled).
    pub async fn check_for_unsent_reports(&self) -> Result<bool> {
        Ok(client()?.check_for_unsent_reports().await?)
    }

    pub fn send_unsent_reports(&self) -> Result<()> {
        Ok(client()?.send_unsent_reports()?)
    }

    pub fn delete_unsent_reports(&self) -> Result<()> {
        Ok(client()?.delete_unsent_reports()?)
    }

    /// Whether the previous run of the app ended in a crash.
    pub fn did_crash_on_previous_execution(&self) -> Result<bool> {
        Ok(client()?.did_crash_on_previous_execution()?)
    }

    /// Crash the app from native code to test the setup. The report arrives on the next launch;
    /// on iOS, run without the debugger attached.
    pub fn crash(&self) -> ! {
        let _ = client().and_then(|client| client.crash());
        std::process::abort()
    }
}

/// A custom key value.
#[whisker::data]
#[derive(Debug, Clone, PartialEq)]
pub enum CustomValue {
    String(String),
    Integer(i64),
    Double(f64),
    Bool(bool),
}

macro_rules! custom_from {
    ($variant:ident: $($ty:ty),*) => {$(
        impl From<$ty> for CustomValue {
            fn from(value: $ty) -> Self {
                CustomValue::$variant(value.into())
            }
        }
    )*};
}
custom_from!(String: String, &str, &String);
custom_from!(Integer: i8, i16, i32, i64, u8, u16, u32);
custom_from!(Double: f32, f64);
custom_from!(Bool: bool);

/// The contents of a non-fatal report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorReport {
    /// Groups reports in the console, like an exception class name.
    pub name: String,
    pub reason: String,
    /// Innermost frame first.
    pub frames: Vec<StackFrame>,
}

impl ErrorReport {
    fn to_native(&self) -> Report {
        let frames = self.frames.iter().cloned();
        Report {
            name: self.name.clone(),
            reason: self.reason.clone(),
            frames: frames
                .map(|frame| ReportFrame {
                    symbol: frame.symbol,
                    file: frame.file,
                    line: frame.line.map(i64::from),
                })
                .collect(),
        }
    }
}

fn short_type_name<T: ?Sized>() -> &'static str {
    let name = std::any::type_name::<T>();
    let base = name.split('<').next().unwrap_or(name);
    base.rsplit("::").next().unwrap_or(base)
}

thread_local! {
    static IN_PANIC_HOOK: Cell<bool> = const { Cell::new(false) };
}

fn record_panic(info: &std::panic::PanicHookInfo<'_>) {
    let Ok(Some(client)) = PANIC_CLIENT.try_with(Cell::get) else {
        return;
    };
    // A panic inside the recording call itself must not recurse.
    if IN_PANIC_HOOK.with(|flag| flag.replace(true)) {
        return;
    }
    let message = info
        .payload()
        .downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| info.payload().downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "Box<dyn Any>".into());
    let location = info
        .location()
        .map(|l| format!(" at {}:{}:{}", l.file(), l.line(), l.column()))
        .unwrap_or_default();
    let report = ErrorReport {
        name: "RustPanic".into(),
        reason: format!("{message}{location}"),
        frames: backtrace::capture(),
    };
    let report = report.to_native();
    let _ = if whisker::error::panic_will_be_caught(info.payload()) {
        client.record_error(report)
    } else {
        client.record_panic(report)
    };
    IN_PANIC_HOOK.with(|flag| flag.set(false));
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use whisker::ModuleContext;

    use super::*;

    thread_local!(static RECORDED: RefCell<Vec<(&'static str, Report)>> = const { RefCell::new(Vec::new()) });

    struct FakeCrashlytics;

    fn recorded(method: &'static str, report: Report) -> Result<(), NativeError> {
        RECORDED.with_borrow_mut(|reports| reports.push((method, report)));
        Ok(())
    }

    impl CrashlyticsClientSpec for FakeCrashlytics {
        fn new(_: ModuleContext<CrashlyticsClient>) -> Result<Self, NativeError> {
            Ok(Self)
        }
        fn log(&self, _: &str) -> Result<(), NativeError> {
            Ok(())
        }
        fn set_user_id(&self, _: &str) -> Result<(), NativeError> {
            Ok(())
        }
        fn set_custom_key(&self, _: &str, _: CustomValue) -> Result<(), NativeError> {
            Ok(())
        }
        fn record_error(&self, report: Report) -> Result<(), NativeError> {
            recorded("error", report)
        }
        fn record_panic(&self, report: Report) -> Result<(), NativeError> {
            recorded("panic", report)
        }
        fn is_collection_enabled(&self) -> Result<bool, NativeError> {
            Ok(true)
        }
        fn set_collection_enabled(&self, _: bool) -> Result<(), NativeError> {
            Ok(())
        }
        async fn check_for_unsent_reports(&self) -> Result<bool, NativeError> {
            Ok(false)
        }
        fn send_unsent_reports(&self) -> Result<(), NativeError> {
            Ok(())
        }
        fn delete_unsent_reports(&self) -> Result<(), NativeError> {
            Ok(())
        }
        fn did_crash_on_previous_execution(&self) -> Result<bool, NativeError> {
            Ok(false)
        }
        fn crash(&self) -> Result<(), NativeError> {
            Ok(())
        }
    }

    #[whisker::test]
    async fn panics_reach_the_host_from_the_ui_thread_only() {
        whisker::test::set_host::<CrashlyticsClient, FakeCrashlytics>();
        PANIC_CLIENT.set(Some(client().unwrap()));
        let crashlytics = Crashlytics { _private: () };
        crashlytics.record_panics();

        assert!(std::panic::catch_unwind(|| panic!("on the UI thread")).is_err());
        let reports = RECORDED.take();
        assert_eq!((reports.len(), reports[0].0), (1, "panic"));
        assert!(reports[0].1.reason.starts_with("on the UI thread at "));

        let elsewhere = std::thread::spawn(move || {
            assert_eq!(crashlytics.log("lost").unwrap_err().service, "crashlytics");
            panic!("on another thread")
        });
        assert!(elsewhere.join().is_err());
        assert!(RECORDED.take().is_empty());
    }

    #[derive(Debug)]
    struct Outer(std::io::Error);
    impl std::fmt::Display for Outer {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("sync failed")
        }
    }
    impl std::error::Error for Outer {
        fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
            Some(&self.0)
        }
    }

    #[test]
    fn reports_name_the_error_type_and_encode_frames() {
        assert_eq!(short_type_name::<Outer>(), "Outer");
        assert_eq!(short_type_name::<Vec<String>>(), "Vec");
        let report = ErrorReport {
            name: "Outer".into(),
            reason: "sync failed".into(),
            frames: vec![StackFrame {
                symbol: "app::sync".into(),
                file: Some("src/sync.rs".into()),
                line: Some(12),
            }],
        };
        let native = report.to_native();
        assert_eq!(
            (native.name.as_str(), native.frames[0].line),
            ("Outer", Some(12))
        );
    }
}
