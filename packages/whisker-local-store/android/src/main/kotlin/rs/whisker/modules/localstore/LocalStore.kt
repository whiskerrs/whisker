package rs.whisker.modules.localstore

import android.content.Context
import android.content.SharedPreferences
import java.io.IOException
import rs.whisker.module.ModuleContext

class LocalStore(context: ModuleContext) : LocalStoreSpec() {
    private val app = context.applicationContext

    private val prefs: SharedPreferences
        get() = app.getSharedPreferences("WhiskerLocalStore", Context.MODE_PRIVATE)

    override fun save(key: String, value: String) {
        if (!prefs.edit().putString(key, value).commit()) {
            throw IOException("the value could not be written")
        }
    }

    override fun load(key: String): String? = prefs.getString(key, null)

    override fun remove(key: String) {
        prefs.edit().remove(key).apply()
    }

    override fun close() {}
}
