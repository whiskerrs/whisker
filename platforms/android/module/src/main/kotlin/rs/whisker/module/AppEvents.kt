package rs.whisker.module

import android.app.Activity
import android.os.Bundle

/**
 * Events that reach only one place in the app. A class overrides the ones it needs.
 *
 * - The class of a `#[whisker::module]` or `#[whisker::view]` receives them while Rust keeps the
 *   object.
 * - An `object` receives them for the life of the process, also before Rust runs.
 *
 * Whisker finds these classes when the app is built. Any other class that implements this
 * interface fails the build. So does a `private object`.
 */
public interface AppEvents {
    /**
     * The app's Activity calls this before its own `super.onCreate`, as
     * `Activity.onCreate` describes [savedInstanceState].
     */
    public fun onActivityPreCreated(activity: Activity, savedInstanceState: Bundle?) {}
}

/** Used by generated code and by the runtime. Not an API for module authors. */
public object AppEventReceivers {
    /** What the app contains, then the objects of Rust from the oldest to the newest. */
    private val all = ArrayList<AppEvents>()

    @JvmStatic
    public fun start(objects: Array<AppEvents>) {
        all.addAll(objects)
    }

    internal fun add(created: ModuleInstance) {
        if (created is AppEvents) all.add(created)
    }

    internal fun remove(ended: ModuleInstance) {
        if (ended is AppEvents) all.removeAll { it === ended }
    }

    /** [tell] may create or end objects. */
    internal inline fun everyone(tell: (AppEvents) -> Unit) {
        for (receiver in all.toTypedArray()) tell(receiver)
    }
}
