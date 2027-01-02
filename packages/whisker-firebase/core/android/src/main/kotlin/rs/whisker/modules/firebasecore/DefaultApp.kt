package rs.whisker.modules.firebasecore

import com.google.firebase.FirebaseApp
import rs.whisker.module.ModuleContext

class DefaultApp(@Suppress("UNUSED_PARAMETER") context: ModuleContext) : DefaultAppSpec() {
    /** `FirebaseInitProvider` has read the Google Services resources before the Activity started. */
    override fun initialize(): AppInfo {
        try {
            val app = FirebaseApp.getInstance()
            val options = app.options
            val projectId = checkNotNull(options.projectId) { "Firebase application has no project ID" }
            return AppInfo(app.name, options.applicationId, projectId, options.storageBucket)
        } catch (error: IllegalStateException) {
            throw NativeError("invalid-config", error.message ?: "Firebase initialization failed")
        }
    }

    override fun close() {}
}
