package rs.whisker.module

import android.app.Activity
import android.os.Bundle

/**
 * Where the app passes the events that modules receive in [AppEvents]. Generated apps do this.
 *
 * An app that embeds a `WhiskerView` calls the functions its modules need, on the main thread and
 * after `WhiskerModuleBehaviors.registerAll()`.
 */
public object WhiskerApp {
    /** Call this in the Activity's `onCreate`, before `super.onCreate`. */
    @JvmStatic
    public fun onActivityPreCreated(activity: Activity, savedInstanceState: Bundle?) {
        AppEventReceivers.everyone { it.onActivityPreCreated(activity, savedInstanceState) }
    }
}
