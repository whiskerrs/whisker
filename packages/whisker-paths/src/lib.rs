//! `whisker-paths` — resolve the OS's per-app directories.
//!
//! Whisker apps run their Rust on-device, so [`std::fs`] already does
//! every file operation (read, write, `create_dir_all`, `copy`,
//! `rename`, `read_dir`, …) directly. The one thing `std` *can't* do is
//! find the platform's per-app directories, whose absolute paths the OS
//! only hands out at runtime — there is no portable "app cache dir" in
//! `std`. This crate supplies those paths; you use ordinary `std::fs`
//! against them. It also exposes the one other genuinely-native
//! filesystem operation `std` can't do — [`set_excluded_from_backup`]
//! (iOS `NSURLIsExcludedFromBackupKey`).
//!
//! ```ignore
//! let dir = whisker_paths::cache_dir().join("thumbnails");
//! std::fs::create_dir_all(&dir)?;
//! std::fs::write(dir.join("cover.jpg"), &bytes)?;
//! ```
//!
//! ## The four directories
//!
//! | fn | lifetime | iOS | Android |
//! |----|----------|-----|---------|
//! | [`cache_dir`]    | evictable under storage pressure | `NSCachesDirectory` | `Context.getCacheDir()` |
//! | [`document_dir`] | persistent, user data, backed up  | `NSDocumentDirectory` | `Context.getFilesDir()` |
//! | [`support_dir`]  | persistent, non-user, backed up   | `NSApplicationSupportDirectory` | `filesDir/support` |
//! | [`temp_dir`]     | cleared aggressively by the OS    | `NSTemporaryDirectory()` | `cacheDir/tmp` |
//!
//! Web and Desktop are intentionally not declared as supported yet. Web has
//! no `std::fs` filesystem matching this API, while a correct Desktop result
//! needs the generated application's identity rather than a package-global
//! directory. The existing temporary-directory fallback remains available for
//! defensive compatibility, but it is not advertised as persistent storage.
//!
//! Pick [`cache_dir`] for regenerable data (downloaded thumbnails,
//! HTTP response caches), [`document_dir`] for data the user would be
//! upset to lose, [`support_dir`] for app-managed persistent state that
//! isn't user content, and [`temp_dir`] for short-lived scratch.
//!
//! The returned directory is guaranteed to be a valid path but **may
//! not exist yet** — create it with [`std::fs::create_dir_all`] before
//! writing. All four are resolved together on the first call and never
//! change afterwards.
//!
//! **Make the first call on the UI thread**, for example in the function
//! marked with `#[whisker::main]`. It panics on any other thread. Later calls
//! work everywhere.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use whisker::ModuleError;

#[whisker::data]
#[derive(Clone, Debug, PartialEq)]
struct Directories {
    cache: String,
    document: String,
    support: String,
    temp: String,
}

#[whisker::module]
struct Paths {}

#[whisker::methods(Paths)]
trait PathsSpec {
    fn new() -> Result<Self, ModuleError>;
    fn directories(&self) -> Result<Directories, ModuleError>;
    fn set_excluded_from_backup(&self, path: &str, excluded: bool) -> Result<(), ModuleError>;
}

whisker::runtime_local! {
    static PATHS: Result<Paths, ModuleError> = Paths::new();
}

fn paths() -> Result<Paths, ModuleError> {
    PATHS.with(Clone::clone)
}

fn directories() -> &'static Directories {
    static DIRECTORIES: OnceLock<Directories> = OnceLock::new();
    DIRECTORIES.get_or_init(|| {
        paths()
            .and_then(|paths| paths.directories())
            .unwrap_or_else(|error| {
                eprintln!("whisker-paths: {error}; using a folder in std::env::temp_dir()");
                temporary_directories()
            })
    })
}

fn temporary_directories() -> Directories {
    let base = std::env::temp_dir().join("whisker-paths-fallback");
    let path = |name| base.join(name).to_string_lossy().into_owned();
    Directories {
        cache: path("cache"),
        document: path("document"),
        support: path("support"),
        temp: path("temp"),
    }
}

/// App cache directory. May be evicted by the OS under storage
/// pressure, so store only regenerable data here.
///
/// iOS: `NSCachesDirectory`. Android: `Context.getCacheDir()`.
pub fn cache_dir() -> PathBuf {
    PathBuf::from(&directories().cache)
}

/// Persistent user-document directory, included in device backups. Use
/// for data the user would be upset to lose.
///
/// iOS: `NSDocumentDirectory`. Android: `Context.getFilesDir()`.
pub fn document_dir() -> PathBuf {
    PathBuf::from(&directories().document)
}

/// Persistent application-support directory (non-user data), included
/// in device backups. Use for app-managed state that isn't user
/// content.
///
/// iOS: `NSApplicationSupportDirectory`. Android: a `support`
/// subdirectory of `Context.getFilesDir()`.
pub fn support_dir() -> PathBuf {
    PathBuf::from(&directories().support)
}

/// Temporary directory, cleared aggressively by the OS. Use for
/// short-lived scratch files only.
///
/// iOS: `NSTemporaryDirectory()`. Android: a `tmp` subdirectory of
/// `Context.getCacheDir()`.
pub fn temp_dir() -> PathBuf {
    PathBuf::from(&directories().temp)
}

/// Exclude (or re-include) a file or directory from device backup.
///
/// On **iOS** this sets `NSURLIsExcludedFromBackupKey` — required for
/// re-downloadable content kept under [`document_dir`], since Apple
/// rejects apps that back up regenerable data to iCloud. The flag lives
/// on the inode, so calling this once on a directory covers all its
/// current and future children. On **Android** it is a no-op (backup
/// exclusion is configured at the manifest level, not per-file) and
/// returns `Ok(())`.
///
/// Best-effort: callers generally ignore the error (matching the
/// platform behaviour of a directory that simply isn't excluded).
///
/// Call it on the UI thread.
pub fn set_excluded_from_backup(path: &Path, excluded: bool) -> Result<(), ModuleError> {
    paths()?.set_excluded_from_backup(&path.to_string_lossy(), excluded)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use whisker::ModuleContext;
    use whisker::runtime::reactive::Owner;

    use super::*;

    #[derive(Default)]
    struct FakePaths {
        excluded: RefCell<Vec<(String, bool)>>,
    }

    impl PathsSpec for FakePaths {
        fn new(_: ModuleContext<Paths>) -> Result<Self, ModuleError> {
            Ok(Self::default())
        }

        fn directories(&self) -> Result<Directories, ModuleError> {
            Ok(Directories {
                cache: "/cache".into(),
                document: "/document".into(),
                support: "/support".into(),
                temp: "/temp".into(),
            })
        }

        fn set_excluded_from_backup(&self, path: &str, excluded: bool) -> Result<(), ModuleError> {
            self.excluded.borrow_mut().push((path.into(), excluded));
            Ok(())
        }
    }

    #[whisker::test]
    async fn resolves_once_and_answers_on_other_threads() {
        let hosts = whisker::test::set_host::<Paths, FakePaths>();
        assert_eq!(cache_dir(), Path::new("/cache"));
        let elsewhere = std::thread::spawn(|| (document_dir(), support_dir(), temp_dir()));
        assert_eq!(
            elsewhere.join().unwrap(),
            ("/document".into(), "/support".into(), "/temp".into())
        );

        set_excluded_from_backup(Path::new("/document/books"), true).unwrap();
        let alive = hosts.alive();
        assert_eq!(
            *alive[0].excluded.borrow(),
            [("/document/books".to_owned(), true)]
        );
    }

    #[whisker::test]
    async fn outlives_the_component_that_used_it_first() {
        let hosts = whisker::test::set_host::<Paths, FakePaths>();
        let exclude = || set_excluded_from_backup(Path::new("/document"), true);
        let screen = Owner::new(None);
        screen.with(exclude).unwrap();
        screen.dispose();
        whisker::test::settled().await;
        exclude().unwrap();
        assert_eq!(hosts.alive().len(), 1);
    }
}
