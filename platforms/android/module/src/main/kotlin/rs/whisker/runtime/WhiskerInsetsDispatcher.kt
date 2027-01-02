package rs.whisker.runtime

import android.app.Activity
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import java.util.concurrent.CopyOnWriteArrayList
import rs.whisker.module.ModuleContext

/**
 * Shares the insets of an Activity between modules. A decor view keeps only the last listener that
 * was set on it, so a module must not set its own.
 */
public object WhiskerInsetsDispatcher {
    /** What [removeListener] takes. */
    public class Registration internal constructor(
        internal val context: ModuleContext,
        internal val callback: (WindowInsetsCompat) -> Unit,
    )

    private val listeners = CopyOnWriteArrayList<Registration>()

    /**
     * Calls [callback] on the UI thread with the insets of the Activity of [context], now if it has
     * some and after each change. When [context] belongs to no window, it follows the frontmost one.
     */
    public fun addListener(
        context: ModuleContext,
        callback: (WindowInsetsCompat) -> Unit,
    ): Registration {
        val registration = Registration(context, callback)
        listeners.add(registration)
        start(registration)
        return registration
    }

    public fun removeListener(registration: Registration) {
        listeners.remove(registration)
    }

    internal fun viewsChanged() {
        for (registration in listeners) start(registration)
    }

    private fun start(registration: Registration) {
        val activity = registration.context.currentActivity ?: return
        val decor = activity.window?.decorView ?: return
        ViewCompat.setOnApplyWindowInsetsListener(decor) { _, insets ->
            tell(activity, insets)
            insets
        }
        // `null` before the first layout, after which Android calls the listener.
        ViewCompat.getRootWindowInsets(decor)?.let(registration.callback)
    }

    private fun tell(activity: Activity, insets: WindowInsetsCompat) {
        for (registration in listeners) {
            if (registration.context.currentActivity === activity) registration.callback(insets)
        }
    }
}
