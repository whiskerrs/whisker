use super::{load as load_value, local_store, save as save_value};
use crate::state::Connection;
use serde::{Deserialize, Serialize};

const KEY: &str = "chat.browser-api-key.v1";

#[derive(Deserialize, Serialize)]
struct SavedKey {
    base_url: String,
    key: String,
}

pub fn load(connection: &Connection) -> Result<Option<String>, String> {
    let saved: Option<SavedKey> = load_value(KEY)
        .map_err(|_| "Could not read your saved API key. Enter it again to continue.".to_owned())?;
    Ok(saved
        .filter(|saved| saved.base_url == connection.base_url && !saved.key.is_empty())
        .map(|saved| saved.key))
}

pub fn save(connection: &Connection, key: &str, remember: bool) -> Result<(), String> {
    if remember {
        save_value(
            KEY,
            &SavedKey {
                base_url: connection.base_url.clone(),
                key: key.to_owned(),
            },
        )
        .map_err(|_| {
            "Could not save your API key. Uncheck browser storage to use it for this session only."
                .into()
        })
    } else {
        local_store::remove(KEY).map_err(|_| {
            "Could not remove the saved API key. Check your browser storage settings.".into()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opt_in_restores_only_the_matching_endpoint_and_opt_out_removes_the_key() {
        let stored = || local_store::load(KEY).unwrap();
        let first = Connection::default();
        let second = Connection {
            base_url: "https://example.com/v1".into(),
            ..first.clone()
        };
        assert!(load(&first).unwrap().is_none());
        save(&first, "test-key", false).unwrap();
        assert!(stored().is_none());
        save(&first, "test-key", true).unwrap();
        assert_eq!(load(&first).unwrap().as_deref(), Some("test-key"));
        assert!(load(&second).unwrap().is_none());
        save(&second, "replacement-key", true).unwrap();
        assert!(load(&first).unwrap().is_none());
        assert_eq!(load(&second).unwrap().as_deref(), Some("replacement-key"));
        save(&second, "replacement-key", false).unwrap();
        assert!(stored().is_none());
    }

    #[test]
    fn storage_failures_are_reported_without_echoing_keys() {
        local_store::fail_with("sensitive-test-data");
        let connection = Connection::default();
        for error in [
            load(&connection).unwrap_err(),
            save(&connection, "test-key", true).unwrap_err(),
            save(&connection, "test-key", false).unwrap_err(),
        ] {
            assert!(!error.contains("sensitive-test-data"));
            assert!(!error.contains("test-key"));
        }
    }
}
