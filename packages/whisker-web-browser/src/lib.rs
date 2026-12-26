//! Web pages over the app, and logins that end with a redirect, such as OAuth.
//!
//! ```ignore
//! whisker_web_browser::open("https://example.com").await?;
//!
//! let redirect = "myapp://oauth2redirect";
//! match whisker_web_browser::open_auth_session(&authorize_url, redirect, false).await? {
//!     Some(url) => { /* read `code` and `state` from `url` */ }
//!     None => { /* the user cancelled */ }
//! }
//! ```
//!
//! Both functions finish when the page closes. To close it from the app, abort the task that
//! waits, or remove the component that started it:
//!
//! ```ignore
//! let page = whisker::task::spawn_local(async move { whisker_web_browser::open(&url).await });
//! page.abort();
//! ```
//!
//! | | `open` | `open_auth_session` |
//! |---|---|---|
//! | iOS | `SFSafariViewController` | `ASWebAuthenticationSession` |
//! | macOS | default browser | `ASWebAuthenticationSession` |
//! | Android | Custom Tab | Custom Tab and an intent filter |
//! | Web | popup | popup |
//! | Linux and Windows | default browser | [`WebBrowserError::Unsupported`] |
//!
//! - The default browser does not report when a page closes. There `open` finishes once the
//!   browser has the URL, and an abort does not close the page.
//! - On iOS the tasks of the app stop while the page of `open` covers it, so an abort takes effect
//!   only while the page is sliding in, or after the user closed it.
//! - On Android an abort only stops the wait. The system has no way to close a Custom Tab.
//! - On the Web an abort closes the popup once the app's own tab is visible again, because the app
//!   does not run in a hidden tab.
//! - Browsers block a popup that does not follow a tap or a click.
//!
//! ## The redirect URL
//!
//! Use a scheme that your app owns. iOS and macOS need no registration. Android needs
//! `app.url_scheme("myapp")` in `whisker.rs`, or an `ACTION_VIEW` filter that a plugin adds to
//! `MainActivity`, and refuses a redirect URL with a fragment or user info. In an app that embeds
//! Whisker, the redirect must reach the Activity that shows it, and that has to be a
//! `ComponentActivity`. On the Web the redirect URL must have the origin of the app.

use std::cell::Cell;
use std::fmt;
use std::rc::Rc;

use whisker::ModuleError;

#[cfg(any(target_os = "linux", target_os = "windows", test))]
mod desktop;

#[whisker::module]
struct WebBrowser {}

#[whisker::methods(WebBrowser)]
trait WebBrowserSpec {
    fn new() -> Result<Self, ModuleError>;
    async fn open(&self, url: &str) -> Result<(), ModuleError>;
    async fn authenticate(
        &self,
        url: &str,
        redirect_url: &str,
        prefers_ephemeral: bool,
    ) -> Result<Option<String>, ModuleError>;
}

whisker::runtime_local! {
    static BROWSER: Result<WebBrowser, ModuleError> = WebBrowser::new();
    static SHOWN: Rc<Cell<bool>> = Rc::default();
}

/// Why a page could not be shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WebBrowserError {
    /// The URL is not an absolute `http` or `https` URL.
    InvalidUrl,
    /// This platform cannot do it.
    Unsupported,
    /// Another page of this module is still open.
    Busy,
    /// The platform reported an error.
    Failed { message: String },
}

impl fmt::Display for WebBrowserError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidUrl => {
                formatter.write_str("the URL must be an absolute HTTP or HTTPS URL")
            }
            Self::Unsupported => formatter.write_str("this platform does not support it"),
            Self::Busy => formatter.write_str("another page is still open"),
            Self::Failed { message } => formatter.write_str(message),
        }
    }
}

impl std::error::Error for WebBrowserError {}

impl From<ModuleError> for WebBrowserError {
    fn from(error: ModuleError) -> Self {
        match error {
            ModuleError::Unavailable => Self::Unsupported,
            ModuleError::Host { message } => Self::Failed { message },
            other => Self::Failed {
                message: other.to_string(),
            },
        }
    }
}

/// Shows `url` over the app and waits until the user closes it.
pub async fn open(url: &str) -> Result<(), WebBrowserError> {
    let (browser, _shown) = show(url)?;
    Ok(browser.open(url).await?)
}

/// Shows the login page at `url` and waits for a redirect to `redirect_url`.
///
/// Returns the whole URL of the redirect, or `None` when the user closed the page.
/// `prefers_ephemeral` asks for a session without the cookies of the browser. Only iOS and
/// macOS support it.
pub async fn open_auth_session(
    url: &str,
    redirect_url: &str,
    prefers_ephemeral: bool,
) -> Result<Option<String>, WebBrowserError> {
    let (browser, _shown) = show(url)?;
    Ok(browser
        .authenticate(url, redirect_url, prefers_ephemeral)
        .await?)
}

fn show(url: &str) -> Result<(WebBrowser, Shown), WebBrowserError> {
    validate(url)?;
    let browser = BROWSER.with(Clone::clone)?;
    let shown = SHOWN.with(Clone::clone);
    if shown.replace(true) {
        return Err(WebBrowserError::Busy);
    }
    Ok((browser, Shown(shown)))
}

/// Allows the next page when it is dropped.
struct Shown(Rc<Cell<bool>>);

impl Drop for Shown {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

/// Accepts only absolute HTTP(S) URLs with a non-empty host, so executable
/// (`javascript:`), local (`file:`), and app-routing (`intent:`, custom)
/// schemes never reach a system browser on any platform. Host characters are
/// left to the browser, which keeps IDN and underscore host names usable.
fn validate(url: &str) -> Result<(), WebBrowserError> {
    let invalid = || Err(WebBrowserError::InvalidUrl);
    if url
        .chars()
        .any(|character| character.is_control() || character.is_whitespace() || character == '\\')
    {
        return invalid();
    }
    let Some((scheme, rest)) = url.split_once(':') else {
        return invalid();
    };
    if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
        return invalid();
    }
    let Some(rest) = rest.strip_prefix("//") else {
        return invalid();
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host_and_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let host = if host_and_port.starts_with('[') {
        host_and_port
            .split_once(']')
            .map_or("", |(host, _)| &host[1..])
    } else {
        host_and_port.split(':').next().unwrap_or_default()
    };
    if host.is_empty() {
        return invalid();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use whisker::ModuleContext;

    struct Pending;

    impl WebBrowserSpec for Pending {
        fn new(_: ModuleContext<WebBrowser>) -> Result<Self, ModuleError> {
            Ok(Self)
        }

        async fn open(&self, _: &str) -> Result<(), ModuleError> {
            std::future::pending().await
        }

        async fn authenticate(
            &self,
            _: &str,
            redirect: &str,
            _: bool,
        ) -> Result<Option<String>, ModuleError> {
            Ok(Some(format!("{redirect}?code=1")))
        }
    }

    const URL: &str = "https://example.com/";

    #[whisker::test]
    async fn one_page_is_open_at_a_time() {
        whisker::test::set_host::<WebBrowser, Pending>();
        let first = whisker::task::spawn_local(open(URL));
        whisker::test::settled().await;
        assert_eq!(open(URL).await, Err(WebBrowserError::Busy));
        first.abort();
        assert!(first.await.unwrap_err().is_cancelled());
        let redirect = open_auth_session(URL, "myapp://done", false).await;
        assert_eq!(redirect, Ok(Some("myapp://done?code=1".into())));
    }

    #[whisker::test]
    async fn a_desktop_login_is_unsupported() {
        whisker::test::set_host::<WebBrowser, desktop::WebBrowser>();
        assert_eq!(
            open_auth_session(URL, "myapp://done", false).await,
            Err(WebBrowserError::Unsupported)
        );
    }

    #[whisker::test]
    async fn a_refused_url_never_reaches_the_host() {
        assert_eq!(
            open("javascript:alert(1)").await,
            Err(WebBrowserError::InvalidUrl)
        );
    }

    #[test]
    fn browser_url_policy_rejects_executable_and_local_schemes() {
        for value in [
            "javascript:alert(1)",
            "file:///tmp/key",
            "data:text/html,hello",
            "intent://example",
            "custom://example",
            "giga://oauth2redirect",
            "https:",
            "https:///path",
            "//example",
            " https://example",
            "https://example\n",
            "https://exa mple.com/",
            "https:\\\\example.com",
            "https://user@/",
            "https://:443/",
            "http://[]/",
        ] {
            assert!(validate(value).is_err(), "{value:?}");
        }
    }

    #[test]
    fn browser_url_policy_accepts_http_urls_on_every_platform() {
        for value in [
            "https://example.com/path?q=1",
            "HTTP://localhost:8080/",
            "https://例え.jp/",
            "https://my_host.example.com/",
            "https://user@example.com:8443/#fragment",
            "http://[::1]:8080/",
        ] {
            assert!(validate(value).is_ok(), "{value:?}");
        }
    }
}
