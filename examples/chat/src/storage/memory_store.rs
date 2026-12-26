//! Stands in for `whisker_local_store` in tests. Each test thread has its own.

use std::{cell::RefCell, collections::HashMap};
use whisker::ModuleError;

#[derive(Default)]
struct Store {
    values: HashMap<String, String>,
    failure: Option<String>,
}

thread_local! {
    static STORE: RefCell<Store> = RefCell::default();
}

pub fn fail_with(message: &str) {
    STORE.with_borrow_mut(|store| store.failure = Some(message.into()));
}

fn with_values<R>(run: impl FnOnce(&mut HashMap<String, String>) -> R) -> Result<R, ModuleError> {
    STORE.with_borrow_mut(|store| match store.failure.clone() {
        Some(message) => Err(ModuleError::Host { message }),
        None => Ok(run(&mut store.values)),
    })
}

pub fn save(key: &str, value: &str) -> Result<(), ModuleError> {
    with_values(|values| {
        values.insert(key.into(), value.into());
    })
}

pub fn load(key: &str) -> Result<Option<String>, ModuleError> {
    with_values(|values| values.get(key).cloned())
}

pub fn remove(key: &str) -> Result<(), ModuleError> {
    with_values(|values| {
        values.remove(key);
    })
}
