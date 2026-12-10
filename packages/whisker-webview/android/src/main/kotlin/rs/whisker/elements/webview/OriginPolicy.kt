package rs.whisker.elements.webview

import java.net.IDN
import java.net.URI
import java.util.Locale

internal object OriginPolicy {
    private class Rule(val uri: URI, val wildcard: Boolean)

    private fun parse(value: String): URI? = try {
        if (value.any { it <= ' ' || it == '\\' || it.code >= 127 }) null
        else URI(value).takeIf {
            it.scheme?.lowercase(Locale.ROOT) in setOf("http", "https") &&
                !it.host.isNullOrEmpty() && it.rawUserInfo == null &&
                !it.host.endsWith(".") && it.port in -1..65535
        }
    } catch (_: Exception) { null }

    private fun port(uri: URI): Int = if (uri.port >= 0) uri.port
        else if (uri.scheme.equals("https", ignoreCase = true)) 443 else 80

    private fun parseRule(pattern: String): Rule? {
        val wildcard = pattern.contains("://*")
        val expanded = pattern.replace("://*.", "://whisker-wildcard.")
            .replace("://*", "://whisker-any")
        if ('*' in expanded) return null
        val uri = parse(expanded) ?: return null
        if (uri.rawPath !in listOf("", "/") || uri.rawQuery != null || uri.rawFragment != null) return null
        val host = uri.host.lowercase(Locale.ROOT)
        if (wildcard && host != "whisker-any" && !host.startsWith("whisker-wildcard.")) return null
        return Rule(uri, wildcard)
    }

    /** Whether [pattern] can match anything; path, query or mid-host wildcards never do. */
    fun isUsable(pattern: String): Boolean = parseRule(pattern) != null

    fun matches(pattern: String, url: String): Boolean {
        val candidate = parse(url) ?: return false
        val parsed = parseRule(pattern) ?: return false
        val rule = parsed.uri
        val wildcard = parsed.wildcard
        if (!candidate.scheme.equals(rule.scheme, ignoreCase = true)) return false
        if ((!wildcard || rule.host != "whisker-any" || rule.port >= 0) && port(candidate) != port(rule)) return false
        val host = candidate.host.lowercase(Locale.ROOT)
        val allowed = rule.host.lowercase(Locale.ROOT)
        return when {
            wildcard && allowed == "whisker-any" -> true
            wildcard && allowed.startsWith("whisker-wildcard.") -> {
                val suffix = allowed.removePrefix("whisker-wildcard")
                host.endsWith(suffix) && host.length > suffix.length
            }
            wildcard -> false
            else -> host == allowed
        }
    }

    /** Encode a raw `url` prop as WebView requests it (punycode host, percent-encoded non-ASCII and spaces); other invalid input stays invalid. */
    fun normalize(url: String): String {
        val schemeEnd = url.indexOf("://")
        if (schemeEnd < 0) return url
        val authorityStart = schemeEnd + 3
        val authorityEnd = url.indexOfAny(charArrayOf('/', '?', '#'), authorityStart)
            .let { if (it < 0) url.length else it }
        var authority = url.substring(authorityStart, authorityEnd)
        if (authority.any { it.code >= 128 }) {
            authority = try {
                IDN.toASCII(authority, IDN.ALLOW_UNASSIGNED)
            } catch (_: Exception) {
                return url
            }
        }
        val rest = StringBuilder()
        for (byte in url.substring(authorityEnd).toByteArray(Charsets.UTF_8)) {
            val b = byte.toInt() and 0xFF
            if (b == 0x20 || b >= 0x80) {
                rest.append('%').append(HEX[b shr 4]).append(HEX[b and 0xF])
            } else {
                rest.append(b.toChar())
            }
        }
        return url.substring(0, authorityStart) + authority + rest
    }

    private const val HEX = "0123456789ABCDEF"
}
