package rs.whisker.modules.image

import coil.Coil
import coil.request.ImageRequest
import rs.whisker.module.ModuleContext

class Prefetcher(context: ModuleContext) : PrefetcherSpec() {
    private val context = context.applicationContext

    override fun prefetch(urls: List<String>, headers: Map<String, String>) {
        val loader = Coil.imageLoader(context)
        for (url in urls) {
            loader.enqueue(
                ImageRequest.Builder(context).data(url).requestHeaders(url, headers).build()
            )
        }
    }

    override fun close() {}
}

/**
 * Adds the headers, and keeps the answer to them apart from other answers for the same URL, which
 * the caches do not do.
 */
internal fun ImageRequest.Builder.requestHeaders(url: String, headers: Map<String, String>) =
    apply {
        if (headers.isEmpty()) return@apply
        val key = headers.entries
            .sortedBy { it.key }
            .joinToString(";", prefix = "$url|") { "${it.key}=${it.value}" }
        memoryCacheKey(key)
        diskCacheKey(key)
        headers.forEach { (name, value) -> addHeader(name, value) }
    }
