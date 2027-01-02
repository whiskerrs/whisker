package rs.whisker.runtime

import android.view.View
import java.lang.ref.WeakReference

/**
 * The `WhiskerView`s that are attached to a window. Used by the runtime. Not an API for module
 * authors.
 */
public object AttachedViews {
    /** From the one that was attached first to the one that was attached last. */
    private val views = ArrayList<WeakReference<View>>()

    /** The one that was attached last. */
    internal val frontmost: View?
        get() = synchronized(views) { views.asReversed().firstNotNullOfOrNull { it.get() } }

    internal operator fun contains(view: View): Boolean =
        synchronized(views) { views.any { it.get() === view } }

    @JvmStatic
    public fun add(view: View) {
        synchronized(views) {
            forget(view)
            views.add(WeakReference(view))
        }
        WhiskerInsetsDispatcher.viewsChanged()
    }

    @JvmStatic
    public fun remove(view: View) {
        val removed = synchronized(views) { forget(view) }
        if (removed) WhiskerInsetsDispatcher.viewsChanged()
    }

    private fun forget(view: View): Boolean = views.removeAll { it.get() == null || it.get() === view }
}
