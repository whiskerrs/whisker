package rs.whisker.modules.securestore

import android.content.Context
import android.content.SharedPreferences
import android.util.Base64
import com.google.crypto.tink.Aead
import com.google.crypto.tink.KeyTemplates
import com.google.crypto.tink.aead.AeadConfig
import com.google.crypto.tink.integration.android.AndroidKeysetManager
import java.io.IOException
import rs.whisker.module.ModuleContext

/**
 * Encrypts strings with Tink's AES-256-GCM and keeps the ciphertext in private
 * preferences. A master key in the Android Keystore wraps the Tink keyset.
 */
class SecureStore(context: ModuleContext) : SecureStoreSpec() {
    private val app = context.applicationContext

    private val prefs: SharedPreferences
        get() = app.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    /** Loads the keyset, or generates one on first use. Slow, because it calls the Keystore. */
    private val aead: Aead by lazy(LazyThreadSafetyMode.NONE) {
        AeadConfig.register()
        AndroidKeysetManager.Builder()
            .withSharedPref(app, KEYSET_NAME, PREFS_NAME)
            .withKeyTemplate(KeyTemplates.get("AES256_GCM"))
            .withMasterKeyUri(MASTER_KEY_URI)
            .build()
            .keysetHandle
            .getPrimitive(Aead::class.java)
    }

    /** The key is the associated data, so an entry cannot be moved to another key. */
    override fun save(key: String, value: String) {
        requireAllowed(key)
        val ciphertext = aead.encrypt(value.toByteArray(), key.toByteArray())
        val encoded = Base64.encodeToString(ciphertext, Base64.NO_WRAP)
        if (!prefs.edit().putString(key, encoded).commit()) {
            throw IOException("the encrypted value could not be written")
        }
    }

    override fun load(key: String): String? {
        requireAllowed(key)
        val encoded = prefs.getString(key, null) ?: return null
        return String(aead.decrypt(Base64.decode(encoded, Base64.NO_WRAP), key.toByteArray()))
    }

    override fun remove(key: String) {
        requireAllowed(key)
        prefs.edit().remove(key).apply()
    }

    override fun close() {}

    private fun requireAllowed(key: String) {
        require(key != KEYSET_NAME) { "reserved secure-store key" }
    }

    private companion object {
        /** Holds the wrapped keyset and the entries. */
        const val PREFS_NAME = "WhiskerSecureStore"
        const val KEYSET_NAME = "__whisker_secure_keyset__"
        const val MASTER_KEY_URI = "android-keystore://whisker_secure_store_master_key"
    }
}
