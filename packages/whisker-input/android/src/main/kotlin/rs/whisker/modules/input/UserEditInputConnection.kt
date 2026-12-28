package rs.whisker.modules.input

import android.view.KeyEvent
import android.view.inputmethod.CorrectionInfo
import android.view.inputmethod.HandwritingGesture
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputConnectionWrapper
import android.view.inputmethod.TextAttribute
import java.util.concurrent.Executor
import java.util.function.IntConsumer

/**
 * Calls [onUserEdit] before every edit that the keyboard makes.
 *
 * The app does not hear of an edit through a method that is missing here. Each overload needs its
 * own override, because `InputConnectionWrapper` passes it to its target directly.
 */
internal class UserEditInputConnection(
    target: InputConnection,
    private val onUserEdit: () -> Unit,
) : InputConnectionWrapper(target, false) {
    override fun commitText(text: CharSequence?, newCursorPosition: Int): Boolean {
        onUserEdit()
        return super.commitText(text, newCursorPosition)
    }

    override fun setComposingText(text: CharSequence?, newCursorPosition: Int): Boolean {
        onUserEdit()
        return super.setComposingText(text, newCursorPosition)
    }

    override fun finishComposingText(): Boolean {
        onUserEdit()
        return super.finishComposingText()
    }

    override fun commitCorrection(correctionInfo: CorrectionInfo?): Boolean {
        onUserEdit()
        return super.commitCorrection(correctionInfo)
    }

    override fun deleteSurroundingText(before: Int, after: Int): Boolean {
        onUserEdit()
        return super.deleteSurroundingText(before, after)
    }

    override fun deleteSurroundingTextInCodePoints(before: Int, after: Int): Boolean {
        onUserEdit()
        return super.deleteSurroundingTextInCodePoints(before, after)
    }

    override fun sendKeyEvent(event: KeyEvent?): Boolean {
        onUserEdit()
        return super.sendKeyEvent(event)
    }

    // Android calls the methods from here on only on the versions that have them, 13 and 14.
    @Suppress("NewApi")
    override fun commitText(
        text: CharSequence,
        newCursorPosition: Int,
        textAttribute: TextAttribute?,
    ): Boolean {
        onUserEdit()
        return super.commitText(text, newCursorPosition, textAttribute)
    }

    @Suppress("NewApi")
    override fun setComposingText(
        text: CharSequence,
        newCursorPosition: Int,
        textAttribute: TextAttribute?,
    ): Boolean {
        onUserEdit()
        return super.setComposingText(text, newCursorPosition, textAttribute)
    }

    @Suppress("NewApi")
    override fun replaceText(
        start: Int,
        end: Int,
        text: CharSequence,
        newCursorPosition: Int,
        textAttribute: TextAttribute?,
    ): Boolean {
        onUserEdit()
        return super.replaceText(start, end, text, newCursorPosition, textAttribute)
    }

    @Suppress("NewApi")
    override fun performHandwritingGesture(
        gesture: HandwritingGesture,
        executor: Executor?,
        consumer: IntConsumer?,
    ) {
        onUserEdit()
        super.performHandwritingGesture(gesture, executor, consumer)
    }
}
