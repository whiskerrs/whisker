//! Linux and Windows: one JSON file, held in memory and written on each change.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;

use whisker::{ModuleContext, ModuleError};

use super::LocalStoreSpec;

pub struct LocalStore(RefCell<File>);

impl LocalStoreSpec for LocalStore {
    fn new(_: ModuleContext<super::LocalStore>) -> Result<Self, ModuleError> {
        let file = default_path().and_then(File::open).map_err(failed)?;
        Ok(Self(RefCell::new(file)))
    }

    fn save(&self, key: &str, value: &str) -> Result<(), ModuleError> {
        self.change(|values| {
            values.insert(key.into(), value.into());
        })
    }

    fn load(&self, key: &str) -> Result<Option<String>, ModuleError> {
        Ok(self.0.borrow().values.get(key).cloned())
    }

    fn remove(&self, key: &str) -> Result<(), ModuleError> {
        self.change(|values| {
            values.remove(key);
        })
    }
}

impl LocalStore {
    /// Keeps the earlier values when the file cannot be written.
    fn change(
        &self,
        change: impl FnOnce(&mut BTreeMap<String, String>),
    ) -> Result<(), ModuleError> {
        let mut file = self.0.borrow_mut();
        let previous = file.values.clone();
        change(&mut file.values);
        file.persist().map_err(|error| {
            file.values = previous;
            failed(error)
        })
    }
}

fn failed(message: String) -> ModuleError {
    ModuleError::Host { message }
}

struct File {
    path: PathBuf,
    values: BTreeMap<String, String>,
}

impl File {
    fn open(path: PathBuf) -> Result<Self, String> {
        if let Ok(metadata) = std::fs::symlink_metadata(&path) {
            if metadata.file_type().is_symlink() {
                return Err(format!(
                    "local store cannot be a symbolic link: {}",
                    path.display()
                ));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
                    .map_err(|error| format!("chmod {}: {error}", path.display()))?;
            }
        }
        let values = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|error| format!("decode {}: {error}", path.display()))?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
            Err(error) => return Err(format!("read {}: {error}", path.display())),
        };
        Ok(Self { path, values })
    }

    fn persist(&self) -> Result<(), String> {
        let parent = self
            .path
            .parent()
            .ok_or_else(|| format!("store path has no parent: {}", self.path.display()))?;
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder
            .create(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))
                .map_err(|error| format!("chmod {}: {error}", parent.display()))?;
        }
        let bytes = serde_json::to_vec(&self.values)
            .map_err(|error| format!("encode local store: {error}"))?;
        use std::io::Write;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&self.path)
            .map_err(|error| format!("open {}: {error}", self.path.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(std::fs::Permissions::from_mode(0o600))
                .map_err(|error| format!("chmod {}: {error}", self.path.display()))?;
        }
        file.write_all(&bytes)
            .map_err(|error| format!("write {}: {error}", self.path.display()))
    }
}

fn default_path() -> Result<PathBuf, String> {
    let application = std::env::current_exe()
        .ok()
        .and_then(|path| path.file_stem().map(|name| name.to_owned()))
        .and_then(|name| name.to_str().map(ToOwned::to_owned))
        .unwrap_or_else(|| "application".to_owned());
    store_path(user_data_dir(), &application)
}

fn store_path(base: Option<PathBuf>, application: &str) -> Result<PathBuf, String> {
    let base = base
        .filter(|path| path.is_absolute())
        .ok_or("an absolute user data directory is required for local-store")?;
    Ok(base
        .join("whisker")
        .join(application)
        .join("local-store.json"))
}

#[cfg(windows)]
fn user_data_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
}

#[cfg(not(windows))]
fn user_data_dir() -> Option<PathBuf> {
    let home = || Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share"));
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(home)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("whisker-local-store-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&folder).ok();
        folder
    }

    fn open(path: PathBuf) -> LocalStore {
        LocalStore(RefCell::new(File::open(path).unwrap()))
    }

    #[test]
    fn store_does_not_fall_back_to_shared_temporary_storage() {
        assert!(store_path(None, "app").is_err());
        assert!(store_path(Some(PathBuf::from("relative")), "app").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn persisted_store_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let folder = folder("mode");
        let path = folder.join("local-store.json");
        open(path.clone()).save("key", "value").unwrap();
        let mode = |path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(path), 0o600);
        assert_eq!(mode(folder.clone()), 0o700);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn values_survive_reopening_the_file() {
        let folder = folder("values");
        let path = folder.join("local-store.json");
        let store = open(path.clone());
        store.save("theme", "dark").unwrap();
        store.save("size", "large").unwrap();
        store.remove("size").unwrap();

        let reopened = open(path);
        assert_eq!(reopened.load("theme").unwrap().as_deref(), Some("dark"));
        assert_eq!(reopened.load("size").unwrap(), None);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_change_that_cannot_be_written_is_undone() {
        let folder = folder("failure");
        std::fs::write(&folder, "a file where the folder should be").unwrap();
        let store = LocalStore(RefCell::new(File {
            path: folder.join("local-store.json"),
            values: BTreeMap::from([("theme".into(), "dark".into())]),
        }));
        assert!(store.save("theme", "light").is_err());
        assert!(store.remove("theme").is_err());
        assert_eq!(store.load("theme").unwrap().as_deref(), Some("dark"));
        std::fs::remove_file(folder).unwrap();
    }
}
