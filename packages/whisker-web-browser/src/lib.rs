//! `whisker-web-browser` — mirrors Expo's `expo-web-browser`:
//! `open_auth_session_async` (`ASWebAuthenticationSession` /
//! Chrome Custom Tabs) for in-app OAuth, plus a plain
//! `open_browser_async` (`SFSafariViewController` / Custom Tabs).
//! Web uses a popup and observes its same-origin redirect/close state.
//! Desktop hands plain browser URLs to the system browser; auth-session
//! redirect interception is reported as unsupported until a loopback/deep-link
//! receiver is part of the Desktop Host.
//!
//! ## OAuth redirect
//!
//! `open_auth_session_async`'s `redirect_url` must use a scheme the
//! app owns. iOS needs no registration — `ASWebAuthenticationSession`
//! intercepts the redirect before the OS routes it. Android needs
//! `Config::url_scheme` set in `whisker.rs` (`app.url_scheme("giga")`
//! → register `giga://...` redirect URIs), which wires a matching
//! `MainActivity` intent-filter — see `whisker-config`'s docs. An
//! `ACTION_VIEW` filter a project plugin adds to `MainActivity` (for
//! example an `https` App Link) also reaches the session. On Android a
//! `redirect_url` with a fragment or user info can never match a
//! callback, so the session completes immediately with
//! [`AuthSessionResult::Error`].
//!
//! ## Usage
//!
//! ```ignore
//! use whisker_web_browser::{open_auth_session_async, AuthSessionResult};
//!
//! let result = open_auth_session_async(&authorize_url, "giga://oauth2redirect", false).await;
//! match result {
//!     AuthSessionResult::Success { url } => { /* extract `code` from `url` */ }
//!     AuthSessionResult::Cancel => { /* user backed out */ }
//!     AuthSessionResult::Error(msg) => { /* show msg */ }
//! }
//! ```
//!
//! ## Native source
//!
//! - iOS: `packages/whisker-web-browser/ios/Sources/WhiskerWebBrowser/WebBrowserModule.swift`
//! - Android: `packages/whisker-web-browser/android/src/main/kotlin/rs/whisker/modules/webbrowser/WebBrowserModule.kt`

use std::sync::{Arc, Mutex};

use whisker::{PlatformModule, WhiskerValue};

/// Empty visual schema paired with the service-only Web/Desktop browser module.
#[doc(hidden)]
pub fn __whisker_element_module_definition() -> whisker::ElementModuleDefinition {
    whisker::ElementModuleDefinition::new(
        env!("CARGO_PKG_NAME"),
        std::iter::empty::<whisker::ElementProviderMetadata>(),
    )
}

/// Outcome of [`open_auth_session_async`].
#[derive(Debug, Clone, PartialEq)]
pub enum AuthSessionResult {
    /// The OAuth redirect fired; `url` is the full redirect URL
    /// (query string included — parse `code`/`error` out of it).
    Success { url: String },
    /// The user backed out of the auth flow without completing it.
    Cancel,
    /// [`dismiss_auth_session`] was called mid-flow.
    Dismiss,
    /// The native module is unavailable, or a platform-side failure.
    Error(String),
}

/// Outcome of [`open_browser_async`].
#[derive(Debug, Clone, PartialEq)]
pub enum BrowserResult {
    Dismiss,
    Cancel,
    Error(String),
}

/// Open `url` in an in-app auth browser (`ASWebAuthenticationSession`
/// / Chrome Custom Tabs) and wait for it to complete. `redirect_url`
/// is the OAuth redirect URI — see the module docs for scheme setup.
/// `prefers_ephemeral` (iOS only) requests a private-browsing-style
/// session that shares no cookies/state with the user's regular
/// browsing (ignored on Android). A `url` that is not an absolute HTTP(S)
/// URL resolves immediately with [`AuthSessionResult::Error`].
pub async fn open_auth_session_async(
    url: &str,
    redirect_url: &str,
    prefers_ephemeral: bool,
) -> AuthSessionResult {
    // Refuse before subscribing: the native side never reports a URL it was
    // not asked to open, so a later refusal would leave this future pending.
    if let Err(error) = validate_browser_url(url) {
        return AuthSessionResult::Error(error);
    }
    let module = PlatformModule::named("whisker-web-browser:WebBrowser");
    let (tx, rx) = futures_channel::oneshot::channel::<AuthSessionResult>();
    let tx = Arc::new(Mutex::new(Some(tx)));
    // Held as a plain local across the `.await` below so it drops only once
    // this fn returns, never inside the callback that fires it: dropping a
    // `ModuleSubscription` frees the very `Box<EventCallback>` the bridge is
    // executing, so a drop from within its own callback is a use-after-free.
    let subscription = module.on_event("authSessionCompleted", move |payload| {
        // Take in its own statement, not `if let Some(x) =
        // mutex.lock().unwrap().take()` — that form holds the `MutexGuard`
        // alive through `send()`, which can reentrantly drop `subscription`
        // (freeing `tx`), leaving the guard to unlock freed memory.
        let sender = tx.lock().unwrap().take();
        if let Some(sender) = sender {
            let _ = sender.send(decode_auth_result(payload));
        }
    });
    if let Some(err) = subscription.error() {
        return AuthSessionResult::Error(err.to_string());
    }

    let _ = module.invoke(
        "openAuthSession",
        vec![
            WhiskerValue::String(url.to_string()),
            WhiskerValue::String(redirect_url.to_string()),
            WhiskerValue::Bool(prefers_ephemeral),
        ],
    );

    let result = rx
        .await
        .unwrap_or_else(|_| AuthSessionResult::Error("native module unavailable".to_string()));
    drop(subscription);
    result
}

/// Cancel an in-flight [`open_auth_session_async`] call — it resolves
/// with [`AuthSessionResult::Dismiss`].
pub fn dismiss_auth_session() {
    let _ = PlatformModule::named("whisker-web-browser:WebBrowser")
        .invoke("dismissAuthSession", vec![]);
}

/// Open `url` in a plain in-app browser (`SFSafariViewController` /
/// Chrome Custom Tabs — no cookie sharing with `open_auth_session_async`
/// on iOS) and wait for it to close. A `url` that is not an absolute
/// HTTP(S) URL resolves immediately with [`BrowserResult::Error`].
pub async fn open_browser_async(url: &str) -> BrowserResult {
    // Refuse before subscribing; see `open_auth_session_async`.
    if let Err(error) = validate_browser_url(url) {
        return BrowserResult::Error(error);
    }
    let module = PlatformModule::named("whisker-web-browser:WebBrowser");
    let (tx, rx) = futures_channel::oneshot::channel::<BrowserResult>();
    let tx = Arc::new(Mutex::new(Some(tx)));
    let subscription = module.on_event("browserClosed", move |payload| {
        let sender = tx.lock().unwrap().take();
        if let Some(sender) = sender {
            let _ = sender.send(decode_browser_result(payload));
        }
    });
    if let Some(err) = subscription.error() {
        return BrowserResult::Error(err.to_string());
    }

    let _ = module.invoke("openBrowser", vec![WhiskerValue::String(url.to_string())]);

    let result = rx
        .await
        .unwrap_or_else(|_| BrowserResult::Error("native module unavailable".to_string()));
    drop(subscription);
    result
}

/// Close a browser opened via [`open_browser_async`] — it resolves
/// with [`BrowserResult::Dismiss`].
pub fn dismiss_browser() {
    let _ =
        PlatformModule::named("whisker-web-browser:WebBrowser").invoke("dismissBrowser", vec![]);
}

const BROWSER_URL_ERROR: &str = "browser URL must be an absolute HTTP or HTTPS URL";

/// Accepts only absolute HTTP(S) URLs with a non-empty host, so executable
/// (`javascript:`), local (`file:`), and app-routing (`intent:`, custom)
/// schemes never reach a system browser on any platform. Host characters are
/// left to the browser, which keeps IDN and underscore host names usable.
fn validate_browser_url(url: &str) -> Result<(), String> {
    let invalid = || Err(BROWSER_URL_ERROR.to_string());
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

fn decode_auth_result(payload: WhiskerValue) -> AuthSessionResult {
    let WhiskerValue::Map(fields) = payload else {
        return AuthSessionResult::Error("malformed authSessionCompleted payload".to_string());
    };
    let kind = match fields.get("type") {
        Some(WhiskerValue::String(s)) => s.as_str(),
        _ => "",
    };
    match kind {
        "success" => {
            let url = match fields.get("url") {
                Some(WhiskerValue::String(s)) => s.clone(),
                _ => String::new(),
            };
            AuthSessionResult::Success { url }
        }
        "cancel" => AuthSessionResult::Cancel,
        "dismiss" => AuthSessionResult::Dismiss,
        _ => {
            let message = match fields.get("message") {
                Some(WhiskerValue::String(s)) => s.clone(),
                _ => "unknown error".to_string(),
            };
            AuthSessionResult::Error(message)
        }
    }
}

fn decode_browser_result(payload: WhiskerValue) -> BrowserResult {
    let WhiskerValue::Map(fields) = payload else {
        return BrowserResult::Dismiss;
    };
    match fields.get("type") {
        Some(WhiskerValue::String(s)) if s == "cancel" => BrowserResult::Cancel,
        _ => BrowserResult::Dismiss,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_auth_success_extracts_url() {
        let v = WhiskerValue::map([
            ("type", WhiskerValue::String("success".into())),
            (
                "url",
                WhiskerValue::String("giga://oauth2redirect?code=abc".into()),
            ),
        ]);
        assert_eq!(
            decode_auth_result(v),
            AuthSessionResult::Success {
                url: "giga://oauth2redirect?code=abc".to_string()
            }
        );
    }

    #[test]
    fn decode_auth_cancel() {
        let v = WhiskerValue::map([("type", WhiskerValue::String("cancel".into()))]);
        assert_eq!(decode_auth_result(v), AuthSessionResult::Cancel);
    }

    #[test]
    fn decode_auth_error_carries_message() {
        let v = WhiskerValue::map([
            ("type", WhiskerValue::String("error".into())),
            ("message", WhiskerValue::String("boom".into())),
        ]);
        assert_eq!(
            decode_auth_result(v),
            AuthSessionResult::Error("boom".to_string())
        );
    }

    #[test]
    fn decode_browser_cancel_vs_dismiss() {
        let cancel = WhiskerValue::map([("type", WhiskerValue::String("cancel".into()))]);
        assert_eq!(decode_browser_result(cancel), BrowserResult::Cancel);
        let dismiss = WhiskerValue::map([("type", WhiskerValue::String("dismiss".into()))]);
        assert_eq!(decode_browser_result(dismiss), BrowserResult::Dismiss);
    }

    fn ready<F: std::future::Future>(future: F) -> F::Output {
        let mut future = std::pin::pin!(future);
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        match future.as_mut().poll(&mut context) {
            std::task::Poll::Ready(output) => output,
            std::task::Poll::Pending => panic!("future did not resolve synchronously"),
        }
    }

    #[test]
    fn open_browser_async_rejects_non_http_url_without_waiting() {
        assert_eq!(
            ready(open_browser_async("javascript:alert(1)")),
            BrowserResult::Error(BROWSER_URL_ERROR.to_string())
        );
    }

    #[test]
    fn open_auth_session_async_rejects_non_http_url_without_waiting() {
        assert_eq!(
            ready(open_auth_session_async(
                "file:///tmp/key",
                "giga://oauth2redirect",
                false
            )),
            AuthSessionResult::Error(BROWSER_URL_ERROR.to_string())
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
            assert!(validate_browser_url(value).is_err(), "{value:?}");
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
            assert!(validate_browser_url(value).is_ok(), "{value:?}");
        }
    }
}
