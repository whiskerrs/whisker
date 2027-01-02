package rs.whisker.modules.splashscreen

import android.app.Activity
import android.os.Bundle
import androidx.core.splashscreen.SplashScreen.Companion.installSplashScreen
import rs.whisker.module.AppEvents

internal object SplashScreenEvents : AppEvents {
    override fun onActivityPreCreated(activity: Activity, savedInstanceState: Bundle?) {
        activity.installSplashScreen()
    }
}
