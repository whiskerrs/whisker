//! `whisker-secure-store` — hardware-backed secure key-value store.
//!
//! [`save`], [`load`] and [`remove`] work like the functions of
//! [`whisker-local-store`](https://docs.rs/whisker-local-store), but the
//! value never touches plaintext storage.
//!
//! Backed by the platform's **secure credential storage**:
//!   - **iOS**: Keychain (`kSecClassGenericPassword`), accessibility
//!     `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly` — readable
//!     after first unlock, not iCloud-synced, not migrated to a new
//!     device / unencrypted backup.
//!   - **Android**: AES-256-GCM via **Google Tink**, with the Tink
//!     keyset wrapped (envelope-encrypted) by an Android-Keystore master
//!     key — hardware-backed where the device has a secure element.
//!     Ciphertext is stored in an app-private `SharedPreferences`.
//!     (Tink is Google's recommended replacement for the now-deprecated
//!     `EncryptedSharedPreferences`.)
//!
//! Web and Desktop are not advertised as supported. Web storage cannot offer
//! an OS-protected secret boundary against script running in the same origin.
//! Desktop support requires explicit Keychain, Windows Credential Manager,
//! and Linux Secret Service implementations; silently falling back to a JSON
//! file would violate this crate's security contract.
//!
//! ## When to use this vs `whisker-local-store`
//!
//! Use **`whisker-secure-store`** for secrets: OAuth access / refresh
//! tokens, DPoP / signing private keys, API keys, anything an attacker
//! with filesystem access (rooted / jailbroken device, or an
//! unencrypted backup) must not read. Use **`whisker-local-store`**
//! (plaintext UserDefaults / SharedPreferences) for everything else —
//! UI preferences, cached non-secret profile fields, feature flags.
//!
//! Keep values small (secrets, not blobs). Both backends are credential
//! stores, not databases.
//!
//! ## Errors
//!
//! Unlike `whisker-local-store` (whose backends never fail), a secure
//! store genuinely can: a Keychain `OSStatus`, a Keystore exception, or
//! a Tink decrypt failure (e.g. the keyset was invalidated by a factory
//! reset / credential change) all surface as [`ModuleError::Host`]. Treat a
//! `load` error the same as a miss that requires re-authentication rather
//! than a fatal condition. Platforms without an implementation return
//! [`ModuleError::Unavailable`].
//!
//! ## Usage
//!
//! Call the functions on the UI thread. They panic on any other thread.
//!
//! ```ignore
//! whisker_secure_store::save("session", &session_json)?;
//! let restored = whisker_secure_store::load("session")?; // Option<String>
//! whisker_secure_store::remove("session")?;
//! ```

use whisker::ModuleError;

#[whisker::module]
struct SecureStore {}

#[whisker::methods(SecureStore)]
trait SecureStoreSpec {
    fn new() -> Result<Self, ModuleError>;
    fn save(&self, key: &str, value: &str) -> Result<(), ModuleError>;
    fn load(&self, key: &str) -> Result<Option<String>, ModuleError>;
    fn remove(&self, key: &str) -> Result<(), ModuleError>;
}

whisker::runtime_local! {
    static STORE: Result<SecureStore, ModuleError> = SecureStore::new();
}

fn store() -> Result<SecureStore, ModuleError> {
    STORE.with(Clone::clone)
}

/// Encrypts `value` and keeps it under `key` across app launches,
/// replacing an earlier value.
pub fn save(key: &str, value: &str) -> Result<(), ModuleError> {
    store()?.save(key, value)
}

/// Reads the value under `key`. `None` when there is none.
///
/// Treat a value that cannot be decrypted, for example because the keyset was
/// invalidated, like a missing one and authenticate again.
pub fn load(key: &str) -> Result<Option<String>, ModuleError> {
    store()?.load(key)
}

/// Deletes the value under `key`. Does nothing when there is none.
pub fn remove(key: &str) -> Result<(), ModuleError> {
    store()?.remove(key)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::HashMap;

    use whisker::ModuleContext;
    use whisker::runtime::reactive::Owner;

    use super::*;

    #[derive(Default)]
    struct FakeStore {
        values: RefCell<HashMap<String, String>>,
    }

    impl SecureStoreSpec for FakeStore {
        fn new(_: ModuleContext<SecureStore>) -> Result<Self, ModuleError> {
            Ok(Self::default())
        }

        fn save(&self, key: &str, value: &str) -> Result<(), ModuleError> {
            self.values.borrow_mut().insert(key.into(), value.into());
            Ok(())
        }

        fn load(&self, key: &str) -> Result<Option<String>, ModuleError> {
            Ok(self.values.borrow().get(key).cloned())
        }

        fn remove(&self, key: &str) -> Result<(), ModuleError> {
            self.values.borrow_mut().remove(key);
            Ok(())
        }
    }

    #[whisker::test]
    async fn keeps_values_in_one_store() {
        let hosts = whisker::test::set_host::<SecureStore, FakeStore>();
        save("session", "secret").unwrap();
        assert_eq!(load("session").unwrap().as_deref(), Some("secret"));
        remove("session").unwrap();
        assert_eq!(load("session").unwrap(), None);
        assert_eq!(hosts.alive().len(), 1);
    }

    #[whisker::test]
    async fn outlives_the_component_that_used_it_first() {
        let hosts = whisker::test::set_host::<SecureStore, FakeStore>();
        let screen = Owner::new(None);
        screen.with(|| save("session", "secret")).unwrap();
        screen.dispose();
        whisker::test::settled().await;
        assert_eq!(load("session").unwrap().as_deref(), Some("secret"));
        assert_eq!(hosts.alive().len(), 1);
    }

    #[whisker::test]
    async fn is_unavailable_without_an_implementation() {
        assert_eq!(load("session"), Err(ModuleError::Unavailable));
    }
}
