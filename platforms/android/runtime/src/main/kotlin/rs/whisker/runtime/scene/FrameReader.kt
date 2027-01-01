package rs.whisker.runtime.scene

import java.nio.ByteBuffer
import rs.whisker.runtime.WhiskerFontFeature
import rs.whisker.runtime.WhiskerFontOpticalSizing
import rs.whisker.runtime.WhiskerFontStyle
import rs.whisker.runtime.WhiskerFontVariation
import rs.whisker.runtime.WhiskerParagraph
import rs.whisker.runtime.WhiskerTextAlignment
import rs.whisker.runtime.WhiskerTextContent
import rs.whisker.runtime.WhiskerTextDecoration
import rs.whisker.runtime.WhiskerTextDecorationLine
import rs.whisker.runtime.WhiskerTextDecorationStyle
import rs.whisker.runtime.WhiskerTextDirection
import rs.whisker.runtime.WhiskerTextIndent
import rs.whisker.runtime.WhiskerTextOverflow
import rs.whisker.runtime.WhiskerTextShadow
import rs.whisker.runtime.WhiskerTextWordBreak
import rs.whisker.runtime.WhiskerValue
import rs.whisker.runtime.bridge.MobileAbi
import rs.whisker.runtime.paint.HostBackgroundBox
import rs.whisker.runtime.paint.HostBackgroundGeometry
import rs.whisker.runtime.paint.HostBackgroundLayer
import rs.whisker.runtime.paint.HostBackgroundRepeat
import rs.whisker.runtime.paint.HostBackgroundSize
import rs.whisker.runtime.paint.HostBoxPaint
import rs.whisker.runtime.paint.HostBoxShadow
import rs.whisker.runtime.paint.HostCircleClipPath
import rs.whisker.runtime.paint.HostClipPath
import rs.whisker.runtime.paint.HostClipReferenceBox
import rs.whisker.runtime.paint.HostConicGradient
import rs.whisker.runtime.paint.HostEllipseClipPath
import rs.whisker.runtime.paint.HostGradientStop
import rs.whisker.runtime.paint.HostInsetClipPath
import rs.whisker.runtime.paint.HostLinearGradient
import rs.whisker.runtime.paint.HostPaintCoordinate
import rs.whisker.runtime.paint.HostPathClipPath
import rs.whisker.runtime.paint.HostPathCommand
import rs.whisker.runtime.paint.HostRadialGradient
import rs.whisker.runtime.paint.HostRasterResourceStore
import rs.whisker.runtime.paint.parseNamedColor

/**
 * Reads the operations that `frame_bytes.rs` writes.
 *
 * They are copied into one array that lives on, because ART reads an array much faster than a
 * direct buffer and creates a String only from an array.
 */
internal class FrameReader(private val rasterResources: HostRasterResourceStore) {
    private var bytes = ByteArray(4096)
    private var offset = 0
    private var end = 0

    /** What every length is multiplied by. */
    var density = 1f

    val hasMore: Boolean get() = offset < end

    /** Takes [length] bytes from the position of [source]. */
    fun fill(source: ByteBuffer, length: Int) {
        if (length > bytes.size) bytes = ByteArray(maxOf(length, bytes.size * 2))
        source.get(bytes, 0, length)
        offset = 0
        end = length
    }

    fun bool(): Boolean = bytes[offset++] != 0.toByte()

    fun int(): Int {
        val bytes = bytes
        val at = offset
        offset = at + 4
        return (bytes[at].toInt() and 0xff) or
            ((bytes[at + 1].toInt() and 0xff) shl 8) or
            ((bytes[at + 2].toInt() and 0xff) shl 16) or
            (bytes[at + 3].toInt() shl 24)
    }

    fun long(): Long = (int().toLong() and 0xffffffffL) or (int().toLong() shl 32)

    fun float(): Float = Float.fromBits(int())

    fun text(): String {
        val length = int()
        offset += length
        return String(bytes, offset - length, length, Charsets.UTF_8)
    }

    inline fun <T> list(item: () -> T): List<T> {
        val count = int()
        if (count == 0) return emptyList()
        return ArrayList<T>(count).apply { repeat(count) { add(item()) } }
    }

    inline fun <T : Any> optional(value: () -> T): T? = if (bool()) value() else null

    fun color(): Int {
        if (!bool()) return parseNamedColor(text())
        val rgb = int()
        return ((float() * 255f).toInt().coerceIn(0, 255) shl 24) or rgb
    }

    private fun length() = HostPaintCoordinate(float() * density, float())

    private fun lengths() = listOf(length(), length(), length(), length())

    fun floats(count: Int) = FloatArray(count) { float() }

    fun boxPaint() = HostBoxPaint(
        background = color(),
        borderWidths = floats(8),
        borderColors = IntArray(4) { color() },
        borderStyles = IntArray(4) { int() },
        radii = floats(16),
    )

    fun boxShadow() = HostBoxShadow(
        offsetX = float() * density,
        offsetY = float() * density,
        blurRadius = float() * density,
        spreadRadius = float() * density,
        color = color(),
        inset = bool(),
    )

    private fun stops() = list {
        HostGradientStop(color = color(), length = float() * density, fraction = float())
    }

    /** Returns `null` when the store no longer has the image of the layer. */
    fun backgroundLayer(): HostBackgroundLayer? = when (val kind = int()) {
        MobileAbi.BACKGROUND_RESOURCE -> {
            val bitmap = rasterResources.resolve(long())
            val geometry = backgroundGeometry()
            bitmap?.let {
                HostBackgroundLayer(
                    linearGradient = null,
                    rasterBitmap = it,
                    intrinsicWidth = it.width * density,
                    intrinsicHeight = it.height * density,
                    geometry = geometry,
                )
            }
        }
        MobileAbi.BACKGROUND_LINEAR -> HostBackgroundLayer(
            linearGradient = HostLinearGradient(float(), stops()),
            geometry = backgroundGeometry(),
        )
        MobileAbi.BACKGROUND_RADIAL -> HostBackgroundLayer(
            linearGradient = null,
            radialGradient = HostRadialGradient(length(), length(), length(), length(), stops()),
            geometry = backgroundGeometry(),
        )
        MobileAbi.BACKGROUND_CONIC -> HostBackgroundLayer(
            linearGradient = null,
            conicGradient = HostConicGradient(float(), length(), length(), stops()),
            geometry = backgroundGeometry(),
        )
        else -> error("unknown background image $kind")
    }

    private fun backgroundGeometry(): HostBackgroundGeometry {
        val positionX = length()
        val positionY = length()
        val size = int()
        val width = optional(::length)
        val height = optional(::length)
        return HostBackgroundGeometry(
            positionX = positionX,
            positionY = positionY,
            sizeWidth = width,
            sizeHeight = height,
            size = when {
                size == MobileAbi.BACKGROUND_SIZE_COVER -> HostBackgroundSize.Cover
                size == MobileAbi.BACKGROUND_SIZE_CONTAIN -> HostBackgroundSize.Contain
                width != null && height != null -> HostBackgroundSize.Explicit
                width != null -> HostBackgroundSize.Width
                height != null -> HostBackgroundSize.Height
                else -> HostBackgroundSize.Auto
            },
            repeatX = backgroundRepeat(),
            repeatY = backgroundRepeat(),
            origin = backgroundBox(),
            clip = backgroundBox(),
        )
    }

    private fun backgroundRepeat() = when (int()) {
        MobileAbi.BACKGROUND_REPEAT_REPEAT -> HostBackgroundRepeat.Repeat
        MobileAbi.BACKGROUND_REPEAT_NO_REPEAT -> HostBackgroundRepeat.NoRepeat
        MobileAbi.BACKGROUND_REPEAT_SPACE -> HostBackgroundRepeat.Space
        else -> HostBackgroundRepeat.Round
    }

    private fun backgroundBox() = when (int()) {
        MobileAbi.BACKGROUND_BOX_BORDER -> HostBackgroundBox.Border
        MobileAbi.BACKGROUND_BOX_PADDING -> HostBackgroundBox.Padding
        MobileAbi.BACKGROUND_BOX_CONTENT -> HostBackgroundBox.Content
        else -> HostBackgroundBox.BorderArea
    }

    fun clipPath(): HostClipPath {
        val box = when (int()) {
            MobileAbi.BACKGROUND_BOX_PADDING -> HostClipReferenceBox.Padding
            MobileAbi.BACKGROUND_BOX_CONTENT -> HostClipReferenceBox.Content
            else -> HostClipReferenceBox.Border
        }
        return when (val shape = int()) {
            MobileAbi.CLIP_SHAPE_INSET -> HostInsetClipPath(box, lengths(), lengths(), lengths())
            MobileAbi.CLIP_SHAPE_CIRCLE -> HostCircleClipPath(box, length(), length(), length())
            MobileAbi.CLIP_SHAPE_ELLIPSE ->
                HostEllipseClipPath(box, length(), length(), length(), length())
            MobileAbi.CLIP_SHAPE_PATH -> HostPathClipPath(
                referenceBox = box,
                evenOdd = bool(),
                commands = list {
                    val kind = int()
                    val lengths = when (kind) {
                        MobileAbi.PATH_MOVE_TO, MobileAbi.PATH_LINE_TO -> 2
                        MobileAbi.PATH_QUADRATIC_TO -> 4
                        MobileAbi.PATH_CUBIC_TO -> 6
                        else -> 0
                    }
                    HostPathCommand(kind, List(lengths) { length() })
                },
            )
            else -> error("unknown clip shape $shape")
        }
    }

    private fun fontTag(): String {
        offset += 4
        return String(bytes, offset - 4, 4, Charsets.ISO_8859_1)
    }

    fun textContent(): WhiskerTextContent = text().let { value ->
        style(value).let { style ->
            val wrap = bool()
            val wordBreak = WhiskerTextWordBreak.entries[int()]
            val overflow =
                if (bool()) WhiskerTextOverflow.ELLIPSIS else WhiskerTextOverflow.CLIP
            style.copy(
                wrap = wrap,
                wordBreak = wordBreak,
                overflow = overflow,
                maxLines = int(),
                indent = WhiskerTextIndent(logicalPixels = float(), percentage = float()),
                preparedContent = long(),
                paragraph = optional(::value)?.let { WhiskerParagraph.decode(it, value) },
            )
        }
    }

    /** What `OP_TEXT` and `OP_TEXT_STYLE` both hold. */
    fun style(value: String = ""): WhiskerTextContent {
        val families = list(::text)
        val fontSize = float()
        val fontWeight = int()
        val fontStyle = WhiskerFontStyle.entries[int()]
        val lineHeight = float()
        val letterSpacing = float()
        val features = list { WhiskerFontFeature(fontTag(), int().toLong() and 0xffffffffL) }
        val variations = list { WhiskerFontVariation(fontTag(), float()) }
        val opticalSizing =
            if (bool()) WhiskerFontOpticalSizing.AUTO else WhiskerFontOpticalSizing.NONE
        val direction = WhiskerTextDirection.entries[int()]
        val alignment = WhiskerTextAlignment.entries[int()]
        val color = color()
        val lines = int()
        val decoration = if (lines == 0) null else WhiskerTextDecoration(
            line = if (lines and 1 != 0) {
                WhiskerTextDecorationLine.UNDERLINE
            } else {
                WhiskerTextDecorationLine.LINE_THROUGH
            },
            style = WhiskerTextDecorationStyle.entries[int()],
            color = color(),
        )
        return WhiskerTextContent(
            value = value,
            fontFamilies = families,
            fontSize = fontSize,
            fontWeight = fontWeight,
            fontStyle = fontStyle,
            lineHeight = lineHeight.takeIf { it > 0f },
            letterSpacing = letterSpacing,
            fontFeatures = features,
            fontVariations = variations,
            fontOpticalSizing = opticalSizing,
            color = color,
            direction = direction,
            alignment = alignment,
            decoration = decoration,
            shadow = optional {
                WhiskerTextShadow(
                    offsetX = float(),
                    offsetY = float(),
                    blurRadius = float(),
                    color = color(),
                )
            },
        )
    }

    fun accessibility() = HostAccessibility(
        label = optional(::text),
        hint = optional(::text),
        role = optional(::text),
        identifier = optional(::text),
        hidden = bool(),
        modal = bool(),
        disabled = optional(::bool),
        selected = optional(::bool),
        checked = optional(::text),
        expanded = optional(::bool),
    )

    fun value(): WhiskerValue {
        offset += 4
        return tagged()
    }

    private fun tagged(): WhiskerValue = when (val tag = bytes[offset++].toInt()) {
        0 -> WhiskerValue.Null
        1 -> WhiskerValue.Bool(bool())
        2 -> WhiskerValue.Int(long())
        3 -> WhiskerValue.Float(Double.fromBits(long()))
        4 -> WhiskerValue.Str(text())
        5 -> {
            val length = int()
            offset += length
            WhiskerValue.Bytes(bytes.copyOfRange(offset - length, offset))
        }
        6 -> WhiskerValue.Array(list(::tagged))
        7 -> {
            val count = int()
            val fields = LinkedHashMap<String, WhiskerValue>(count * 2)
            repeat(count) { fields[text()] = tagged() }
            WhiskerValue.Map(fields)
        }
        8 -> WhiskerValue.Err(text())
        else -> error("unknown value $tag")
    }
}
