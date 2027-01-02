package rs.whisker.modules.image

import android.widget.ImageView
import coil.dispose
import coil.load
import rs.whisker.module.ViewContext

class Image(context: ViewContext) : ImageSpec() {
    override val view = ImageView(context.context).apply { cropToPadding = true }

    private var src = ""
    private var headers = emptyMap<String, String>()
    private var stretched = false
    private var changed = false

    override fun setSrc(src: String) {
        if (src == this.src) return
        this.src = src
        changed = true
    }

    override fun setHeaders(headers: Map<String, String>) {
        if (headers == this.headers) return
        this.headers = headers
        changed = true
    }

    override fun setMode(mode: ImageMode) {
        view.scaleType = when (mode) {
            ImageMode.AspectFill -> ImageView.ScaleType.CENTER_CROP
            ImageMode.AspectFit -> ImageView.ScaleType.FIT_CENTER
            ImageMode.ScaleToFill -> ImageView.ScaleType.FIT_XY
            ImageMode.Center -> ImageView.ScaleType.CENTER
        }
        val stretched = mode == ImageMode.ScaleToFill
        if (stretched == this.stretched) return
        this.stretched = stretched
        changed = true
    }

    override fun propsApplied() {
        if (!changed) return
        changed = false
        if (src.isBlank()) {
            view.dispose()
            view.setImageDrawable(null)
            return
        }
        view.load(src) {
            // The drawable that fades in keeps the shape of the image.
            if (!stretched) crossfade(200)
            requestHeaders(src, headers)
            listener(
                onSuccess = { _, result ->
                    val drawable = result.drawable
                    loaded(
                        ImageSize(
                            drawable.intrinsicWidth.toDouble(),
                            drawable.intrinsicHeight.toDouble(),
                        )
                    )
                },
                onError = { _, result -> failed(result.throwable.message ?: "load failed") },
            )
        }
    }
}
