package rs.whisker.security

import android.test.InstrumentationTestCase
import android.webkit.WebSettings
import rs.whisker.module.ViewContext
import rs.whisker.modules.webview.WebView

/** Verify the production WebView denies cleartext subresources on HTTPS pages. */
class MixedContentTest : InstrumentationTestCase() {
    fun testMixedContentIsNeverAllowed() {
        instrumentation.runOnMainSync {
            val web = WebView(ViewContext(instrumentation.targetContext))
            assertEquals(WebSettings.MIXED_CONTENT_NEVER_ALLOW, web.view.settings.mixedContentMode)
            web.close()
        }
    }
}
