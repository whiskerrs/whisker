package rs.whisker.module

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.delay
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Assert.assertThrows
import org.junit.Before
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class ModuleGlueTest {
    private val main = StandardTestDispatcher()
    private val finished = mutableListOf<String>()

    @Before
    fun replaceMain() {
        Dispatchers.setMain(main)
        ModuleGlue.finish = { call, failed, integer, value ->
            val shown = if (value is ByteArray) value.decodeToString(startIndex = 1) else value
            finished += "$call $failed $integer $shown"
        }
    }

    @After
    fun restoreMain() = Dispatchers.resetMain()

    private class Counted : ModuleObject() {
        var closes = 0

        override fun close() {
            closes++
        }
    }

    private fun id(slot: Long, generation: Long) = (generation shl 32) or slot

    @Test
    fun aReusedSlotDoesNotAnswerToTheOldId() {
        val first = Counted()
        ModuleGlue.attach(id(40, 1), first)
        assertSame(first, ModuleGlue.get(id(40, 1)))
        ModuleGlue.close(id(40, 1))
        assertEquals(1, first.closes)
        assertThrows(IllegalStateException::class.java) { ModuleGlue.get(id(40, 1)) }

        val second = Counted()
        ModuleGlue.attach(id(40, 2), second)
        assertSame(second, ModuleGlue.get(id(40, 2)))
        assertThrows(IllegalStateException::class.java) { ModuleGlue.get(id(40, 1)) }
        ModuleGlue.close(id(40, 2))
        assertEquals(1, first.closes)
    }

    @Test
    fun asyncMethodsStartAfterTheCallAndDelayClose() {
        val target = Counted()
        val answer = CompletableDeferred<String>()
        ModuleGlue.attach(id(50, 1), target)
        ModuleGlue.start(id(50, 1), 1) { finished += "started"; true }
        ModuleGlue.start(id(50, 1), 2) { answer.await() }
        assertEquals(emptyList<String>(), finished)
        main.scheduler.runCurrent()
        assertEquals(listOf("started", "1 false 1 null"), finished)

        ModuleGlue.close(id(50, 1))
        assertEquals(0, target.closes)
        answer.complete("text")
        main.scheduler.runCurrent()
        assertEquals("2 false 0 text", finished.last())
        assertEquals(1, target.closes)
    }

    @Test
    fun aCancelledMethodCleansUpBeforeClose() {
        val target = Counted()
        ModuleGlue.attach(id(51, 1), target)
        ModuleGlue.start(id(51, 1), 3) {
            try {
                delay(1000)
            } finally {
                withContext(NonCancellable) { delay(10) }
                finished += "closes ${target.closes}"
            }
        }
        ModuleGlue.start(id(51, 1), 4) { finished += "never started" }
        ModuleGlue.cancel(4)
        main.scheduler.runCurrent()
        ModuleGlue.cancel(3)
        ModuleGlue.close(id(51, 1))
        main.scheduler.advanceUntilIdle()
        assertEquals("closes 0", finished.first())
        assertEquals(1, target.closes)
        ModuleGlue.cancel(3)
    }

    @Test
    fun aTimeoutOfTheAuthorIsAnError() {
        ModuleGlue.attach(id(52, 1), Counted())
        ModuleGlue.start(id(52, 1), 5) { withTimeout(10) { delay(1000) } }
        ModuleGlue.start(id(52, 1), 6) { throw ModuleError.Host("é") }
        main.scheduler.advanceUntilIdle()
        assertEquals("6 true 0 é", finished[0])
        assertEquals(true, finished[1].startsWith("5 true 0 ") && "Timed out" in finished[1])
        ModuleGlue.close(id(52, 1))
    }

    @Test
    fun valuesArePackedInTheLayoutRustReads() {
        val writer = ModuleWriter()
        writer.text("é")
        writer.bool(true)
        writer.optional(null as String?) { writer.text(it) }
        writer.optional("") { writer.text(it) }
        assertArrayEquals(
            byteArrayOf(2, 0, 0, 0, 0xC3.toByte(), 0xA9.toByte(), 1, 0, 1, 0, 0, 0, 0),
            writer.finish(),
        )
        val long = "x".repeat(1000)
        assertEquals(1004, ModuleWriter().apply { text(long) }.finish().size)
    }

    @Test
    fun errorsKeepTheirCase() {
        assertArrayEquals(byteArrayOf(0), ModuleGlue.describe(ModuleError.Unavailable()))
        assertArrayEquals(byteArrayOf(1), ModuleGlue.describe(ModuleError.Detached()))
        assertArrayEquals(
            byteArrayOf(2) + "é".toByteArray(),
            ModuleGlue.describe(ModuleError.Host("é")),
        )
        assertArrayEquals(
            byteArrayOf(2) + "java.io.IOException: full".toByteArray(),
            ModuleGlue.describe(java.io.IOException("full")),
        )
    }
}
