package rs.whisker.module

import android.content.ContextWrapper
import android.view.View
import java.nio.ByteBuffer
import java.nio.ByteOrder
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
import org.junit.Assert.assertFalse
import org.junit.Assert.assertSame
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import rs.whisker.runtime.WhiskerAvailableSpace
import rs.whisker.runtime.WhiskerFrameClient
import rs.whisker.runtime.WhiskerFrameHost
import rs.whisker.runtime.WhiskerMeasureRequest
import rs.whisker.runtime.WhiskerMeasuredSize
import rs.whisker.runtime.WhiskerValue

@OptIn(ExperimentalCoroutinesApi::class)
class ModuleGlueTest {
    private val main = StandardTestDispatcher()
    private val finished = mutableListOf<String>()
    private val sent = java.util.Collections.synchronizedList(mutableListOf<String>())

    @Before
    fun replaceMain() {
        Dispatchers.setMain(main)
        ModuleGlue.finish = { call, failed, integer, value ->
            val shown = if (value is ByteArray) value.decodeToString(startIndex = 1) else value
            finished += "$call $failed $integer $shown"
        }
        ModuleGlue.send = ModuleGlue.Notify { id, handler, arguments, count ->
            val line = ByteBuffer.wrap(arguments, 0, count)
            val shown = if (count == 0) "" else line.order(ByteOrder.LITTLE_ENDIAN).getInt()
            sent += "$id $handler $shown"
        }
    }

    @After
    fun restoreMain() = Dispatchers.resetMain()

    private class Counted : ModuleObject() {
        var closes = 0

        fun endFromHost() = end()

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
    fun handlersCalledBeforeRustKnowsTheObjectGoFirst() {
        val target = Counted()
        fun send(handler: Int, line: Int) =
            ModuleGlue.notify(target, handler, ModuleWriter(0).apply { i32(line) })
        send(1, 258)
        val other = Thread { repeat(1000) { send(2, it) } }
        other.start()
        ModuleGlue.attach(id(53, 1), target)
        other.join()
        assertEquals(listOf("${id(53, 1)} 1 258") + List(1000) { "${id(53, 1)} 2 $it" }, sent)
        ModuleGlue.close(id(53, 1))
    }

    @Test
    fun endIsSentAfterTheHandlersCalledBeforeIt() {
        val target = Counted()
        ModuleGlue.notify(target, 1, ModuleWriter(0).apply { i32(7) })
        target.endFromHost()
        ModuleGlue.attach(id(55, 1), target)
        val other = Thread { target.endFromHost() }
        other.start()
        other.join()
        assertEquals(listOf("${id(55, 1)} 1 7") + List(2) { "${id(55, 1)} -1 " }, sent)
        assertEquals("Rust closes it", 0, target.closes)
        ModuleGlue.close(id(55, 1))
        assertEquals(1, target.closes)
    }

    @Test
    fun numbersArePackedInTheLayoutRustReads() {
        val writer = ModuleWriter(0)
        writer.i32(-2)
        writer.i64(1L shl 40)
        writer.f32(1f)
        writer.f64(-2.0)
        val expected = java.nio.ByteBuffer.allocate(24).order(ByteOrder.LITTLE_ENDIAN)
        expected.putInt(-2).putLong(1L shl 40).putFloat(1f).putDouble(-2.0)
        assertArrayEquals(expected.array(), writer.finish())

        ModuleGlue.attach(id(54, 1), Counted())
        ModuleGlue.start(id(54, 1), 7) { -3 }
        ModuleGlue.start(id(54, 1), 8) { 0.5f }
        main.scheduler.runCurrent()
        assertEquals(listOf("7 false -3 null", "8 false ${0.5.toRawBits()} null"), finished)
        ModuleGlue.close(id(54, 1))
    }

    private class Answers(val answer: (Int, ByteBuffer) -> ByteArray?) : ModuleGlue.Ask {
        private var last = ByteArray(0)

        override fun ask(id: Long, handler: Int, arguments: ByteArray, count: Int, answer: ByteArray): Int {
            // Rust has its own copy of the arguments and writes the answer last.
            val given = ByteBuffer.wrap(arguments.copyOf(count)).order(ByteOrder.LITTLE_ENDIAN)
            last = this.answer(handler, given) ?: return -1
            if (last.size <= answer.size) last.copyInto(answer)
            return last.size
        }

        override fun copy(into: ByteArray) {
            last.copyInto(into)
        }

        override fun askWithSurface(id: Long, handler: Int, arguments: ByteArray, count: Int, surface: android.view.Surface) =
            error("a unit test has no surface")
    }

    @Test
    fun aViewGetsTheFramesItAskedForUntilItEnds() {
        val asked = mutableListOf<WhiskerFrameClient>()
        val frames = ViewFrames(object : WhiskerFrameHost {
            override fun requestViewFrame(view: WhiskerFrameClient) {
                asked += view
            }
        })
        val context = ViewContext(ContextWrapper(null)).also { it.frames = frames }
        val called = mutableListOf<String>()
        val again = FrameCallback { called += "again $it" }
        context.requestFrame { time ->
            called += "first $time"
            context.requestFrame(again)
        }
        context.requestFrame { called += "second $it" }
        assertEquals(listOf<WhiskerFrameClient>(frames), asked)
        frames.runWhiskerFrame(1_500_000_000)
        assertEquals(listOf("first 1.5", "second 1.5"), called)
        assertEquals(2, asked.size)
        frames.runWhiskerFrame(2_000_000_000)
        frames.runWhiskerFrame(3_000_000_000)
        assertEquals(listOf("again 2.0"), called.drop(2))

        context.requestFrame { frames.end() }
        context.requestFrame { called += "after the end" }
        frames.runWhiskerFrame(4_000_000_000)
        context.requestFrame { called += "after the end" }
        frames.runWhiskerFrame(5_000_000_000)
        assertEquals(3, called.size)
        assertEquals(3, asked.size)
        ViewContext(ContextWrapper(null)).requestFrame { error("nothing runs it") }
    }

    @Test
    fun aViewWithoutChildrenHasNoContainer() {
        val context = ViewContext(ContextWrapper(null), null, null)
        val thrown = assertThrows(IllegalStateException::class.java) { context.container }
        assertTrue(thrown.message!!.contains("#[whisker::view(children)]"))
    }

    @Test
    fun anAnswerIsReadFromSharedMemory() {
        val target = Counted()
        fun repeated(text: String, times: Int): String? =
            ModuleGlue.ask(target, 0, { text(text); i32(times) }) { text() }
        ModuleGlue.ask = Answers { handler, arguments ->
            val text = ByteArray(arguments.getInt()).also { arguments.get(it) }.decodeToString()
            val times = arguments.getInt()
            // Rust calls the Host, which asks again.
            if (times == 3) assertEquals("é".repeat(200), repeated("é", 200))
            if (handler == 1) null else ModuleWriter().apply { text(text.repeat(times)) }.finish()
        }
        assertThrows(IllegalStateException::class.java) { repeated("a", 1) }
        ModuleGlue.attach(id(56, 1), target)
        assertEquals("aaa", repeated("a", 3))
        assertEquals("ab".repeat(500), repeated("ab", 500))
        assertEquals("", repeated("a", 0))
        assertEquals(null, ModuleGlue.ask(target, 1, { text(""); i32(1) }) { text() })
        ModuleGlue.close(id(56, 1))
    }

    private class Full(val left: Int) : Exception("é"), ModuleFailure {
        override fun whiskerWrite(writer: ModuleWriter) {
            writer.i64(-2)
            writer.i32(left)
        }

        override fun toString() = "é"
    }

    @Test
    fun aDeclaredErrorIsPackedAfterItsDescriptionAndCheckValue() {
        val expected = ByteBuffer.allocate(19).order(ByteOrder.LITTLE_ENDIAN)
        expected.put(3).putInt(2).put("é".toByteArray()).putLong(-2).putInt(7)
        assertArrayEquals(expected.array(), ModuleGlue.describe(Full(7)))
    }

    @Test
    fun collectionsArePackedInTheLayoutRustReads() {
        val writer = ModuleWriter(0)
        writer.list(listOf(3, null)) { item -> writer.optional(item) { writer.i32(it) } }
        writer.map(mapOf("a" to true)) { writer.bool(it) }
        assertArrayEquals(
            byteArrayOf(2, 0, 0, 0, 1, 3, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 97, 1),
            writer.finish(),
        )
    }

    @Test
    fun bytesArePackedInTheLayoutRustReads() {
        val large = ByteArray(1 shl 20) { it.toByte() }
        val writer = ModuleWriter(0)
        writer.bytes(byteArrayOf(-1, 0))
        writer.bytes(byteArrayOf())
        assertArrayEquals(byteArrayOf(2, 0, 0, 0, -1, 0, 0, 0, 0, 0), writer.finish())
        writer.bytes(large)
        val reader = ModuleReader(ByteBuffer.wrap(writer.finish()))
        assertArrayEquals(byteArrayOf(-1, 0), reader.byteArray())
        assertArrayEquals(byteArrayOf(), reader.byteArray())
        assertArrayEquals(large, reader.byteArray())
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

    @Test
    fun aViewIsMeasuredWithTheLayoutRustPacks() {
        ModuleGlue.registerView("test:Label", 1, object : ViewGlue {
            override fun create(context: ViewContext) = error("nothing places it")

            override fun run(target: ModuleView, member: Int, arguments: ModuleReader) = Unit

            override fun measure(arguments: ModuleReader, space: MeasureSpace): Size {
                assertEquals("é", arguments.text())
                assertEquals(0x80ff0102.toInt(), arguments.integer().toInt())
                assertEquals(700, arguments.position())
                assertEquals(1.5, arguments.optional { it.number() })
                return Size(space.maxWidth ?: -1.0, space.scaleFactor)
            }
        })
        val payload = ByteBuffer.allocate(39).order(ByteOrder.LITTLE_ENDIAN)
        payload.putInt(ModuleGlue.resolve("test:Label")!!.view).putDouble(2.0)
        payload.putInt(2).put("é".toByteArray()).putLong(0x80ff0102).putInt(700)
        payload.put(1).putDouble(1.5)
        fun measured(kind: WhiskerAvailableSpace, known: Float? = null) = ModuleGlue.measure(
            WhiskerMeasureRequest(
                if (kind == WhiskerAvailableSpace.DEFINITE) 30f else null, null,
                kind, WhiskerAvailableSpace.MAX_CONTENT, known, null,
                1, WhiskerValue.Bytes(payload.array()),
            ),
        )
        assertEquals(WhiskerMeasuredSize(30f, 2f), measured(WhiskerAvailableSpace.DEFINITE))
        assertEquals(WhiskerMeasuredSize(0f, 2f), measured(WhiskerAvailableSpace.MIN_CONTENT))
        assertEquals(WhiskerMeasuredSize(-1f, 2f), measured(WhiskerAvailableSpace.MAX_CONTENT))
        assertEquals(WhiskerMeasuredSize(7f, 2f), measured(WhiskerAvailableSpace.DEFINITE, 7f))
    }

    private class Clip(private val calls: MutableList<String>) : ModuleView() {
        override val view: View
            get() = error("nothing shows it")

        fun moved() = ModuleGlue.notify(this, 1, ModuleWriter().apply { i32(7) })

        fun frame() = ModuleGlue.ask(this, 2, {}) { bool() }

        override fun propsApplied() {
            calls += "applied"
            moved()
        }

        override fun close() {
            calls += "close ${frame()}"
            moved()
        }
    }

    @Test
    fun viewsReceiveEveryPropBeforeTheOperations() {
        val calls = mutableListOf<String>()
        ModuleGlue.registerView("test:Clip", 1, object : ViewGlue {
            override fun create(context: ViewContext) = Clip(calls).apply { moved() }

            override fun run(target: ModuleView, member: Int, arguments: ModuleReader) {
                when (member) {
                    1 -> calls += "src ${arguments.text()}"
                    3 -> calls += "seek ${arguments.number()}"
                    4 -> calls += "sizes ${arguments.packed().list { it.optional { it.f32() } }} " +
                        arguments.packed().map { it.bool() }
                    6 -> {
                        val bytes = List(2) { arguments.bytes() }
                        calls += "bytes ${bytes.map { all -> List(all.remaining()) { all.get() } }} ${arguments.text()}"
                        assertTrue(bytes.all { it.isDirect && it.isReadOnly })
                    }
                    else -> ModuleGlue.start(target, arguments.integer()) {
                        try {
                            delay(1000)
                        } finally {
                            withContext(NonCancellable) { delay(10) }
                            calls += "stopped"
                        }
                    }
                }
            }
        })
        val number = ModuleGlue.resolve("test:Clip")!!.view.toLong()
        val placed = mutableMapOf<Long, ModuleView>()
        val nodes = object : ModuleGlue.ViewNodes {
            override val context = ContextWrapper(null)

            override val whiskerView = null

            override val frames = null

            override fun find(node: Long) = placed[node]

            override fun place(node: Long, created: ModuleView) {
                placed[node] = created
            }
        }
        val frame = ByteBuffer.allocateDirect(256).order(ByteOrder.LITTLE_ENDIAN)
        fun record(node: Long, member: Int, write: ByteBuffer.() -> Unit) {
            frame.putLong(node).putInt(member).putInt(0)
            val start = frame.position()
            frame.write()
            frame.putInt(start - 4, frame.position() - start)
        }
        fun apply() {
            frame.flip()
            ModuleGlue.applyViews(frame, nodes)
            frame.clear()
        }

        val text = "é".encodeToByteArray()
        record(9, 0) { putLong(id(60, 1)).putLong(number) }
        record(9, 1) { putInt(text.size).put(text) }
        record(9, 3 or Int.MIN_VALUE) { putDouble(1.5) }
        // Its element is gone.
        record(10, 1) { putInt(text.size).put(text) }
        apply()
        assertEquals(listOf("src é", "applied", "seek 1.5"), calls)
        record(9, 6 or Int.MIN_VALUE) { putInt(2).put(-1).put(7).putInt(0).putInt(text.size).put(text) }
        apply()
        assertEquals("bytes [[-1, 7], []] é", calls.last())
        record(9, 4 or Int.MIN_VALUE) {
            putInt(10).putInt(2).put(1).putFloat(0.5f).put(0)
            putInt(15).putInt(2).putInt(text.size).put(text).put(1).putInt(0).put(0)
        }
        record(9, 3 or Int.MIN_VALUE) { putDouble(2.0) }
        apply()
        assertEquals(listOf("sizes [0.5, null] {é=true, =false}", "seek 2.0"), calls.takeLast(2))
        assertEquals(List(2) { "${id(60, 1)} 1 7" }, sent)

        for (call in 1L..2L) record(9, 5 or Int.MIN_VALUE) { putLong(call) }
        record(9, 2 or Int.MIN_VALUE) { putLong(2) }
        apply()
        main.scheduler.runCurrent()
        record(9, 2 or Int.MIN_VALUE) { putLong(1) }
        apply()
        main.scheduler.advanceUntilIdle()
        assertEquals("only the call that had started has to stop", "stopped", calls.last())
        assertEquals(1, calls.count { it == "stopped" })

        finished.clear()
        for (call in 4L..5L) record(9, 5 or Int.MIN_VALUE) { putLong(call) }
        apply()
        main.scheduler.runCurrent()
        ModuleGlue.closeView(placed.getValue(9))
        assertEquals(listOf("4 true 0 ", "5 true 0 "), finished.sorted())
        assertFalse(calls.any { it.startsWith("close") })
        main.scheduler.advanceUntilIdle()
        assertEquals("a closed View has no answer", "close null", calls.last())
        assertEquals(1, calls.count { it == "close null" })
        assertEquals("a closed View is not heard", 2, sent.size)
    }
}
