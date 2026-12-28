package rs.whisker.modules.webview

import android.annotation.SuppressLint
import android.graphics.Bitmap
import android.util.Log
import android.view.MotionEvent
import android.webkit.JavascriptInterface
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebSettings
import android.webkit.WebViewClient
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import java.util.Locale
import kotlin.coroutines.resume
import kotlinx.coroutines.suspendCancellableCoroutine
import org.json.JSONObject
import rs.whisker.module.ViewContext

class WebView(context: ViewContext) : WebViewSpec() {
    private var url = ""
    private var html = ""
    private var originWhitelist = emptyList<String>()

    /** The `url` on screen. A link in the page does not change it. */
    private var loadedUrl: String? = null
    private var loadedHtml: String? = null
    private var rejectedUrl: String? = null

    override val view = android.webkit.WebView(context.context).apply {
        settings.domStorageEnabled = true
        // A page must not read files of the app. Below API 30 the default allows it.
        settings.allowFileAccess = false
        settings.allowContentAccess = false
        settings.mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
        addJavascriptInterface(Bridge(), BRIDGE)
        val startsWithDocument = WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)
        if (startsWithDocument) WebViewCompat.addDocumentStartJavaScript(this, SHIM, setOf("*"))
        webViewClient = Client(!startsWithDocument)
        webChromeClient = object : WebChromeClient() {
            override fun onProgressChanged(view: android.webkit.WebView, newProgress: Int) =
                progressed(newProgress / 100f)
        }
    }

    private inner class Bridge {
        // Runs on a thread of the web view.
        @JavascriptInterface
        fun postMessage(data: String) = messageReceived(data)
    }

    private inner class Client(private val injectsShim: Boolean) : WebViewClient() {
        override fun onPageStarted(view: android.webkit.WebView, url: String?, favicon: Bitmap?) {
            if (injectsShim) view.evaluateJavascript(SHIM, null)
            loadStarted(url.orEmpty())
        }

        override fun onPageFinished(view: android.webkit.WebView, url: String?) = loadFinished(url.orEmpty())

        override fun onReceivedError(
            view: android.webkit.WebView,
            request: WebResourceRequest,
            error: WebResourceError,
        ) {
            if (!request.isForMainFrame) return
            failed(
                WebViewError(request.url.toString(), error.errorCode.toLong(), error.description.toString()),
            )
        }

        // The overload with a `WebResourceRequest` calls this one, and API 21 to 23 only have this.
        @Deprecated("Deprecated in Java")
        override fun shouldOverrideUrlLoading(view: android.webkit.WebView, url: String): Boolean {
            // Also when it is blocked: this is how a login page returns to the app's own scheme.
            navigationRequested(url)
            return !isAllowed(url)
        }
    }

    override fun setUrl(url: String) {
        this.url = url
    }

    override fun setHtml(html: String) {
        this.html = html
    }

    override fun setUserAgent(userAgent: String) {
        view.settings.userAgentString = userAgent.ifEmpty { null }
    }

    @SuppressLint("SetJavaScriptEnabled")
    override fun setJavascriptEnabled(enabled: Boolean) {
        view.settings.javaScriptEnabled = enabled
    }

    @SuppressLint("ClickableViewAccessibility")
    override fun setScrollEnabled(enabled: Boolean) {
        view.isVerticalScrollBarEnabled = enabled
        view.isHorizontalScrollBarEnabled = enabled
        // Taking only the moves keeps links working.
        view.setOnTouchListener(
            if (enabled) null else { _, event -> event.action == MotionEvent.ACTION_MOVE },
        )
    }

    override fun setOriginWhitelist(origins: List<String>) {
        for (origin in origins.filterNot(OriginPolicy::isUsable)) {
            Log.w(
                "WhiskerWebView",
                "origin_whitelist pattern \"$origin\" never matches; use scheme://host[:port] or scheme://*.host",
            )
        }
        originWhitelist = origins
    }

    /** Loads after every setting has arrived. */
    override fun propsApplied() {
        if (url.isEmpty()) {
            rejectedUrl = null
            return showHtml()
        }
        if (url == loadedUrl) {
            rejectedUrl = null
            return
        }
        // `loadUrl` does not ask `shouldOverrideUrlLoading`.
        if (isWebUrl(url) && !isAllowed(OriginPolicy.normalize(url))) {
            if (url != rejectedUrl) {
                rejectedUrl = url
                navigationRequested(url)
            }
            if (loadedUrl == null) showHtml()
            return
        }
        rejectedUrl = null
        loadedHtml = null
        loadedUrl = url
        view.loadUrl(url)
    }

    private fun showHtml() {
        if (html == loadedHtml) return
        loadedUrl = null
        loadedHtml = html
        if (html.isEmpty()) {
            view.loadUrl("about:blank")
        } else {
            view.loadDataWithBaseURL(null, html, "text/html", "utf-8", null)
        }
    }

    private fun isAllowed(url: String) = originWhitelist.any { OriginPolicy.matches(it, url) }

    /** Chromium ignores whitespace around a URL, and tabs and line breaks inside it. */
    private fun isWebUrl(url: String): Boolean {
        val scheme = url.trim { it <= ' ' }.filterNot { it in "\t\n\r" }.substringBefore(':', "")
        return scheme.lowercase(Locale.ROOT) in listOf("http", "https")
    }

    override fun reload() = view.reload()

    override fun goBack() {
        if (view.canGoBack()) view.goBack()
    }

    override fun goForward() {
        if (view.canGoForward()) view.goForward()
    }

    override fun stopLoading() = view.stopLoading()

    override fun postMessage(data: String) =
        view.evaluateJavascript("window.whisker._receive(${JSONObject.quote(data)})", null)

    override suspend fun evaluateJavascript(script: String): String =
        suspendCancellableCoroutine { continuation ->
            view.evaluateJavascript(script) { continuation.resume(it ?: "null") }
        }

    override fun close() {
        view.stopLoading()
        view.removeJavascriptInterface(BRIDGE)
        view.destroy()
    }

    private companion object {
        const val BRIDGE = "__whisker_android"

        const val SHIM = """
(function() {
  if (!window.whisker) { window.whisker = {}; }
  window.whisker.postMessage = function(data) {
    var s = (typeof data === 'string') ? data : JSON.stringify(data);
    window.__whisker_android.postMessage(s);
  };
  window.whisker._receive = function(data) {
    if (typeof window.whisker.onMessage === 'function') {
      window.whisker.onMessage(data);
    }
  };
})();
"""
    }
}
