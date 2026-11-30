package rs.whisker.modules.webbrowser

import java.net.URLDecoder
import java.util.Locale

/**
 * Decides whether an incoming deep link completes a pending auth session.
 *
 * Parsing follows the generic RFC 3986 component split (Appendix B), which
 * is also how `android.net.Uri` slices a string. Unlike `java.net.URI`, it
 * accepts every redirect form a custom scheme can take: scheme-only
 * (`myapp://`), opaque (`myapp:callback`) and authorities that are not valid
 * hostnames (`myapp://auth_cb/x`).
 */
internal object AuthRedirectPolicy {
    internal data class Parts(
        val scheme: String,
        /** Lowercased host part of the authority; `null` when there is no `//`. */
        val host: String?,
        /** Effective port, with the http/https defaults applied; -1 when absent. */
        val port: Int,
        val path: String,
        val query: String?,
        val fragment: String?,
    )

    private val COMPONENTS = Regex("^([^:/?#]+):(//([^/?#]*))?([^?#]*)(\\?([^#]*))?(#(.*))?$")
    private val SCHEME = Regex("^[A-Za-z][A-Za-z0-9+.-]*$")

    /** Splits [value] into comparable parts, or returns `null` when it can never match safely. */
    fun parse(value: String): Parts? {
        if (value.isEmpty() || value.any { it <= ' ' || it == '\\' || it.code == 0x7f }) return null
        val match = COMPONENTS.matchEntire(value) ?: return null
        val scheme = match.groupValues[1].takeIf(SCHEME::matches)?.lowercase(Locale.ROOT) ?: return null
        val authority = match.groups[3]?.value
        var host: String? = null
        var port = -1
        if (authority != null) {
            // Credentials in the authority are a classic spoofing vector.
            if ('@' in authority) return null
            val portStart = if (authority.startsWith('[')) {
                val close = authority.indexOf(']')
                if (close < 0) return null
                close + 1
            } else {
                authority.lastIndexOf(':').takeIf { it >= 0 } ?: authority.length
            }
            host = authority.substring(0, portStart).lowercase(Locale.ROOT)
            val rest = authority.substring(portStart)
            if (rest.isNotEmpty()) {
                if (rest[0] != ':') return null
                val digits = rest.substring(1)
                if (digits.isNotEmpty()) {
                    if (digits.length > 5 || !digits.all(Char::isDigit)) return null
                    port = digits.toInt()
                    if (port > 65535) return null
                }
            }
        }
        if (port < 0) port = when (scheme) {
            "https" -> 443
            "http" -> 80
            else -> -1
        }
        var path = match.groupValues[4]
        // `myapp://host` and `myapp://host/` name the same resource.
        if (host != null && path.isEmpty()) path = "/"
        return Parts(scheme, host, port, path, match.groups[6]?.value, match.groups[8]?.value)
    }

    private fun query(value: String?): Map<String, List<String>> =
        value?.takeIf { it.isNotEmpty() }?.split('&')?.map { part ->
            val pieces = part.split('=', limit = 2)
            URLDecoder.decode(pieces[0], "UTF-8") to URLDecoder.decode(pieces.getOrElse(1) { "" }, "UTF-8")
        }?.groupBy({ it.first }, { it.second }) ?: emptyMap()

    /** Whether [expected] can be used as a redirect target at all. */
    fun isValidRedirect(expected: String): Boolean =
        parse(expected)?.let { it.fragment == null } == true

    /**
     * `true` when [received] is a response for [expected]: same scheme,
     * authority, effective port and encoded path, carrying every fixed query
     * parameter of [expected] unchanged. Authenticity (state, PKCE) is the
     * caller's job.
     */
    fun matches(expected: String, received: String): Boolean = try {
        val redirect = parse(expected)
        val response = parse(received)
        redirect != null && response != null && redirect.fragment == null &&
            redirect.scheme == response.scheme &&
            redirect.host == response.host &&
            redirect.port == response.port &&
            redirect.path == response.path &&
            query(response.query).let { actual ->
                query(redirect.query).all { (key, values) -> actual[key] == values }
            }
    } catch (_: IllegalArgumentException) {
        false
    }
}
