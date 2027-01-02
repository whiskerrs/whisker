package rs.whisker.modules.svg

import android.content.Context
import android.graphics.Canvas
import android.util.Log
import android.view.View
import java.nio.ByteBuffer
import rs.whisker.module.ViewContext

class SvgView(context: ViewContext) : SvgViewSpec() {
    override val view = DrawingView(context.context)

    override fun setDisplayList(displayList: ByteBuffer) {
        view.displayList = ByteArray(displayList.remaining()).also(displayList::get)
    }

    override fun setColor(color: String) {
        view.tintArgb = parseCssColor(color)
    }
}

class DrawingView(context: Context) : View(context) {

    var displayList = ByteArray(0)
        set(value) { field = value; invalidate() }

    var tintArgb = 0xFF000000.toInt()
        set(value) { field = value; invalidate() }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        // whisker-router mounts every Switch branch `display:none` before
        // toggling visibility, so the view is first laid out at 0x0 and
        // only sized once the branch is shown — without this repaint, a
        // glyph set while hidden never paints at the real size (#306).
        invalidate()
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        if (displayList.isEmpty() || width <= 0 || height <= 0) return
        val visitor = CanvasVisitor(
            canvas = canvas,
            tintArgb = tintArgb,
            viewWidth = width.toFloat(),
            viewHeight = height.toFloat(),
        )
        try {
            dlReplay(displayList, visitor)
        } catch (e: DLReplayError) {
            // Fail closed by drawing nothing: the framework doesn't
            // propagate a throw out of onDraw, and the Rust producer's
            // contract is that the bytes are well-formed — a violation is a
            // Whisker-side bug to diagnose, not a reason to kill the host.
            Log.w("WhiskerSvg", "replay failed: ${e.message}")
        }
    }
}

/**
 * Best-effort CSS colour parser. Supports `#RGB`, `#RRGGBB`,
 * `#RRGGBBAA`, `rgb(…)`, `rgba(…)`, plus the small named colours the
 * Rust compiler accepts. Returns the resolved ARGB int, or falls back
 * to opaque black on parse failure.
 */
private fun parseCssColor(raw: String): Int {
    val s = raw.trim()
    parseRgbFunction(s)?.let { return it }
    if (s.startsWith("#")) {
        val hex = s.substring(1)
        when (hex.length) {
            3 -> {
                val r = hex[0].digitToIntOrNull(16) ?: return 0xFF000000.toInt()
                val g = hex[1].digitToIntOrNull(16) ?: return 0xFF000000.toInt()
                val b = hex[2].digitToIntOrNull(16) ?: return 0xFF000000.toInt()
                return ((0xFF shl 24)
                    or ((r * 17) shl 16)
                    or ((g * 17) shl 8)
                    or (b * 17))
            }
            6 -> {
                val n = hex.toLongOrNull(16) ?: return 0xFF000000.toInt()
                return (0xFF000000.toInt()) or n.toInt()
            }
            8 -> {
                val n = hex.toLongOrNull(16) ?: return 0xFF000000.toInt()
                val r = ((n ushr 24) and 0xFF).toInt()
                val g = ((n ushr 16) and 0xFF).toInt()
                val b = ((n ushr 8) and 0xFF).toInt()
                val a = (n and 0xFF).toInt()
                return (a shl 24) or (r shl 16) or (g shl 8) or b
            }
        }
    }
    return when (s.lowercase()) {
        "black" -> 0xFF000000.toInt()
        "white" -> 0xFFFFFFFF.toInt()
        "red" -> 0xFFFF0000.toInt()
        "green" -> 0xFF008000.toInt()
        "blue" -> 0xFF0000FF.toInt()
        "transparent" -> 0x00000000
        else -> 0xFF000000.toInt()
    }
}

/**
 * Parses `rgb(r, g, b)` / `rgba(r, g, b, a)`, which is what
 * `whisker-css`'s `Color::to_css_string()` emits for every
 * non-hex-literal, non-named colour. Without this branch they fall
 * through to the opaque-black fallback and the app's intended colour is
 * silently discarded.
 */
private fun parseRgbFunction(s: String): Int? {
    val isRgba = s.startsWith("rgba(")
    if (!isRgba && !s.startsWith("rgb(")) return null
    if (!s.endsWith(")")) return null
    val inner = s.substring(if (isRgba) 5 else 4, s.length - 1)
    val parts = inner.split(",").map { it.trim() }
    if (parts.size != if (isRgba) 4 else 3) return null
    val r = parts[0].toDoubleOrNull() ?: return null
    val g = parts[1].toDoubleOrNull() ?: return null
    val b = parts[2].toDoubleOrNull() ?: return null
    val a = if (isRgba) (parts[3].toDoubleOrNull() ?: 1.0) else 1.0
    return ((a * 255).toInt() and 0xFF shl 24) or
        (r.toInt() and 0xFF shl 16) or
        (g.toInt() and 0xFF shl 8) or
        (b.toInt() and 0xFF)
}
