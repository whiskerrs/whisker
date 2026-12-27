use super::*;
use crate::render::history::{BrowserHistory, BrowserHistorySpec, HistoryEntry};
use std::cell::{Cell, RefCell};
use whisker::test::{Fakes, set_host};
use whisker::{Handlers, ModuleContext, ModuleError};

const BASE: &str = "/app/";

thread_local! {
    static OPENED: RefCell<HistoryEntry> = const { RefCell::new(entry_at(String::new())) };
}

const fn entry_at(path: String) -> HistoryEntry {
    HistoryEntry { path, state: None }
}

struct FakeBrowser {
    handlers: Handlers<BrowserHistory>,
    entries: RefCell<Vec<HistoryEntry>>,
    shown: Cell<usize>,
}

impl FakeBrowser {
    fn go(&self, index: usize) {
        self.shown.set(index);
        self.handlers.on_change(self.entry());
        whisker::runtime::drain_runtime_dispatches();
        flush();
    }

    fn entry(&self) -> HistoryEntry {
        self.entries.borrow()[self.shown.get()].clone()
    }

    fn paths(&self) -> Vec<String> {
        self.entries
            .borrow()
            .iter()
            .map(|entry| entry.path.clone())
            .collect()
    }
}

impl BrowserHistorySpec for FakeBrowser {
    fn new(context: ModuleContext<BrowserHistory>) -> Result<Self, ModuleError> {
        Ok(Self {
            handlers: context.handlers,
            entries: RefCell::new(vec![OPENED.with_borrow(Clone::clone)]),
            shown: Cell::new(0),
        })
    }

    fn base_path(&self) -> Result<String, ModuleError> {
        Ok(BASE.into())
    }

    fn current(&self) -> Result<HistoryEntry, ModuleError> {
        Ok(self.entry())
    }

    fn push(&self, path: &str, state: &str) -> Result<(), ModuleError> {
        let mut entries = self.entries.borrow_mut();
        entries.truncate(self.shown.get() + 1);
        entries.push(HistoryEntry {
            path: path.into(),
            state: Some(state.into()),
        });
        self.shown.set(entries.len() - 1);
        Ok(())
    }

    fn replace(&self, path: &str, state: &str) -> Result<(), ModuleError> {
        self.entries.borrow_mut()[self.shown.get()] = HistoryEntry {
            path: path.into(),
            state: Some(state.into()),
        };
        Ok(())
    }

    fn back(&self) -> Result<(), ModuleError> {
        self.go(self.shown.get() - 1);
        Ok(())
    }
}

fn open(opened: HistoryEntry) -> (RouterHandle, Rc<FakeBrowser>, Fakes<FakeBrowser>) {
    OPENED.set(opened);
    let browsers = set_host::<BrowserHistory, FakeBrowser>();
    let tree = CompiledTree::new(RouteTree::Stack(vec![
        RouteTree::route("", "home"),
        RouteTree::route("detail/:id", "detail"),
    ]));
    let nav = RouterHandle::new((tree, registry()));
    let browser = browsers.alive().pop().expect("one object");
    (nav, browser, browsers)
}

fn url(nav: &RouterHandle) -> String {
    nav.current().get().location.to_url()
}

#[test]
fn navigation_and_the_browser_follow_each_other() {
    with_runtime(|| {
        let (nav, browser, _) = open(entry_at("/app/".into()));
        nav.push("/detail/1").unwrap();
        nav.push("/detail/2").unwrap();
        nav.replace("/detail/3").unwrap();
        assert_eq!(browser.paths(), ["/app/", "/app/detail/1", "/app/detail/3"]);

        nav.back().unwrap();
        assert_eq!((url(&nav).as_str(), browser.shown.get()), ("/detail/1", 1));
        browser.go(0);
        assert_eq!(url(&nav), "/");
        browser.go(2);
        assert_eq!(url(&nav), "/detail/3");
        assert_eq!(browser.paths(), ["/app/", "/app/detail/1", "/app/detail/3"]);
    });
}

#[test]
fn a_page_opened_at_a_link_does_not_leave_the_application() {
    with_runtime(|| {
        let (nav, browser, _) = open(entry_at("/app/detail/7".into()));
        assert_eq!(url(&nav), "/detail/7");

        // The entry before this one belongs to another site.
        nav.replace("/").unwrap();
        nav.navigate("/detail/8").unwrap();
        nav.back().unwrap();
        assert_eq!(browser.shown.get(), 0);
        assert_eq!(url(&nav), "/");

        let reloaded = browser.entries.borrow()[1].clone();
        let (nav, _, _) = open(reloaded);
        assert_eq!(url(&nav), "/detail/8");
    });
}

#[test]
fn an_unknown_link_opens_the_first_screen() {
    with_runtime(|| {
        let (nav, browser, _) = open(entry_at("/app/missing/page".into()));
        assert_eq!(url(&nav), "/");
        assert_eq!(browser.paths(), ["/app/"]);
    });
}

#[test]
fn the_browser_is_released_with_the_router() {
    with_runtime(|| {
        let (nav, browser, browsers) = open(entry_at("/app/".into()));
        drop(nav);
        whisker::runtime::drain_runtime_dispatches();
        flush();
        assert!(browsers.alive().is_empty());
        browser.go(0);
    });
}
