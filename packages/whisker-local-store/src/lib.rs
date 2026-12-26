//! Strings that stay on the device across app launches, by key.
//!
//! ```ignore
//! whisker_local_store::save("theme", "dark")?;
//! let theme = whisker_local_store::load("theme")?; // Option<String>
//! whisker_local_store::remove("theme")?;
//! ```
//!
//! Call the functions on the UI thread. They panic on any other thread.
//!
//! - **iOS and macOS**: `UserDefaults.standard`
//! - **Android**: private `SharedPreferences`
//! - **Web**: `localStorage`, one per origin
//! - **Linux and Windows**: a JSON file in the user's data directory, one per
//!   executable name
//!
//! It is for preferences and small state. Use a file or a database for values
//! larger than about 1 MB, and
//! [`whisker-secure-store`](https://docs.rs/whisker-secure-store) for secrets.

use whisker::ModuleError;

#[cfg(any(target_os = "linux", target_os = "windows", test))]
mod desktop;

#[whisker::module]
struct LocalStore {}

#[whisker::methods(LocalStore)]
trait LocalStoreSpec {
    fn new() -> Result<Self, ModuleError>;
    fn save(&self, key: &str, value: &str) -> Result<(), ModuleError>;
    fn load(&self, key: &str) -> Result<Option<String>, ModuleError>;
    fn remove(&self, key: &str) -> Result<(), ModuleError>;
}

whisker::runtime_local! {
    static STORE: Result<LocalStore, ModuleError> = LocalStore::new();
}

fn store() -> Result<LocalStore, ModuleError> {
    STORE.with(Clone::clone)
}

/// Keeps `value` under `key` across app launches, replacing an earlier value.
pub fn save(key: &str, value: &str) -> Result<(), ModuleError> {
    store()?.save(key, value)
}

/// Reads the value under `key`. `None` when there is none.
pub fn load(key: &str) -> Result<Option<String>, ModuleError> {
    store()?.load(key)
}

/// Deletes the value under `key`. Does nothing when there is none.
pub fn remove(key: &str) -> Result<(), ModuleError> {
    store()?.remove(key)
}
