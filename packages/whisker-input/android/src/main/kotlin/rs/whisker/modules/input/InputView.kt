package rs.whisker.modules.input

import android.content.Context
import android.graphics.Color
import android.graphics.Rect
import android.os.Build
import android.text.Editable
import android.text.InputFilter
import android.text.InputType
import android.text.SpannableString
import android.text.TextWatcher
import android.text.method.PasswordTransformationMethod
import android.view.Gravity
import android.view.MotionEvent
import android.view.TouchDelegate
import android.view.View
import android.view.ViewConfiguration
import android.view.autofill.AutofillValue
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import android.widget.EditText
import kotlin.math.abs
import kotlin.math.max
import rs.whisker.module.MeasureSpace
import rs.whisker.module.Size
import rs.whisker.module.ViewContext

class InputView(context: ViewContext) : InputViewSpec() {
    private val input = Field(context.context)
    override val view: View get() = input

    /** Whether the edit that `afterTextChanged` is about to report came from the user. Android also
     * changes the text itself, for example while it connects the keyboard. */
    private var userEdit = false

    /** The text that the app knows. */
    private var known = ""

    /** A field takes no focus before it is in a window. */
    private var focusOnAttach = false

    private var typography = InputTypography()
    private var typographyChanged = true
    private var lineBox: InputLineBox? = null
    private var placeholder = ""

    // One `inputType` holds the class, the password variation, and all of these, so each setter
    // rebuilds it.
    private var multiline = false
    private var secure = false
    private var keyboardType = KeyboardType.Default
    private var capitalize = AutoCapitalize.Sentences
    private var autocorrect = true
    private var suggestions = true
    private var maxLength = 0
    private var inputTypeChanged = true

    override fun setText(text: String) {
        known = text
        if (input.text.toString() == text) return
        userEdit = false
        input.setText(text)
        input.setSelection(input.text.length)
    }

    override fun setPlaceholder(placeholder: String) {
        this.placeholder = placeholder
        applyPlaceholder()
    }

    override fun setPlaceholderColor(color: String) {
        parseColor(color)?.let(input::setHintTextColor)
    }

    override fun setCaretColor(color: String) {
        val parsed = parseColor(color) ?: return
        // Older versions have no API for it.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) input.textCursorDrawable?.setTint(parsed)
    }

    override fun setSelectionColor(color: String) {
        parseColor(color)?.let { input.highlightColor = it }
    }

    override fun setMultiline(multiline: Boolean) {
        this.multiline = multiline
        inputTypeChanged = true
    }

    override fun setSecure(secure: Boolean) {
        this.secure = secure
        inputTypeChanged = true
    }

    override fun setEditable(editable: Boolean) {
        input.isEnabled = editable
        input.isFocusable = editable
        input.isFocusableInTouchMode = editable
    }

    override fun setAutoFocus(autoFocus: Boolean) {
        focusOnAttach = autoFocus && !input.isAttachedToWindow
        if (autoFocus && input.isAttachedToWindow) focus()
    }

    override fun setMaxLength(maxLength: Int) {
        this.maxLength = maxLength
        inputTypeChanged = true
    }

    override fun setKeyboardType(keyboardType: KeyboardType) {
        this.keyboardType = keyboardType
        inputTypeChanged = true
    }

    override fun setReturnKey(returnKey: ReturnKey) {
        input.imeOptions = when (returnKey) {
            ReturnKey.Default -> EditorInfo.IME_ACTION_UNSPECIFIED
            ReturnKey.Done -> EditorInfo.IME_ACTION_DONE
            ReturnKey.Go -> EditorInfo.IME_ACTION_GO
            ReturnKey.Next -> EditorInfo.IME_ACTION_NEXT
            ReturnKey.Search -> EditorInfo.IME_ACTION_SEARCH
            ReturnKey.Send -> EditorInfo.IME_ACTION_SEND
        }
    }

    override fun setAutoCapitalize(autoCapitalize: AutoCapitalize) {
        capitalize = autoCapitalize
        inputTypeChanged = true
    }

    override fun setAutocorrect(autocorrect: Boolean) {
        this.autocorrect = autocorrect
        inputTypeChanged = true
    }

    override fun setSpellCheck(spellCheck: Boolean) {
        suggestions = spellCheck
        inputTypeChanged = true
    }

    override fun setColor(color: Int) {
        input.setTextColor(color)
    }

    override fun setFontFamily(family: String?) = restyle(typography.copy(fontFamily = family))

    override fun setFontSize(size: Double) = restyle(typography.copy(fontSize = size))

    override fun setFontWeight(weight: Int) = restyle(typography.copy(fontWeight = weight))

    override fun setFontStyle(style: FontStyle) = restyle(typography.copy(fontStyle = style))

    override fun setLineHeight(height: Double?) = restyle(typography.copy(lineHeight = height))

    override fun setLetterSpacing(spacing: Double) = restyle(typography.copy(letterSpacing = spacing))

    override fun setTextAlign(align: TextAlign) {
        val horizontal = when (align) {
            TextAlign.Center -> Gravity.CENTER_HORIZONTAL
            TextAlign.End, TextAlign.Right -> Gravity.END
            TextAlign.Start, TextAlign.Left -> Gravity.START
        }
        input.gravity = (input.gravity and Gravity.VERTICAL_GRAVITY_MASK) or horizontal
    }

    override fun setDirection(direction: Direction) {}

    private fun restyle(typography: InputTypography) {
        this.typography = typography
        typographyChanged = true
    }

    override fun propsApplied() {
        if (inputTypeChanged) {
            inputTypeChanged = false
            applyInputType()
        }
        if (typographyChanged) {
            typographyChanged = false
            lineBox = typography.applyTo(input)
            applyInputLineBox(input.text, lineBox)
            applyPlaceholder()
        }
    }

    private fun applyInputType() {
        input.isSingleLine = !multiline
        // `isSingleLine` puts a limit of its own on a field without a filter.
        input.filters =
            if (maxLength > 0) arrayOf(InputFilter.LengthFilter(maxLength)) else emptyArray()
        input.inputType = inputType(keyboardType, multiline, secure, capitalize, autocorrect, suggestions)
        // Not every keyboard has a password variation.
        if (secure) input.transformationMethod = PasswordTransformationMethod.getInstance()
        // A password variation also changes the font.
        typographyChanged = true
        val vertical = if (multiline) Gravity.TOP else Gravity.CENTER_VERTICAL
        input.gravity = (input.gravity and Gravity.RELATIVE_HORIZONTAL_GRAVITY_MASK) or vertical
    }

    private fun applyPlaceholder() {
        val box = lineBox
        input.hint = if (box == null || placeholder.isEmpty()) {
            placeholder
        } else {
            SpannableString(placeholder).also { applyInputLineBox(it, box) }
        }
    }

    override fun focus() {
        input.requestFocus()
        keyboard()?.showSoftInput(input, InputMethodManager.SHOW_IMPLICIT)
    }

    override fun blur() {
        // An app that hides the keyboard while it scrolls calls this for each frame, and the call
        // to the keyboard leaves the process.
        if (!input.isFocused) return
        input.clearFocus()
        keyboard()?.hideSoftInputFromWindow(input.windowToken, 0)
    }

    private fun keyboard() =
        input.context.getSystemService(Context.INPUT_METHOD_SERVICE) as? InputMethodManager

    override fun clear() {
        setText("")
        edited("")
    }

    private fun currentText() = input.text.toString()

    /** Moves touches on the padding of the element, which its parent gets, into the field. */
    private inner class PaddingTouches : TouchDelegate(Rect(), input) {
        private var forwarding = false
        private var offsetX = 0f
        private var offsetY = 0f

        override fun onTouchEvent(event: MotionEvent): Boolean {
            if (event.actionMasked == MotionEvent.ACTION_DOWN) {
                val x = event.x - input.x
                val y = event.y - input.y
                val intoFieldX = offsetIntoBounds(x, input.width)
                val intoFieldY = offsetIntoBounds(y, input.height)
                forwarding = intoFieldX != 0f || intoFieldY != 0f
                offsetX = intoFieldX - input.x
                offsetY = intoFieldY - input.y
            }
            if (!forwarding) return false
            // Whisker reads the position of the original event afterwards.
            val forwarded = MotionEvent.obtain(event)
            forwarded.offsetLocation(offsetX, offsetY)
            val handled = input.dispatchTouchEvent(forwarded)
            forwarded.recycle()
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> forwarding = handled
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> forwarding = false
            }
            return handled
        }
    }

    /** Sets [userEdit] at every place where an edit of the user arrives. */
    private inner class Field(context: Context) : EditText(context) {
        private val paddingTouches by lazy { PaddingTouches() }
        private val touchSlop = ViewConfiguration.get(context).scaledTouchSlop
        private var ownsDrag = false
        private var dragX = 0f
        private var dragY = 0f

        init {
            background = null
            setPadding(0, 0, 0, 0)
            // A hardware keyboard does not use the InputConnection.
            setOnKeyListener { _, _, _ ->
                userEdit = true
                false
            }
            addTextChangedListener(object : TextWatcher {
                override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) {}
                override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {}
                override fun afterTextChanged(changed: Editable) {
                    applyInputLineBox(changed, lineBox)
                    // A key that edited nothing must not vouch for a later change by Android.
                    val byUser = userEdit
                    userEdit = false
                    val text = changed.toString()
                    if (!byUser || text == known) return
                    known = text
                    edited(text)
                }
            })
            setOnFocusChangeListener { _, hasFocus ->
                if (hasFocus) {
                    focused()
                } else {
                    committed(currentText())
                    blurred()
                }
            }
            setOnEditorActionListener { _, action, _ ->
                val submits = action == EditorInfo.IME_ACTION_DONE ||
                    action == EditorInfo.IME_ACTION_GO ||
                    action == EditorInfo.IME_ACTION_SEARCH ||
                    action == EditorInfo.IME_ACTION_SEND
                if (submits) submitted(currentText())
                submits
            }
        }

        override fun onAttachedToWindow() {
            super.onAttachedToWindow()
            (parent as? View)?.touchDelegate = paddingTouches
            if (focusOnAttach) {
                focusOnAttach = false
                this@InputView.focus()
            }
        }

        override fun onDetachedFromWindow() {
            (parent as? View)?.let { if (it.touchDelegate === paddingTouches) it.touchDelegate = null }
            // Android keeps a field that left the window as the target of the keyboard.
            blur()
            super.onDetachedFromWindow()
        }

        override fun onCreateInputConnection(outAttrs: EditorInfo): InputConnection? {
            val base = super.onCreateInputConnection(outAttrs) ?: return null
            return UserEditInputConnection(base) { userEdit = true }
        }

        override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
            super.onSizeChanged(w, h, oldw, oldh)
            // A field that grows with its text scrolled while it was still too small.
            val layout = layout ?: return
            val maxScroll = (layout.height + totalPaddingTop + totalPaddingBottom - h).coerceAtLeast(0)
            if (scrollY > maxScroll) scrollTo(scrollX, maxScroll)
        }

        // A scroll view around the field would take every vertical drag.
        override fun onTouchEvent(event: MotionEvent): Boolean {
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    ownsDrag = isEnabled && (canScrollVertically(-1) || canScrollVertically(1))
                    if (ownsDrag) {
                        dragX = event.x
                        dragY = event.y
                        parent?.requestDisallowInterceptTouchEvent(true)
                    }
                }
                MotionEvent.ACTION_MOVE -> if (ownsDrag) {
                    val deltaX = event.x - dragX
                    val deltaY = event.y - dragY
                    if (max(abs(deltaX), abs(deltaY)) > touchSlop) {
                        dragX = event.x
                        dragY = event.y
                        ownsDrag = textConsumesDrag(
                            deltaX = deltaX,
                            deltaY = deltaY,
                            canScrollUp = canScrollVertically(-1),
                            canScrollDown = canScrollVertically(1),
                        )
                        if (!ownsDrag) parent?.requestDisallowInterceptTouchEvent(false)
                    }
                }
            }
            return super.onTouchEvent(event)
        }

        override fun onTextContextMenuItem(id: Int): Boolean {
            userEdit = true
            return super.onTextContextMenuItem(id)
        }

        // Android calls it from version 8 on.
        @Suppress("NewApi")
        override fun autofill(value: AutofillValue) {
            userEdit = true
            super.autofill(value)
        }
    }

    companion object {
        fun measure(
            content: InputContent,
            fontFamily: String?,
            fontSize: Double,
            fontWeight: Int,
            fontStyle: FontStyle,
            lineHeight: Double?,
            letterSpacing: Double,
            space: MeasureSpace,
        ): Size = InputTypography(
            fontFamily,
            fontSize,
            fontWeight,
            fontStyle,
            lineHeight,
            letterSpacing,
        ).measure(content, space)
    }
}

private fun parseColor(color: String): Int? = try {
    if (color.isBlank()) null else Color.parseColor(color)
} catch (_: IllegalArgumentException) {
    null
}

/** How far [position] has to move to land inside `0 until size`. */
internal fun offsetIntoBounds(position: Float, size: Int): Float =
    position.coerceIn(0f, (size - 1).coerceAtLeast(0).toFloat()) - position

/** Positive [deltaY] is the finger moving down, which scrolls the text up. */
internal fun textConsumesDrag(
    deltaX: Float,
    deltaY: Float,
    canScrollUp: Boolean,
    canScrollDown: Boolean,
): Boolean {
    if (abs(deltaX) > abs(deltaY)) return false
    return if (deltaY < 0f) canScrollDown else canScrollUp
}

internal fun inputType(
    keyboardType: KeyboardType,
    multiline: Boolean,
    secure: Boolean,
    capitalize: AutoCapitalize,
    autocorrect: Boolean,
    suggestions: Boolean,
): Int {
    val text = InputType.TYPE_CLASS_TEXT
    val type = when (keyboardType) {
        KeyboardType.Default -> if (secure) text or InputType.TYPE_TEXT_VARIATION_PASSWORD else text
        KeyboardType.Email -> text or InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS
        KeyboardType.Url -> text or InputType.TYPE_TEXT_VARIATION_URI
        // The flags below mean something else for these.
        KeyboardType.Phone -> return InputType.TYPE_CLASS_PHONE
        KeyboardType.Number, KeyboardType.Decimal -> {
            val decimal = keyboardType == KeyboardType.Decimal
            return InputType.TYPE_CLASS_NUMBER or
                (if (decimal) InputType.TYPE_NUMBER_FLAG_DECIMAL else 0) or
                (if (secure) InputType.TYPE_NUMBER_VARIATION_PASSWORD else 0)
        }
    }
    val capitals = when (capitalize) {
        AutoCapitalize.None -> 0
        AutoCapitalize.Sentences -> InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
        AutoCapitalize.Words -> InputType.TYPE_TEXT_FLAG_CAP_WORDS
        AutoCapitalize.Characters -> InputType.TYPE_TEXT_FLAG_CAP_CHARACTERS
    }
    return type or capitals or
        (if (multiline) InputType.TYPE_TEXT_FLAG_MULTI_LINE else 0) or
        (if (autocorrect) InputType.TYPE_TEXT_FLAG_AUTO_CORRECT else 0) or
        (if (suggestions) 0 else InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS)
}
