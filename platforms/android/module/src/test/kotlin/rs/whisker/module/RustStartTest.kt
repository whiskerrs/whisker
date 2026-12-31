package rs.whisker.module

import android.content.Context
import android.content.ContextWrapper
import java.util.Collections
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

/** Calls of handlers without `&self`, before and after Rust has started. */
@OptIn(ExperimentalCoroutinesApi::class)
class RustStartTest {
    private val main = StandardTestDispatcher()
    private val log = Collections.synchronizedList(mutableListOf<String>())
    private val handlers = ModuleClassHandlers("test:Inbox", 7)
    private val context: Context = object : ContextWrapper(null) {
        override fun getApplicationContext(): Context = this
    }
    private val findLibrary = RustStart.findLibrary
    private val startRuntime = RustStart.startRuntime
    private val calls = ModuleGlue.classCalls
    private var isRustRunning = false

    @Before
    fun replaceRust() {
        Dispatchers.setMain(main)
        RustStart.reset()
        RustStart.findLibrary = {
            object : RustLibrary {
                override fun load() {
                    log += "load"
                }
            }
        }
        RustStart.startRuntime = { log += "start" }
        ModuleGlue.classCalls = object : ModuleGlue.ClassCalls {
            override fun notify(handlers: ModuleClassHandlers, handler: Int, arguments: ByteArray, count: Int) {
                log += "notify ${handlers.name} ${handlers.check} $handler ${arguments.take(count)}"
            }

            override fun ask(
                handlers: ModuleClassHandlers,
                handler: Int,
                arguments: ByteArray,
                count: Int,
                answer: ByteArray,
            ): Int {
                if (isRustRunning) return -1
                log += "ask $handler"
                arguments.copyInto(answer, 0, 0, count)
                return count
            }

            override fun request(
                handlers: ModuleClassHandlers,
                handler: Int,
                arguments: ByteArray,
                count: Int,
                call: Long,
            ) {
                log += "request $handler"
                last = call
            }

            override fun cancel(call: Long) {
                log += "cancel ${call == last}"
            }
        }
    }

    private var last = 0L

    @After
    fun restoreRust() {
        RustStart.findLibrary = findLibrary
        RustStart.startRuntime = startRuntime
        ModuleGlue.classCalls = calls
        Dispatchers.resetMain()
    }

    private fun notify(value: Int) =
        ModuleGlue.notify(context, handlers, 1, ModuleWriter(4).apply { i32(value) })

    private fun ask(value: Int): Int =
        ModuleGlue.ask(context, handlers, 2, { i32(value) }) { position() }

    private fun request(results: MutableList<String>): Job = CoroutineScope(Dispatchers.Main).launch {
        results += try {
            ModuleGlue.request(context, handlers, 3, ModuleWriter(0)).position().toString()
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: ModuleError) {
            error.javaClass.simpleName
        } catch (error: IllegalStateException) {
            error.message!!
        }
    }

    @Test
    fun theFirstCallStartsRustAndTheOrderStays() {
        val worker = Thread { for (value in 1..2) notify(value) }
        worker.start()
        worker.join()
        assertTrue(log.isEmpty())
        main.scheduler.advanceUntilIdle()
        notify(3)
        val sent = (1..3).map { "notify test:Inbox 7 1 [$it, 0, 0, 0]" }
        assertEquals(listOf("load", "start") + sent, log)
    }

    @Test
    fun aCallThatWaitsStartsRustAtOnce() {
        notify(1)
        assertEquals(5, ask(5))
        assertEquals(listOf("load", "start", "notify test:Inbox 7 1 [1, 0, 0, 0]", "ask 2"), log)
        main.scheduler.advanceUntilIdle()
        assertEquals(4, log.size)
        isRustRunning = true
        assertThrows(IllegalStateException::class.java) { ask(5) }
    }

    @Test
    fun aViewThatHasStartedTheRuntimeRunsWhatWaits() {
        notify(1)
        ModuleGlue.runtimeStarted()
        assertEquals(listOf("notify test:Inbox 7 1 [1, 0, 0, 0]"), log)
        main.scheduler.advanceUntilIdle()
        assertEquals(1, log.size)
    }

    @Test
    fun anAppThatCannotStartRustTellsTheCaller() {
        RustStart.findLibrary = { throw IllegalStateException("no library") }
        assertThrows(IllegalStateException::class.java) { notify(1) }
        val results = mutableListOf<String>()
        request(results)
        main.scheduler.advanceUntilIdle()
        assertEquals(listOf("no library"), results)
        ModuleGlue.runtimeStarted()
        notify(2)
        assertEquals(listOf("notify test:Inbox 7 1 [2, 0, 0, 0]"), log)
    }

    @Test
    fun anAsyncHandlerAnswersOrIsGone() {
        val results = mutableListOf<String>()
        request(results)
        main.scheduler.advanceUntilIdle()
        ModuleGlue.answered(last, byteArrayOf(9, 0, 0, 0))
        request(results)
        main.scheduler.advanceUntilIdle()
        ModuleGlue.answered(last, null)
        ModuleGlue.answered(last, null)
        main.scheduler.advanceUntilIdle()
        assertEquals(listOf("9", "Detached"), results)
    }

    @Test
    fun aCancelledCoroutineStopsRust() {
        val results = mutableListOf<String>()
        val job = request(results)
        main.scheduler.advanceUntilIdle()
        job.cancel()
        main.scheduler.advanceUntilIdle()
        ModuleGlue.answered(last, null)
        assertEquals(listOf("load", "start", "request 3", "cancel true"), log)
        assertTrue(results.isEmpty())
    }
}
