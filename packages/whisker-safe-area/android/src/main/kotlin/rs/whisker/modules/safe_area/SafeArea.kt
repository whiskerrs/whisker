package rs.whisker.modules.safe_area

import androidx.core.view.WindowInsetsCompat
import rs.whisker.module.ModuleContext
import rs.whisker.runtime.WhiskerInsetsDispatcher

/** A view has only one insets listener, so modules share the dispatcher's. */
class SafeArea(context: ModuleContext) : SafeAreaSpec() {
    private val registration = WhiskerInsetsDispatcher.addListener(context) { insets ->
        context.currentActivity?.let { activity ->
            val density = activity.resources.displayMetrics.density
            val edges = insets.getInsets(
                WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout(),
            )
            onChange(
                SafeAreaInsets(
                    top = (edges.top / density).toDouble(),
                    leading = (edges.left / density).toDouble(),
                    trailing = (edges.right / density).toDouble(),
                    bottom = (edges.bottom / density).toDouble(),
                ),
            )
        }
    }

    override fun close() = WhiskerInsetsDispatcher.removeListener(registration)
}
