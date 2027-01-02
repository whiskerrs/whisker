package rs.whisker.modules.keyboard

import android.view.inputmethod.InputMethodManager
import androidx.core.content.getSystemService
import androidx.core.view.WindowInsetsCompat
import rs.whisker.module.ModuleContext
import rs.whisker.runtime.WhiskerInsetsDispatcher

/**
 * Reads the size from the insets, because the system does not resize an edge-to-edge window for
 * the keyboard. A view has only one insets listener, so modules share the dispatcher's.
 */
class Keyboard(private val context: ModuleContext) : KeyboardSpec() {
    private val registration = WhiskerInsetsDispatcher.addListener(context) { insets ->
        context.currentActivity?.let { activity ->
            // Measured from the bottom of the window, so it covers the navigation bar too.
            val bottom = insets.getInsets(WindowInsetsCompat.Type.ime()).bottom
            onChange((bottom / activity.resources.displayMetrics.density).toDouble())
        }
    }

    override fun dismiss() {
        val activity = context.currentActivity ?: return
        val focused = activity.currentFocus
        // Hides before clearing the focus, while the view still has a window token.
        val token = focused?.windowToken ?: activity.window?.decorView?.windowToken
        if (token != null) {
            activity.getSystemService<InputMethodManager>()?.hideSoftInputFromWindow(token, 0)
        }
        // A view that keeps the focus keeps receiving the keys of a hardware keyboard.
        focused?.clearFocus()
    }

    override fun close() = WhiskerInsetsDispatcher.removeListener(registration)
}
