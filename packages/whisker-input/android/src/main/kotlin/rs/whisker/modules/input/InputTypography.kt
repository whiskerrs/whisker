package rs.whisker.modules.input

import android.graphics.Paint
import android.graphics.Typeface
import android.os.Build
import android.text.Layout
import android.text.SpannableString
import android.text.StaticLayout
import android.text.TextPaint
import android.util.TypedValue
import android.widget.EditText
import kotlin.math.ceil
import rs.whisker.module.MeasureSpace
import rs.whisker.module.Size

/** The text style of a field, with sizes in dp. */
internal data class InputTypography(
    val fontFamily: String? = null,
    val fontSize: Double = 14.0,
    val fontWeight: Int = 400,
    val fontStyle: FontStyle = FontStyle.Normal,
    val lineHeight: Double? = null,
    val letterSpacing: Double = 0.0,
) {
    private val typeface: Typeface
        get() {
            val base = Typeface.create(fontFamily, Typeface.NORMAL)
            val italic = fontStyle != FontStyle.Normal
            return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
                Typeface.create(base, fontWeight.coerceIn(1, 1000), italic)
            } else {
                val bold = if (fontWeight >= 600) Typeface.BOLD else 0
                Typeface.create(base, bold or (if (italic) Typeface.ITALIC else 0))
            }
        }

    /** In ems, as Android expects it. */
    private val spacing: Float get() = (letterSpacing / fontSize).toFloat()

    private fun lineBox(paint: TextPaint, scale: Double): InputLineBox? =
        InputLineBox.of(paint, lineHeight?.let { pixels(it, scale) })

    /** Returns the line box that the text has to carry. */
    fun applyTo(field: EditText): InputLineBox? {
        val scale = field.resources.displayMetrics.density.toDouble()
        field.setTextSize(TypedValue.COMPLEX_UNIT_PX, pixels(fontSize, scale))
        field.typeface = typeface
        field.letterSpacing = spacing
        field.includeFontPadding = false
        field.breakStrategy = Layout.BREAK_STRATEGY_SIMPLE
        field.hyphenationFrequency = Layout.HYPHENATION_FREQUENCY_NONE
        // InputLineHeightSpan applies the line height instead.
        field.setLineSpacing(0f, 1f)
        // `measure` uses the same setting.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) field.isFallbackLineSpacing = true
        // `measure` knows no minimum line height of a locale, so the empty line after a trailing
        // newline would outgrow the measured height.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.VANILLA_ICE_CREAM) {
            field.setLocalePreferredLineHeightForMinimumUsed(false)
        }
        val box = lineBox(field.paint, scale)
        field.setPadding(0, box?.paddingTop ?: 0, 0, box?.paddingBottom ?: 0)
        return box
    }

    fun measure(content: InputContent, space: MeasureSpace): Size {
        val scale = space.scaleFactor
        val multiline = content.multiline
        val paint = TextPaint(Paint.ANTI_ALIAS_FLAG).also {
            it.textSize = pixels(fontSize, scale)
            it.typeface = typeface
            it.letterSpacing = spacing
        }
        val text = if (multiline) content.text else content.text.replace('\n', ' ')
        val natural = Layout.getDesiredWidth(text, paint)
        val limit = space.maxWidth?.let { pixels(it, scale) }
        val width = if (multiline && limit != null) minOf(natural, limit) else natural
        val box = lineBox(paint, scale)
        val styled = if (box == null) text else SpannableString(text).also { applyInputLineBox(it, box) }
        val builder = StaticLayout.Builder
            .obtain(styled, 0, styled.length, paint, ceil(width).toInt().coerceAtLeast(1))
            .setIncludePad(false)
            .setBreakStrategy(Layout.BREAK_STRATEGY_SIMPLE)
            .setHyphenationFrequency(Layout.HYPHENATION_FREQUENCY_NONE)
            .setMaxLines(if (multiline) Int.MAX_VALUE else 1)
            .setLineSpacing(0f, 1f)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) builder.setUseLineSpacingFromFallbacks(true)
        val layout = builder.build()
        val used = (0 until layout.lineCount).maxOfOrNull(layout::getLineWidth) ?: 0f
        // The field has the space around its lines as padding.
        val height = layout.height + (box?.paddingTop ?: 0) + (box?.paddingBottom ?: 0)
        return Size(used / scale, height / scale)
    }
}

internal fun pixels(dp: Double, scale: Double): Float = (dp * scale).toFloat()
