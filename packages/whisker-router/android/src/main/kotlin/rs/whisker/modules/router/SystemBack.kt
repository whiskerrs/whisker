package rs.whisker.modules.router

import android.os.Build
import android.view.RoundedCorner
import androidx.activity.BackEventCompat
import androidx.activity.ComponentActivity
import androidx.activity.OnBackPressedCallback
import rs.whisker.module.ModuleContext
import rs.whisker.runtime.RuntimeAttachedListener
import rs.whisker.runtime.WhiskerAppContext

/** For displays that are square, or on Android 11 and older, which do not report their corners. */
private const val DEFAULT_CORNER_RADIUS_DP = 24.0

/** Before Android 14 the system reports only [onCommit], without a preview. */
class SystemBack(private val context: ModuleContext) : SystemBackSpec() {
    private val callback = object : OnBackPressedCallback(false) {
        override fun handleOnBackStarted(backEvent: BackEventCompat) {
            onStart(
                when (backEvent.swipeEdge) {
                    BackEventCompat.EDGE_LEFT -> BackEdge.Left
                    BackEventCompat.EDGE_RIGHT -> BackEdge.Right
                    else -> BackEdge.Button
                },
            )
        }

        override fun handleOnBackProgressed(backEvent: BackEventCompat) {
            val height = context.currentActivity?.window?.decorView?.height ?: 0
            val touchY = if (height > 0) (backEvent.touchY / height).coerceIn(0f, 1f) else 0.5f
            onProgress(backEvent.progress.toDouble(), touchY.toDouble())
        }

        override fun handleOnBackCancelled() = onCancel()

        override fun handleOnBackPressed() = onCommit()
    }

    /** The first screen is created before the view has an Activity. */
    private val attached = object : RuntimeAttachedListener {
        override fun onRuntimeAttached() {
            val activity = context.currentActivity as? ComponentActivity ?: return
            WhiskerAppContext.shared.removeOnRuntimeAttachedListener(this)
            activity.onBackPressedDispatcher.addCallback(callback)
        }
    }

    init {
        WhiskerAppContext.shared.addOnRuntimeAttachedListener(attached)
    }

    override fun setEnabled(enabled: Boolean) {
        callback.isEnabled = enabled
    }

    override fun cornerRadius(): Double? {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) return DEFAULT_CORNER_RADIUS_DP
        val activity = context.currentActivity ?: return null
        val insets = activity.window?.decorView?.rootWindowInsets ?: return null
        val radius = insets.getRoundedCorner(RoundedCorner.POSITION_TOP_LEFT)?.radius ?: 0
        if (radius <= 0) return DEFAULT_CORNER_RADIUS_DP
        return (radius / activity.resources.displayMetrics.density).toDouble()
    }

    /** Goes back without this callback, so that Android closes the app or sends it to the background. */
    override fun exitApp() {
        val activity = context.currentActivity as? ComponentActivity ?: return
        val enabled = callback.isEnabled
        callback.isEnabled = false
        activity.onBackPressedDispatcher.onBackPressed()
        callback.isEnabled = enabled
    }

    override fun close() {
        WhiskerAppContext.shared.removeOnRuntimeAttachedListener(attached)
        callback.remove()
    }
}
