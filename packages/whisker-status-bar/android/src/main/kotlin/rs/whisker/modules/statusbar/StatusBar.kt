package rs.whisker.modules.statusbar

import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import rs.whisker.module.ModuleContext

class StatusBar(private val context: ModuleContext) : StatusBarSpec() {
    override fun setHidden(hidden: Boolean) {
        val controller = controller() ?: return
        if (hidden) {
            controller.systemBarsBehavior =
                WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            controller.hide(WindowInsetsCompat.Type.statusBars())
        } else {
            controller.show(WindowInsetsCompat.Type.statusBars())
        }
    }

    override fun setStyle(style: StatusBarStyle) {
        // "Light" names the background here, not the icons.
        controller()?.isAppearanceLightStatusBars = style == StatusBarStyle.Dark
    }

    override fun close() {}

    private fun controller(): WindowInsetsControllerCompat? =
        context.currentActivity?.window?.let { WindowInsetsControllerCompat(it, it.decorView) }
}
