package rs.whisker.module

import android.app.Activity
import android.os.Bundle
import org.junit.Assert.assertEquals
import org.junit.Test

class AppEventsTest {
    private val told = mutableListOf<String>()

    private inner class ForTheProcess : AppEvents {
        override fun onActivityPreCreated(activity: Activity, savedInstanceState: Bundle?) {
            told += "process"
        }
    }

    private inner class OfRust(private val name: String) : ModuleObject(), AppEvents {
        override fun onActivityPreCreated(activity: Activity, savedInstanceState: Bundle?) {
            told += name
        }

        override fun close() {}
    }

    @Test
    fun anObjectOfRustIsToldWhileItExists() {
        AppEventReceivers.start(arrayOf(ForTheProcess()))
        ModuleGlue.attach(1, OfRust("first"))
        ModuleGlue.attach(2, OfRust("second"))
        WhiskerApp.onActivityPreCreated(Activity(), null)
        assertEquals(listOf("process", "first", "second"), told)

        told.clear()
        ModuleGlue.close(1)
        WhiskerApp.onActivityPreCreated(Activity(), null)
        assertEquals(listOf("process", "second"), told)
        ModuleGlue.close(2)
    }
}
