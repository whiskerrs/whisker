package rs.whisker.runtime

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class DeepLinkPolicyTest {
    private val view = DeepLinkPolicy.ACTION_VIEW
    private val activity = "com.example.MainActivity"

    @Test fun acceptsViewIntentsTheActivityDeclared() {
        assertTrue(DeepLinkPolicy.accepts(view, "myapp://auth", activity, listOf(activity)))
        assertTrue(DeepLinkPolicy.accepts(view, "https://example.com/x", activity, listOf("com.example.Other", activity)))
    }

    @Test fun rejectsOtherActions() {
        assertFalse(DeepLinkPolicy.accepts("android.intent.action.SEND", "myapp://auth", activity, listOf(activity)))
        assertFalse(DeepLinkPolicy.accepts(null, "myapp://auth", activity, listOf(activity)))
    }

    @Test fun rejectsMissingData() {
        assertFalse(DeepLinkPolicy.accepts(view, null, activity, listOf(activity)))
        assertFalse(DeepLinkPolicy.accepts(view, "", activity, listOf(activity)))
    }

    @Test fun rejectsDataNoFilterOfTheReceiverDeclares() {
        assertFalse(DeepLinkPolicy.accepts(view, "other://auth", activity, emptyList()))
        assertFalse(DeepLinkPolicy.accepts(view, "myapp://auth", activity, listOf("com.example.Other")))
    }
}
