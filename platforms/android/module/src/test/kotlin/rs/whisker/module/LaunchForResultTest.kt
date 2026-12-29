package rs.whisker.module

import android.app.Activity
import android.content.Context
import android.content.Intent
import androidx.activity.result.ActivityResultRegistry
import androidx.activity.result.contract.ActivityResultContract
import androidx.core.app.ActivityOptionsCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.LifecycleRegistry
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.async
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class LaunchForResultTest {
    private class Screens : ActivityResultRegistry() {
        val opened = mutableListOf<Pair<Int, Any?>>()

        override fun <I, O> onLaunch(
            requestCode: Int,
            contract: ActivityResultContract<I, O>,
            input: I,
            options: ActivityOptionsCompat?,
        ) {
            opened += requestCode to input
        }
    }

    private object Pick : ActivityResultContract<String, String>() {
        override fun createIntent(context: Context, input: String) = Intent()
        override fun parseResult(resultCode: Int, intent: Intent?) =
            if (resultCode == Activity.RESULT_OK) "picked" else "nothing"
    }

    private class Screen : LifecycleOwner {
        override val lifecycle = LifecycleRegistry.createUnsafe(this).apply {
            currentState = Lifecycle.State.RESUMED
        }
    }

    private val screens = Screens()
    private val screen = Screen()

    private fun CoroutineScope.pick(name: String) = async(start = CoroutineStart.UNDISPATCHED) {
        runCatching { screens.launchForResult(screen.lifecycle, Pick, name) }
    }

    @Test
    fun eachCallGetsItsOwnResult() = runTest {
        val first = pick("a")
        val second = pick("b")
        assertEquals(listOf("a", "b"), screens.opened.map { it.second })
        screens.dispatchResult(screens.opened[1].first, Activity.RESULT_OK, null)
        screens.dispatchResult(screens.opened[0].first, Activity.RESULT_CANCELED, null)
        assertEquals("nothing", first.await().getOrThrow())
        assertEquals("picked", second.await().getOrThrow())
        assertEquals(0, screen.lifecycle.observerCount)
        assertFalse(screens.dispatchResult(screens.opened[0].first, Activity.RESULT_OK, null))
    }

    @Test
    fun aCallEndsWithItsActivity() = runTest {
        val call = pick("a")
        screen.lifecycle.currentState = Lifecycle.State.DESTROYED
        assertTrue(call.await().exceptionOrNull() is ModuleError.Detached)
        assertEquals(0, screen.lifecycle.observerCount)
        assertTrue(pick("b").await().exceptionOrNull() is ModuleError.Detached)
        assertEquals(1, screens.opened.size)
    }

    @Test
    fun theResultOfACancelledCallIsDropped() = runTest {
        val call = pick("a")
        call.cancel()
        runCurrent()
        assertEquals(0, screen.lifecycle.observerCount)
        screens.dispatchResult(screens.opened[0].first, Activity.RESULT_OK, null)
        assertTrue(call.isCancelled)
    }
}
