import UIKit
import WebKit
import WhiskerModule

final class WebView: WebViewSpec {
    private static let shim = """
        window.whisker = window.whisker || {};
        window.whisker.postMessage = function(data) {
            var s = (typeof data === 'string') ? data : JSON.stringify(data);
            window.webkit.messageHandlers.whisker.postMessage(s);
        };
        window.whisker._receive = function(data) {
            if (window.whisker.onMessage) { window.whisker.onMessage(data); }
        };
        """

    private let webView: WKWebView
    private var progress: NSKeyValueObservation?

    private var url = ""
    private var html = ""
    private var originWhitelist: [String] = []

    /// The `url` on screen. A link in the page does not change it.
    private var loadedUrl: String?
    private var loadedHtml: String?
    private var rejectedUrl: String?

    var view: UIView { webView }

    init(context: ViewContext) {
        let configuration = WKWebViewConfiguration()
        configuration.userContentController.addUserScript(
            WKUserScript(source: Self.shim, injectionTime: .atDocumentStart, forMainFrameOnly: false))
        webView = WKWebView(frame: .zero, configuration: configuration)
        super.init()
        // The controller retains this object until `close` removes it.
        configuration.userContentController.add(self, name: "whisker")
        webView.navigationDelegate = self
        progress = webView.observe(\.estimatedProgress, options: .new) { [weak self] _, change in
            if let progress = change.newValue { self?.progressed(Float(progress)) }
        }
    }

    func setUrl(_ url: String) { self.url = url }

    func setHtml(_ html: String) { self.html = html }

    func setUserAgent(_ userAgent: String) {
        webView.customUserAgent = userAgent.isEmpty ? nil : userAgent
    }

    func setJavascriptEnabled(_ enabled: Bool) {
        if #available(iOS 14.0, *) {
            webView.configuration.defaultWebpagePreferences.allowsContentJavaScript = enabled
        } else {
            webView.configuration.preferences.javaScriptEnabled = enabled
        }
    }

    func setScrollEnabled(_ enabled: Bool) { webView.scrollView.isScrollEnabled = enabled }

    func setOriginWhitelist(_ origins: [String]) {
        for origin in origins where !OriginPolicy.isUsable(origin) {
            NSLog(
                "[WhiskerWebView] origin_whitelist pattern %@ never matches; use scheme://host[:port] or scheme://*.host",
                origin)
        }
        originWhitelist = origins
    }

    /// Loads after every setting has arrived.
    func propsApplied() {
        if url.isEmpty {
            rejectedUrl = nil
            return showHtml()
        }
        if url == loadedUrl {
            rejectedUrl = nil
            return
        }
        let target = URL(string: url)
        if let target, Self.isWebUrl(target), !isAllowed(target.absoluteString) {
            if url != rejectedUrl {
                rejectedUrl = url
                navigationRequested(url)
            }
            if loadedUrl == nil { showHtml() }
            return
        }
        rejectedUrl = nil
        loadedHtml = nil
        loadedUrl = url
        if let target { webView.load(URLRequest(url: target)) }
    }

    private func showHtml() {
        guard html != loadedHtml else { return }
        loadedUrl = nil
        loadedHtml = html
        webView.loadHTMLString(html, baseURL: nil)
    }

    private func isAllowed(_ url: String) -> Bool {
        originWhitelist.contains { OriginPolicy.matches($0, url) }
    }

    private static func isWebUrl(_ url: URL) -> Bool {
        ["http", "https"].contains(url.scheme?.lowercased())
    }

    func reload() { webView.reload() }

    func goBack() { webView.goBack() }

    func goForward() { webView.goForward() }

    func stopLoading() { webView.stopLoading() }

    func postMessage(_ data: String) {
        guard let argument = try? JSONEncoder().encode([data]) else { return }
        let arguments = String(decoding: argument, as: UTF8.self)
        webView.evaluateJavaScript("window.whisker._receive(...\(arguments))")
    }

    func evaluateJavascript(_ script: String) async throws -> String {
        let answer = Answer()
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                answer.continuation = continuation
                webView.evaluateJavaScript(script) { value, error in
                    answer.finish(Result { try Self.json(value, error) })
                }
            }
        } onCancel: {
            // The page may be stuck in the script.
            answer.finish(.failure(CancellationError()))
        }
    }

    private static func json(_ value: Any?, _ error: Error?) throws -> String {
        if let error {
            let exception = (error as NSError).userInfo["WKJavaScriptExceptionMessage"] as? String
            throw ModuleError.host(message: exception ?? error.localizedDescription)
        }
        guard let value else { return "null" }
        // `data` raises an Objective-C exception for what JSON does not have, such as a `Date`.
        guard JSONSerialization.isValidJSONObject([value]) else {
            throw ModuleError.host(message: "JSON has no form for the value of the script")
        }
        let data = try JSONSerialization.data(withJSONObject: value, options: .fragmentsAllowed)
        return String(decoding: data, as: UTF8.self)
    }

    func close() {
        progress = nil
        webView.stopLoading()
        webView.navigationDelegate = nil
        webView.configuration.userContentController.removeScriptMessageHandler(forName: "whisker")
        webView.configuration.userContentController.removeAllUserScripts()
    }
}

/// Finishes one call of `evaluateJavascript` once. Used on the main thread only.
private final class Answer: @unchecked Sendable {
    var continuation: CheckedContinuation<String, Error>?

    func finish(_ result: Result<String, Error>) {
        continuation?.resume(with: result)
        continuation = nil
    }
}

extension WebView: WKScriptMessageHandler {
    func userContentController(_: WKUserContentController, didReceive message: WKScriptMessage) {
        messageReceived(message.body as? String ?? "")
    }
}

extension WebView: WKNavigationDelegate {
    func webView(
        _ webView: WKWebView,
        decidePolicyFor action: WKNavigationAction,
        decisionHandler: @escaping (WKNavigationActionPolicy) -> Void
    ) {
        guard action.targetFrame?.isMainFrame == true else { return decisionHandler(.allow) }
        let url = action.request.url?.absoluteString ?? ""
        switch action.request.url?.scheme?.lowercased() {
        // Inline content, which no pattern of an origin matches.
        case "about", "data", "blob":
            return decisionHandler(.allow)
        case "http", "https":
            navigationRequested(url)
            decisionHandler(isAllowed(url) ? .allow : .cancel)
        // Files of the app, and schemes the web view cannot load. The app still hears of them:
        // this is how a login page returns to the app's own scheme.
        default:
            navigationRequested(url)
            decisionHandler(.cancel)
        }
    }

    func webView(_ webView: WKWebView, didStartProvisionalNavigation _: WKNavigation!) {
        loadStarted(webView.url?.absoluteString ?? "")
    }

    func webView(_ webView: WKWebView, didFinish _: WKNavigation!) {
        loadFinished(webView.url?.absoluteString ?? "")
    }

    func webView(_ webView: WKWebView, didFail _: WKNavigation!, withError error: Error) {
        fail(error)
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation _: WKNavigation!, withError error: Error) {
        fail(error)
    }

    private func fail(_ error: Error) {
        let error = error as NSError
        // Until a page has arrived, `webView.url` is the one before it.
        let url = error.userInfo[NSURLErrorFailingURLErrorKey] as? URL ?? webView.url
        failed(
            WebViewError(
                url: url?.absoluteString ?? "",
                code: Int64(error.code),
                description: error.localizedDescription))
    }
}
