package rs.whisker.modules.securestore

import android.test.AndroidTestCase
import rs.whisker.module.ModuleContext

/** Exercises the real store before any cryptographic initialization. */
class ReservedKeyTest : AndroidTestCase() {
    fun testReservedKeyCannotReadOverwriteOrDeleteKeyset() {
        val key = "__whisker_secure_keyset__"
        val prefs = context.getSharedPreferences("WhiskerSecureStore", 0)
        prefs.edit().putString(key, "existing wrapped keyset").commit()
        val store = SecureStore(ModuleContext(context))
        val operations: List<() -> Any?> = listOf(
            { store.load(key) },
            { store.save(key, "replacement") },
            { store.remove(key) },
        )
        for (operation in operations) {
            try {
                operation()
                fail("reserved key must be rejected before keyset access")
            } catch (expected: IllegalArgumentException) {
                assertEquals("reserved secure-store key", expected.message)
            }
            assertEquals("existing wrapped keyset", prefs.getString(key, null))
        }
        prefs.edit().clear().commit()
    }
}
