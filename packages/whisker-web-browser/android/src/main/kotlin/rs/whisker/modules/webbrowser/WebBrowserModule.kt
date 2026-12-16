// `whisker-web-browser` Module (Android).
//
// Mirrors Expo's expo-web-browser: `openBrowser`/`openAuthSession`
// via Chrome Custom Tabs. Unlike iOS's ASWebAuthenticationSession,
// Custom Tabs has no built-in "session ended" callback, so:
//
//  * success — the OAuth redirect lands back in the app as a new
//    Intent, forwarded via `WhiskerAppContext.dispatchDeepLink`.
//    Requires `Config::url_scheme` so the redirect's scheme matches
//    a registered intent-filter.
//  * cancel — detected via `Application.ActivityLifecycleCallbacks`:
//    if the launching Activity resumes while a redirect is still
//    pending (i.e. `onNewIntent` never fired), the user dismissed
//    the Custom Tab without completing. Android's documented order
//    for a reused (singleTask) Activity is `onNewIntent()` then
//    `onResume()`, but that ordering is not reliable in practice on
//    every OEM/OS-version combination for a Custom Tabs redirect —
//    the same race AppAuth-Android and others work around. The
//    `onActivityResumed` check below is deferred a beat via
//    `Handler.postDelayed` so a same-event `onNewIntent` gets a
//    chance to resolve success (and null out `pendingRedirectPrefix`)
//    before the cancel check runs.

package rs.whisker.modules.webbrowser

import android.app.Activity
import android.app.Application
import android.content.Context
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import androidx.browser.customtabs.CustomTabsClient
import androidx.browser.customtabs.CustomTabsIntent
import rs.whisker.runtime.DeepLinkListener
import rs.whisker.runtime.Module
import rs.whisker.runtime.WhiskerModule
import rs.whisker.runtime.ModuleDefinition
import rs.whisker.runtime.WhiskerAppContext
import rs.whisker.runtime.WhiskerValue

/** How long to wait for a same-event `onNewIntent` before treating an
 *  `onActivityResumed` as a genuine user cancel. See the header
 *  comment above for why this exists. */
private const val CANCEL_CHECK_DELAY_MS = 300L

/** Chrome channels tried, in order, when the default browser does not
 *  provide Custom Tabs. */
private val CHROME_PACKAGES = listOf(
    "com.android.chrome",
    "com.chrome.beta",
    "com.chrome.dev",
    "com.chrome.canary",
)

/** Opens [url] in a Custom Tab.
 *
 *  Without an explicit package, `CustomTabsIntent.launchUrl` is a plain
 *  `ACTION_VIEW`, so the URL's default handler wins: a verified App Link
 *  (github.com → the GitHub app) or a browser without Custom Tabs support
 *  takes over and the page leaves the app. Pinning the intent to a
 *  Custom Tabs provider keeps it in-app — the default browser when it
 *  supports Custom Tabs, otherwise a Chrome channel. When no provider is
 *  installed the intent stays unpinned and Android picks a handler. */
private fun launchCustomTab(context: Context, url: String) {
    val intent = CustomTabsIntent.Builder().build()
    CustomTabsClient.getPackageName(context, CHROME_PACKAGES)?.let {
        intent.intent.setPackage(it)
    }
    intent.launchUrl(context, Uri.parse(url))
}


@WhiskerModule
class WebBrowserModule : Module() {
    private var pendingRedirectPrefix: String? = null
    private var deepLinkListener: DeepLinkListener? = null
    private var lifecycleCallbacks: Application.ActivityLifecycleCallbacks? = null
    private var launchingActivity: Activity? = null
    private val mainHandler = Handler(Looper.getMainLooper())

    override fun definition() = ModuleDefinition {
        Name("WebBrowser")
        Events("authSessionCompleted", "browserClosed")

        Function("openAuthSession") { args ->
            val url = args.getOrNull(0)?.asString()
            val redirectUrl = args.getOrNull(1)?.asString()
            val activity = appContext.currentActivity
            if (url != null && redirectUrl != null && activity != null) {
                startAuthSession(activity, url, redirectUrl)
            }
            WhiskerValue.Null
        }

        Function("dismissAuthSession") {
            resolveAuthSession(WhiskerValue.Map(mapOf("type" to WhiskerValue.Str("cancel"))))
            WhiskerValue.Null
        }

        Function("openBrowser") { args ->
            val url = args.getOrNull(0)?.asString()
            val activity = appContext.currentActivity
            if (url != null && activity != null) {
                launchCustomTab(activity, url)
            }
            WhiskerValue.Null
        }

        Function("dismissBrowser") {
            sendEvent("browserClosed", WhiskerValue.Map(mapOf("type" to WhiskerValue.Str("dismiss"))))
            WhiskerValue.Null
        }
    }

    private fun startAuthSession(activity: Activity, url: String, redirectUrl: String) {
        clearPending()
        // A redirect that can never match would leave the session pending
        // until the user closes the tab; fail fast instead.
        if (!AuthRedirectPolicy.isValidRedirect(redirectUrl)) {
            sendEvent(
                "authSessionCompleted",
                WhiskerValue.Map(
                    mapOf(
                        "type" to WhiskerValue.Str("error"),
                        "message" to WhiskerValue.Str("invalid redirect URL: $redirectUrl"),
                    )
                ),
            )
            return
        }
        pendingRedirectPrefix = redirectUrl
        launchingActivity = activity

        val listener = DeepLinkListener { receivedUrl ->
            if (pendingRedirectPrefix != null && AuthRedirectPolicy.matches(pendingRedirectPrefix!!, receivedUrl)) {
                resolveAuthSession(
                    WhiskerValue.Map(
                        mapOf("type" to WhiskerValue.Str("success"), "url" to WhiskerValue.Str(receivedUrl))
                    )
                )
            }
        }
        deepLinkListener = listener
        WhiskerAppContext.addDeepLinkListener(listener)

        val callbacks = object : Application.ActivityLifecycleCallbacks {
            override fun onActivityResumed(resumed: Activity) {
                if (resumed !== launchingActivity) return
                mainHandler.postDelayed({
                    if (pendingRedirectPrefix != null) {
                        resolveAuthSession(
                            WhiskerValue.Map(mapOf("type" to WhiskerValue.Str("cancel")))
                        )
                    }
                }, CANCEL_CHECK_DELAY_MS)
            }
            override fun onActivityCreated(a: Activity, b: Bundle?) {}
            override fun onActivityStarted(a: Activity) {}
            override fun onActivityPaused(a: Activity) {}
            override fun onActivityStopped(a: Activity) {}
            override fun onActivitySaveInstanceState(a: Activity, b: Bundle) {}
            override fun onActivityDestroyed(a: Activity) {}
        }
        lifecycleCallbacks = callbacks
        activity.application.registerActivityLifecycleCallbacks(callbacks)

        launchCustomTab(activity, url)
    }

    private fun resolveAuthSession(result: WhiskerValue) {
        if (pendingRedirectPrefix == null) return
        clearPending()
        sendEvent("authSessionCompleted", result)
    }

    private fun clearPending() {
        pendingRedirectPrefix = null
        deepLinkListener?.let { WhiskerAppContext.removeDeepLinkListener(it) }
        deepLinkListener = null
        lifecycleCallbacks?.let { launchingActivity?.application?.unregisterActivityLifecycleCallbacks(it) }
        lifecycleCallbacks = null
        launchingActivity = null
        // Drops a still-pending deferred cancel-check (see
        // `onActivityResumed`) so it can't fire against a *later*
        // session — its `pendingRedirectPrefix != null` guard alone
        // isn't enough once a new session has set a new prefix.
        mainHandler.removeCallbacksAndMessages(null)
    }
}
