package rs.whisker.modules.webbrowser

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class AuthRedirectPolicyTest {
    private fun assertMatches(expected: String, received: String) =
        assertTrue("$expected should accept $received", AuthRedirectPolicy.matches(expected, received))

    private fun assertRejects(expected: String, received: String) =
        assertFalse("$expected should reject $received", AuthRedirectPolicy.matches(expected, received))

    @Test fun matchesHierarchicalRedirect() {
        val redirect = "myapp://auth/callback"
        assertMatches(redirect, redirect)
        assertMatches(redirect, "$redirect?code=ok&state=nonce")
        assertMatches(redirect, "MYAPP://AUTH/callback?code=ok")
        assertMatches(redirect, "$redirect#access_token=ok")
        for (url in listOf(
            "$redirect.evil?code=bad",
            "myapp://auth.evil/callback",
            "myapp://user@auth/callback",
            "myapp://auth/callback/extra",
            "myapp://auth/Callback",
            "other://auth/callback",
            "myapp://auth:99/callback",
        )) assertRejects(redirect, url)
    }

    @Test fun matchesSchemeOnlyRedirect() {
        assertMatches("myapp://", "myapp://")
        assertMatches("myapp://", "myapp://?code=ok")
        assertMatches("myapp://", "myapp:///?code=ok")
        assertRejects("myapp://", "myapp://evil?code=bad")
        assertRejects("myapp://", "myapp://path/x?code=bad")
        assertRejects("myapp://", "myapp:?code=bad")
    }

    @Test fun matchesOpaqueRedirect() {
        assertMatches("myapp:callback", "myapp:callback")
        assertMatches("myapp:callback", "myapp:callback?code=ok")
        assertRejects("myapp:callback", "myapp:callbackX?code=bad")
        assertRejects("myapp:callback", "myapp://callback?code=bad")
        assertRejects("myapp:callback", "myapp:/callback?code=bad")
    }

    @Test fun matchesAuthorityThatIsNotAHostname() {
        assertMatches("myapp://auth_cb/x", "myapp://auth_cb/x?code=ok")
        assertMatches("myapp://auth_cb/x", "myapp://AUTH_CB/x?code=ok")
        assertRejects("myapp://auth_cb/x", "myapp://auth_cb.evil/x?code=bad")
        assertRejects("myapp://auth_cb/x", "myapp://user@auth_cb/x?code=bad")
        assertRejects("myapp://auth_cb/x", "myapp://auth_cb/y?code=bad")
    }

    @Test fun appliesDefaultPortsAndFixedQueryParameters() {
        assertMatches("https://example.com/cb", "https://EXAMPLE.com:443/cb?code=ok")
        assertRejects("https://example.com/cb", "https://example.com:8443/cb?code=bad")
        assertMatches("https://example.com/cb?fixed=1", "https://example.com/cb?code=ok&fixed=1")
        assertRejects("https://example.com/cb?fixed=1", "https://example.com/cb?fixed=2&code=bad")
        assertRejects("https://example.com/cb?fixed=1", "https://example.com/cb?fixed=1&fixed=2")
        assertRejects("https://example.com/cb?fixed=1", "https://example.com/cb?code=bad")
    }

    @Test fun rejectsMalformedValues() {
        assertRejects("myapp://auth/callback#fixed", "myapp://auth/callback#fixed")
        assertRejects("myapp://auth/callback", "myapp://auth/callback?code=%zz")
        assertRejects("myapp://auth/callback", "myapp://auth\\@evil/callback")
        assertRejects("myapp://auth/callback", "myapp://auth/call back")
        assertRejects("myapp://auth/callback", "myapp://auth:99999/callback")
        assertRejects("1app://auth/callback", "1app://auth/callback")
    }

    @Test fun validatesRedirectTargets() {
        for (redirect in listOf("myapp://", "myapp:callback", "myapp://auth_cb/x", "https://example.com/cb")) {
            assertTrue(redirect, AuthRedirectPolicy.isValidRedirect(redirect))
        }
        for (redirect in listOf("", "callback", "myapp://auth/cb#x", "my app://cb", "myapp://user@auth/cb")) {
            assertFalse(redirect, AuthRedirectPolicy.isValidRedirect(redirect))
        }
    }
}
