package rs.whisker.module

import android.content.ContextWrapper
import android.view.View
import java.lang.ref.WeakReference
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Test
import rs.whisker.runtime.AttachedViews

class ModuleContextTest {
    @Test
    fun aContextBelongsToItsWindow() {
        val application = ContextWrapper(null)
        val (first, second) = List(2) { View(application).also(AttachedViews::add) }
        val own = ModuleContext(application, WeakReference(first))
        val frontmost = ModuleContext(application)
        assertSame(first, own.whiskerView)
        assertSame(second, frontmost.whiskerView)

        AttachedViews.remove(second)
        assertSame(first, frontmost.whiskerView)
        AttachedViews.remove(first)
        assertNull(own.whiskerView)
        assertNull(frontmost.whiskerView)
    }
}
