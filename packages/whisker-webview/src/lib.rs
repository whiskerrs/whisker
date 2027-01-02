//! `whisker-webview` shows a web page or HTML in a View, with `android.webkit.WebView` (Android)
//! or `WKWebView` (iOS).
//!
//! ```ignore
//! use whisker::prelude::*;
//! use whisker::task::spawn_local;
//! use whisker_webview::WebView;
//!
//! #[whisker::main]
//! fn app() -> Element {
//!     let web = ElementRef::<WebView>::new();
//!     let url = signal(String::from("https://example.com"));
//!     render! {
//!         View(style: css!(flex_direction: FlexDirection::Column, flex_grow: 1.0)) {
//!             WebView(element_ref: web, url: url, style: css!(flex_grow: 1.0),
//!                     on_message: |text: String| println!("the page says {text}"))
//!             Text(value: "Back", on_tap: move |_| web.go_back())
//!             Text(value: "Greet", on_tap: move |_| web.post_message("hello"))
//!             Text(value: "Title", on_tap: move |_| {
//!                 spawn_local(async move {
//!                     println!("{:?}", web.evaluate_javascript("document.title").await);
//!                 });
//!             })
//!         }
//!     }
//! }
//! ```
//!
//! The View stays empty on other platforms.
//!
//! # Messages
//!
//! Every page gets a `window.whisker` before its own scripts run:
//!
//! ```js
//! // To Rust, where `on_message` receives it. Anything but a string becomes JSON.
//! window.whisker.postMessage("hello");
//! // From Rust, for each `post_message`.
//! window.whisker.onMessage = (text) => { … };
//! ```
//!
//! # Permissions
//!
//! The Android app that Whisker generates may use the internet. Plain `http://` pages load only
//! in its debug build, and iOS loads `https://` only. For anything else, such as the camera, the
//! app adds the entries of the Android manifest and the `Info.plist` itself.

use whisker::{EventCallback, ModuleError};

/// Why a page did not load.
#[whisker::data]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WebViewError {
    pub url: String,
    /// The number the platform gives the error.
    pub code: i64,
    pub description: String,
}

/// Every HTTPS and HTTP origin.
pub fn default_origin_whitelist() -> Vec<String> {
    vec!["https://*".into(), "http://*".into()]
}

/// A web page that covers its box.
///
/// An [`ElementRef`](whisker::ElementRef) of this type has the operations of [`WebViewSpec`].
/// Those without a result do nothing while the page is not on screen.
#[whisker::view]
pub struct WebView {
    /// The page called `window.whisker.postMessage`.
    on_message: EventCallback<String>,
    /// A page started to load. The argument is its URL.
    on_load_start: EventCallback<String>,
    /// A page finished loading. The argument is its URL.
    on_load: EventCallback<String>,
    /// The page wants to go to a URL, or the `url` prop is not in the whitelist. iOS also runs it
    /// for the pages the app loads.
    ///
    /// It also runs when the whitelist or the platform stops this, so an app can wait here for the
    /// custom scheme to which a login returns.
    on_navigation: EventCallback<String>,
    /// How much has loaded, from 0 to 1.
    on_progress: EventCallback<f32>,
    /// A page did not load. Images and other parts of a page do not count.
    on_error: EventCallback<WebViewError>,
}

#[whisker::methods(WebView)]
pub trait WebViewSpec {
    /// The page to load. A link in the page does not change it.
    #[prop(default = "")]
    fn set_url(&self, url: &str);

    /// What to show while `url` is empty.
    #[prop(default = "")]
    fn set_html(&self, html: &str);

    /// Replaces the platform's own user agent unless it is empty.
    #[prop(default = "")]
    fn set_user_agent(&self, user_agent: &str);

    /// Takes effect with the next page.
    #[prop(default = true)]
    fn set_javascript_enabled(&self, enabled: bool);

    /// Whether a finger can scroll the page.
    #[prop(default = true)]
    fn set_scroll_enabled(&self, enabled: bool);

    /// The origins that may load, as `scheme://host[:port]` or `scheme://*.host`. A pattern with a
    /// path or a query never matches, and an empty list allows none.
    #[prop(default = default_origin_whitelist())]
    fn set_origin_whitelist(&self, origins: Vec<String>);

    fn reload(&self);

    fn go_back(&self);

    fn go_forward(&self);

    fn stop_loading(&self);

    /// Calls `window.whisker.onMessage` in the page.
    fn post_message(&self, data: &str);

    /// Runs a script in the page and returns its last value as JSON, with `undefined` as `null`.
    ///
    /// Android returns `null` when the script throws or has a syntax error, and `{}` for a value
    /// without a JSON form, such as an element or a `Promise`. iOS returns
    /// [`ModuleError::Host`] in these cases. With JavaScript turned off, Android runs nothing and
    /// returns `null`, and iOS still runs the script.
    async fn evaluate_javascript(&self, script: &str) -> Result<String, ModuleError>;
}

#[whisker::handlers]
impl WebView {
    fn message_received(&self, data: String) {
        self.on_message.run(data);
    }

    fn load_started(&self, url: String) {
        self.on_load_start.run(url);
    }

    fn load_finished(&self, url: String) {
        self.on_load.run(url);
    }

    fn navigation_requested(&self, url: String) {
        self.on_navigation.run(url);
    }

    fn progressed(&self, to: f32) {
        self.on_progress.run(to);
    }

    fn failed(&self, error: WebViewError) {
        self.on_error.run(error);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use whisker::prelude::*;
    use whisker::test::{mount, set_host, settled};
    use whisker::{Handlers, ViewContext};

    use super::*;

    struct FakeWebView {
        handlers: Handlers<WebView>,
        calls: RefCell<Vec<String>>,
    }

    impl FakeWebView {
        fn called(&self, call: String) {
            self.calls.borrow_mut().push(call);
        }
    }

    impl WebViewSpec for FakeWebView {
        fn new(context: ViewContext<WebView>) -> Self {
            Self {
                handlers: context.handlers,
                calls: RefCell::default(),
            }
        }

        fn set_url(&self, url: &str) {
            self.called(format!("url {url}"));
        }

        fn set_html(&self, html: &str) {
            self.called(format!("html {html}"));
        }

        fn set_user_agent(&self, user_agent: &str) {
            self.called(format!("user agent {user_agent}"));
        }

        fn set_javascript_enabled(&self, enabled: bool) {
            self.called(format!("javascript {enabled}"));
        }

        fn set_scroll_enabled(&self, enabled: bool) {
            self.called(format!("scroll {enabled}"));
        }

        fn set_origin_whitelist(&self, origins: Vec<String>) {
            self.called(format!("origins {}", origins.join(" ")));
        }

        fn props_applied(&self) {
            self.called("applied".into());
        }

        fn reload(&self) {
            self.called("reload".into());
        }

        fn go_back(&self) {
            self.called("back".into());
        }

        fn go_forward(&self) {
            self.called("forward".into());
        }

        fn stop_loading(&self) {
            self.called("stop".into());
        }

        fn post_message(&self, data: &str) {
            self.called(format!("message {data}"));
        }

        async fn evaluate_javascript(&self, script: &str) -> Result<String, ModuleError> {
            Ok(format!("\"{script}\""))
        }
    }

    #[whisker::test]
    async fn props_and_operations_reach_the_page() {
        let fakes = set_host::<WebView, FakeWebView>();
        let web = ElementRef::<WebView>::new();
        let origins = signal(vec![String::from("https://a.b")]);
        mount(
            render! { WebView(element_ref: web, url: "https://a.b/c", origin_whitelist: origins) },
        );
        settled().await;
        let fake = &fakes.alive()[0];
        assert_eq!(
            fake.calls.take(),
            [
                "url https://a.b/c",
                "html ",
                "user agent ",
                "javascript true",
                "scroll true",
                "origins https://a.b",
                "applied"
            ]
        );

        origins.set(default_origin_whitelist());
        web.reload();
        web.go_back();
        web.go_forward();
        web.stop_loading();
        web.post_message("é");
        settled().await;
        assert_eq!(
            fake.calls.take(),
            [
                "origins https://* http://*",
                "applied",
                "reload",
                "back",
                "forward",
                "stop",
                "message é"
            ]
        );
        assert_eq!(
            web.evaluate_javascript("a").await,
            Ok(String::from("\"a\""))
        );
    }

    #[whisker::test]
    async fn every_event_reaches_the_app() {
        let fakes = set_host::<WebView, FakeWebView>();
        let heard = signal(Vec::<String>::new());
        let hear = move |line: String| heard.update(|heard| heard.push(line));
        mount(render! {
            WebView(
                on_message: move |data| hear(format!("message {data}")),
                on_load_start: move |url| hear(format!("start {url}")),
                on_load: move |url| hear(format!("load {url}")),
                on_navigation: move |url| hear(format!("navigation {url}")),
                on_progress: move |to| hear(format!("progress {to}")),
                on_error: move |error: WebViewError| hear(format!("{} {}", error.url, error.code)),
            )
        });
        settled().await;
        let handlers = fakes.alive()[0].handlers.clone();
        handlers.navigation_requested("a".into());
        handlers.load_started("b".into());
        handlers.progressed(0.5);
        handlers.load_finished("c".into());
        handlers.message_received("d".into());
        handlers.failed(WebViewError {
            url: "e".into(),
            code: -2,
            description: String::new(),
        });
        settled().await;
        assert_eq!(
            heard.get(),
            [
                "navigation a",
                "start b",
                "progress 0.5",
                "load c",
                "message d",
                "e -2"
            ]
        );
    }
}
