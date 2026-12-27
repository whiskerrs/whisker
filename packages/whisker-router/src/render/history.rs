//! The browser's history. Only the Web has one.

use whisker::{ModuleError, use_context};

use crate::render::handle::WeakRouter;

#[whisker::data]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HistoryEntry {
    /// Everything after the origin, including the application's base path.
    pub(crate) path: String,
    /// `None` for an entry that Whisker did not write.
    pub(crate) state: Option<String>,
}

#[whisker::module]
pub(crate) struct BrowserHistory {}

#[whisker::methods(BrowserHistory)]
pub(crate) trait BrowserHistorySpec {
    fn new() -> Result<Self, ModuleError>;
    /// The path the application is deployed under.
    fn base_path(&self) -> Result<String, ModuleError>;
    fn current(&self) -> Result<HistoryEntry, ModuleError>;
    fn push(&self, path: &str, state: &str) -> Result<(), ModuleError>;
    fn replace(&self, path: &str, state: &str) -> Result<(), ModuleError>;
    fn back(&self) -> Result<(), ModuleError>;
}

#[whisker::handlers]
impl BrowserHistory {
    /// The user moved to another entry, or [`back`](Self::back) did.
    fn on_change(&self, entry: HistoryEntry) {
        if let Some(router) = use_context::<WeakRouter>().and_then(|router| router.upgrade()) {
            router.follow_history(entry);
        }
    }
}

/// Entries hold the public URL as their address and the qualified target in their state.
pub(crate) struct History {
    browser: BrowserHistory,
    base: String,
}

impl History {
    /// Returns the target of the entry the page was opened with too.
    pub(crate) fn open() -> Option<(Self, String)> {
        let browser = match BrowserHistory::new() {
            Ok(browser) => browser,
            Err(ModuleError::Unavailable) => return None,
            Err(error) => {
                report("open", &error.to_string());
                return None;
            }
        };
        let opened = browser.base_path().map_err(|error| error.to_string());
        let opened = opened.and_then(|base| {
            let history = Self { browser, base };
            let target = history.initialize()?;
            Ok((history, target))
        });
        opened
            .inspect_err(|error| {
                report("initialize", error);
                browser.close();
            })
            .ok()
    }

    fn initialize(&self) -> Result<String, String> {
        let entry = self.browser.current().map_err(|error| error.to_string())?;
        let url = app_url(&self.base, &entry.path)?;
        let state = HistoryState::of(&entry).unwrap_or_else(|| HistoryState {
            index: 0,
            target: url.clone(),
        });
        self.browser
            .replace(&browser_url(&self.base, &url)?, &state.encode())
            .map_err(|error| error.to_string())?;
        Ok(state.target)
    }

    pub(crate) fn push(&self, url: &str, target: &str) {
        let index = self.index().saturating_add(1);
        self.write("push", BrowserHistory::push, url, index, target);
    }

    pub(crate) fn replace(&self, url: &str, target: &str) {
        let index = self.index();
        self.write("replace", BrowserHistory::replace, url, index, target);
    }

    /// Does nothing and returns `false` at the first entry of the application.
    pub(crate) fn back(&self) -> bool {
        if self.index() == 0 {
            return false;
        }
        let result = self.browser.back();
        if let Err(error) = &result {
            report("back", &error.to_string());
        }
        result.is_ok()
    }

    pub(crate) fn target(&self, entry: &HistoryEntry) -> Option<String> {
        match HistoryState::of(entry) {
            Some(state) => Some(state.target),
            None => app_url(&self.base, &entry.path).ok(),
        }
    }

    /// How many entries of the application come before the current one.
    fn index(&self) -> i64 {
        let current = self.browser.current().ok();
        let state = current.as_ref().and_then(HistoryState::of);
        state.map_or(0, |state| state.index)
    }

    fn write(
        &self,
        name: &str,
        method: fn(&BrowserHistory, &str, &str) -> Result<(), ModuleError>,
        url: &str,
        index: i64,
        target: &str,
    ) {
        let state = HistoryState {
            index,
            target: target.to_owned(),
        };
        let written = browser_url(&self.base, url).and_then(|path| {
            method(&self.browser, &path, &state.encode()).map_err(|error| error.to_string())
        });
        if let Err(error) = written {
            report(name, &error);
        }
    }
}

const STATE_PREFIX: &str = "whisker-router:";

#[derive(Debug, PartialEq, Eq)]
struct HistoryState {
    index: i64,
    target: String,
}

impl HistoryState {
    fn of(entry: &HistoryEntry) -> Option<Self> {
        Self::parse(entry.state.as_deref()?)
    }

    fn encode(&self) -> String {
        format!("{STATE_PREFIX}{}\n{}", self.index, self.target)
    }

    fn parse(encoded: &str) -> Option<Self> {
        let (index, target) = encoded.strip_prefix(STATE_PREFIX)?.split_once('\n')?;
        Some(Self {
            index: index.parse().ok()?,
            target: target.to_owned(),
        })
    }
}

/// `path` without the base path. It may have a query and a fragment.
fn app_url(base: &str, path: &str) -> Result<String, String> {
    match path.strip_prefix(base.trim_end_matches('/')) {
        Some(rest) if rest.starts_with('/') => Ok(rest.into()),
        Some(rest) if rest.is_empty() || rest.starts_with(['?', '#']) => Ok(format!("/{rest}")),
        _ => Err("browser location is outside the application base path".into()),
    }
}

fn browser_url(base: &str, app_url: &str) -> Result<String, String> {
    if !app_url.starts_with('/') || app_url.starts_with("//") {
        return Err("router URL must be an absolute application path".into());
    }
    Ok(format!("{}{app_url}", base.trim_end_matches('/')))
}

fn report(method: &str, error: &str) {
    eprintln!("[whisker-router] browser history: {method} failed: {error}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_state_round_trips_qualified_targets() {
        let state = HistoryState {
            index: 42,
            target: "/(search)/detail/7?q=rust#reply".into(),
        };
        assert_eq!(HistoryState::parse(&state.encode()), Some(state));
    }

    #[test]
    fn subpath_navigation_preserves_queries_and_fragments() {
        let base = "/examples/chat/";
        for (path, url) in [
            ("/examples/chat", "/"),
            ("/examples/chat/", "/"),
            ("/examples/chat?q=a/b", "/?q=a/b"),
            ("/examples/chat/settings?q=rust#key", "/settings?q=rust#key"),
        ] {
            assert_eq!(app_url(base, path).unwrap(), url);
        }
        assert_eq!(
            browser_url(base, "/settings?q=rust#key").unwrap(),
            "/examples/chat/settings?q=rust#key"
        );
        assert_eq!(browser_url(base, "/").unwrap(), "/examples/chat/");
        assert!(app_url(base, "/examples/chat-other").is_err());
        assert!(app_url(base, "/settings").is_err());
        assert!(browser_url(base, "//other.test/").is_err());
    }

    #[test]
    fn root_deployment_keeps_existing_urls() {
        assert_eq!(app_url("/", "/settings?q=x").unwrap(), "/settings?q=x");
        assert_eq!(browser_url("/", "/settings?q=x").unwrap(), "/settings?q=x");
    }
}
