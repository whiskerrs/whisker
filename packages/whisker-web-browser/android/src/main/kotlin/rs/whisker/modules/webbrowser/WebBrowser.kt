package rs.whisker.modules.webbrowser

import android.app.Activity
import android.app.Application
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.browser.customtabs.CustomTabsClient
import androidx.browser.customtabs.CustomTabsIntent
import androidx.core.util.Consumer
import kotlin.coroutines.resume
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import rs.whisker.module.ModuleContext
import rs.whisker.module.ModuleError

/**
 * On some devices the redirect's `onNewIntent` comes after `onResume`, so a
 * resumed Activity means a cancelled login only after this long.
 */
private const val REDIRECT_GRACE_MS = 300L

/** Tried in order when the default browser does not provide Custom Tabs. */
private val CHROME_PACKAGES = listOf(
    "com.android.chrome",
    "com.chrome.beta",
    "com.chrome.dev",
    "com.chrome.canary",
)

class WebBrowser(private val context: ModuleContext) : WebBrowserSpec() {
    override suspend fun open(url: String) {
        val activity = activity()
        launchCustomTab(activity, url)
        activity.application.awaitResume()
    }

    override suspend fun authenticate(
        url: String,
        redirectUrl: String,
        prefersEphemeral: Boolean,
    ): String? {
        if (!AuthRedirectPolicy.isValidRedirect(redirectUrl)) {
            throw ModuleError.Host("invalid redirect URL: $redirectUrl")
        }
        val activity = activity() as? ComponentActivity
            ?: throw ModuleError.Host("a login needs a ComponentActivity")
        val response = CompletableDeferred<String?>()
        val listener = Consumer<Intent> { intent ->
            val received = intent.dataString
            if (intent.action == Intent.ACTION_VIEW && received != null &&
                AuthRedirectPolicy.matches(redirectUrl, received)
            ) {
                response.complete(received)
            }
        }
        activity.addOnNewIntentListener(listener)
        try {
            return coroutineScope {
                launchCustomTab(activity, url)
                val cancelled = launch(start = CoroutineStart.UNDISPATCHED) {
                    activity.application.awaitResume()
                    delay(REDIRECT_GRACE_MS)
                    response.complete(null)
                }
                response.await().also { cancelled.cancel() }
            }
        } finally {
            activity.removeOnNewIntentListener(listener)
        }
    }

    override fun close() {}

    private fun activity(): Activity =
        context.currentActivity ?: throw ModuleError.Host("no Activity shows a Whisker view")
}

/**
 * Pins the intent to a Custom Tabs provider, because an unpinned one is a plain
 * `ACTION_VIEW` that a verified App Link or another browser can take out of the app.
 */
private fun launchCustomTab(context: Context, url: String) {
    val intent = CustomTabsIntent.Builder().build()
    CustomTabsClient.getPackageName(context, CHROME_PACKAGES)?.let {
        intent.intent.setPackage(it)
    }
    intent.launchUrl(context, Uri.parse(url))
}

/** Custom Tabs do not report that they closed, but an Activity of the app resumes. */
private suspend fun Application.awaitResume() = suspendCancellableCoroutine { continuation ->
    val callbacks = object : Application.ActivityLifecycleCallbacks {
        override fun onActivityResumed(activity: Activity) {
            unregisterActivityLifecycleCallbacks(this)
            if (continuation.isActive) continuation.resume(Unit)
        }

        override fun onActivityCreated(activity: Activity, state: Bundle?) {}
        override fun onActivityStarted(activity: Activity) {}
        override fun onActivityPaused(activity: Activity) {}
        override fun onActivityStopped(activity: Activity) {}
        override fun onActivitySaveInstanceState(activity: Activity, state: Bundle) {}
        override fun onActivityDestroyed(activity: Activity) {}
    }
    registerActivityLifecycleCallbacks(callbacks)
    continuation.invokeOnCancellation { unregisterActivityLifecycleCallbacks(callbacks) }
}
