package rs.whisker.module

import android.content.Context
import android.view.Surface
import android.view.View
import java.lang.ref.WeakReference
import kotlinx.coroutines.Job
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.launch
import rs.whisker.runtime.WhiskerApplication
import rs.whisker.runtime.WhiskerAvailableSpace
import rs.whisker.runtime.WhiskerFrameHost
import rs.whisker.runtime.WhiskerMeasureRequest
import rs.whisker.runtime.WhiskerMeasuredSize
import rs.whisker.runtime.WhiskerValue
import java.nio.ByteBuffer
import java.nio.ByteOrder

/** The generated glue of one class. Read by `whisker_module_android.c`. */
public class ModuleClass internal constructor(
    @JvmField internal val check: Long,
    @JvmField internal val glue: Class<*>?,
    @JvmField internal val methods: Array<out String>,
    /** The number of a View's class, or 0. */
    @JvmField internal val view: Int = 0,
)

/** An error that a contract declares. Implemented by generated code. */
public interface ModuleFailure {
    /** Packs the check value and the error. */
    public fun whiskerWrite(writer: ModuleWriter)
}

/** The generated glue of one View. */
public interface ViewGlue {
    public fun create(context: ViewContext): ModuleView

    /** Sets a prop or runs an operation by its number. */
    public fun run(target: ModuleView, member: Int, arguments: ModuleReader)

    /** Only called when the contract has `#[measure]`. */
    public fun measure(arguments: ModuleReader, space: MeasureSpace): Size =
        error("the contract has no `#[measure]`")
}

/** Used by generated code. Not an API for module authors. */
public object ModuleGlue {
    private val classes = HashMap<String, ModuleClass>()

    // Slots of the ids Rust hands out, which carry a generation in the upper half.
    private var objects = arrayOfNulls<ModuleObject>(16)
    private var ids = LongArray(16)

    /** [window] is the `WhiskerView` that Rust creates an object in, or `null` without one. */
    @JvmStatic
    public fun context(window: View?): ModuleContext {
        val application = checkNotNull(WhiskerApplication.appContext) {
            "Whisker has no application context yet"
        }
        return ModuleContext(application, window?.let(::WeakReference))
    }

    /** [methods] alternates names and JNI signatures, in the order of the method numbers. */
    @JvmStatic
    public fun register(name: String, check: Long, glue: Class<*>, vararg methods: String) {
        synchronized(classes) { classes[name] = ModuleClass(check, glue, methods) }
    }

    private val views = ArrayList<ViewGlue>()

    @JvmStatic
    public fun registerView(name: String, check: Long, glue: ViewGlue) {
        synchronized(classes) {
            views.add(glue)
            classes[name] = ModuleClass(check, null, emptyArray(), views.size)
        }
    }

    /** Where [applyViews] finds the View of a node and puts a new one. */
    public interface ViewNodes {
        public val context: Context

        /** `null` in tests. */
        public val whiskerView: View?

        /** `null` in tests. */
        public val frames: WhiskerFrameHost?

        public fun find(node: Long): ModuleView?

        public fun place(node: Long, created: ModuleView)
    }

    /** Applies the `OP_VIEWS` of a frame, whose format `mobile.rs` describes. */
    @JvmStatic
    public fun applyViews(frame: ByteBuffer, nodes: ViewNodes): Unit = orCrash {
        val reader = ModuleReader(frame)
        val changed = ArrayList<ModuleView>()
        var hasAppliedProps = false
        while (reader.hasMore) {
            val node = reader.integer()
            val member = reader.position()
            val end = reader.position().let { reader.offset + it }
            if (member < 0 && !hasAppliedProps) {
                hasAppliedProps = true
                finishProps(changed)
            }
            if (member == CANCEL or Int.MIN_VALUE) {
                cancel(reader.integer())
                continue
            }
            val target = if (member == 0) createView(node, reader, nodes) else nodes.find(node)
            if (target != null) {
                if (member > 0) target.glue.run(target, member, reader)
                if (member < 0) target.glue.run(target, member and Int.MAX_VALUE, reader)
                if (member >= 0 && !target.hasNewProps) {
                    target.hasNewProps = true
                    changed.add(target)
                }
            }
            reader.offset = end
        }
        if (!hasAppliedProps) finishProps(changed)
    }

    /** The size of a View that may not exist yet. */
    internal fun measure(request: WhiskerMeasureRequest): WhiskerMeasuredSize {
        val reader = ModuleReader((request.payload as WhiskerValue.Bytes).value)
        val glue = synchronized(classes) { views[reader.position() - 1] }
        val available = when (request.availableWidthKind) {
            WhiskerAvailableSpace.DEFINITE -> request.availableWidth?.coerceAtLeast(0f)
            WhiskerAvailableSpace.MIN_CONTENT -> 0f
            WhiskerAvailableSpace.MAX_CONTENT -> null
        }
        val scaleFactor = reader.number()
        val space = MeasureSpace((request.knownWidth ?: available)?.toDouble(), scaleFactor)
        val size = try {
            glue.measure(reader, space)
        } catch (thrown: Throwable) {
            crash(thrown)
        }
        return WhiskerMeasuredSize(size.width.toFloat(), size.height.toFloat())
    }

    private fun finishProps(changed: List<ModuleView>) {
        for (view in changed) {
            view.hasNewProps = false
            view.propsApplied()
        }
    }

    private fun createView(node: Long, reader: ModuleReader, nodes: ViewNodes): ModuleView? {
        val id = reader.integer()
        val glue = synchronized(classes) { views.getOrNull(reader.integer().toInt() - 1) } ?: return null
        val frames = nodes.frames?.let(::ViewFrames)
        val created = glue.create(ViewContext(nodes.context, nodes.whiskerView).also { it.frames = frames })
        created.glue = glue
        created.frames = frames
        AppEventReceivers.add(created)
        created.connect(id)
        nodes.place(node, created)
        return created
    }

    /** The number of the operation that cancels an `async` one. */
    private const val CANCEL = 2

    /** Ends a View whose node is gone. */
    @JvmStatic
    public fun closeView(view: ModuleView) {
        view.ended = true
        AppEventReceivers.remove(view)
        view.frames?.end()
        if (view.running == 0) return orCrash { view.close() }
        for ((call, started) in calls.filterValues { it.target === view }) {
            started.job.cancel()
            finish(call, true, 0, describe(ModuleError.Detached()))
        }
    }

    @JvmStatic
    @JvmName("resolve")
    internal fun resolve(name: String): ModuleClass? = synchronized(classes) { classes[name] }

    @JvmStatic
    public fun attach(id: Long, created: ModuleObject) {
        val slot = id.toInt()
        if (slot >= objects.size) {
            val size = maxOf(objects.size * 2, slot + 1)
            objects = objects.copyOf(size)
            ids = ids.copyOf(size)
        }
        objects[slot] = created
        ids[slot] = id
        AppEventReceivers.add(created)
        created.connect(id)
    }

    /** The number that ends the object instead of calling a handler. */
    internal const val END: Int = -1

    /** Calls a handler of the Rust object by its number, from any thread. */
    @JvmStatic
    public fun notify(from: ModuleInstance, handler: Int, arguments: ModuleWriter) {
        if (from.ended) return
        if (from.id == 0L) {
            synchronized(from.waiting) {
                if (from.id == 0L) {
                    from.waiting.add(handler to arguments)
                    return
                }
            }
        }
        arguments.send(from.id, handler)
    }

    internal fun interface Notify {
        fun send(id: Long, handler: Int, arguments: ByteArray, count: Int)
    }

    /** Replaced in tests. */
    internal var send: Notify = Notify(::nativeNotify)

    @JvmStatic
    private external fun nativeNotify(id: Long, handler: Int, arguments: ByteArray, count: Int)

    // Calls with an answer only happen on the UI thread, so they share this memory.
    private val asking = ModuleWriter()
    private var answer = ByteArray(256)
    private var answered = ModuleReader(answer)

    /** Calls a handler with an answer by its number. `null` when the Rust object is gone. */
    public inline fun <T : Any> ask(
        from: ModuleInstance,
        handler: Int,
        write: ModuleWriter.() -> Unit,
        read: ModuleReader.() -> T,
    ): T? {
        arguments().write()
        return answer(from, handler)?.read()
    }

    /** Calls a handler that takes a surface and returns `Done`. */
    public inline fun ask(
        from: ModuleInstance,
        handler: Int,
        surface: Surface,
        write: ModuleWriter.() -> Unit,
    ) {
        arguments().write()
        askWithSurface(from, handler, surface)
    }

    @PublishedApi
    internal fun askWithSurface(from: ModuleInstance, handler: Int, surface: Surface) {
        if (canAsk(from)) asking.ask(from.id, handler, surface)
    }

    private fun canAsk(from: ModuleInstance): Boolean {
        if (from.ended) return false
        check(from.id != 0L) { "a constructor cannot call a handler with an answer" }
        return true
    }

    /** Where the arguments for [answer] go. */
    @PublishedApi
    internal fun arguments(): ModuleWriter = asking.apply { restart() }

    @PublishedApi
    internal fun answer(from: ModuleInstance, handler: Int): ModuleReader? {
        if (!canAsk(from)) return null
        val into = answer
        val length = asking.ask(from.id, handler, into)
        if (length < 0) return null
        if (length > answer.size) {
            answer = ByteArray(length)
            answered = ModuleReader(answer)
        }
        // Rust can call the Host, which can ask again and replace the array.
        if (into !== answer) ask.copy(answer)
        return answered.apply { offset = 0 }
    }

    internal interface Ask {
        /** Returns the length of the answer, which is only in [answer] when it fits, or -1. */
        fun ask(id: Long, handler: Int, arguments: ByteArray, count: Int, answer: ByteArray): Int

        /** Copies the last answer to the start of [into]. */
        fun copy(into: ByteArray)

        fun askWithSurface(id: Long, handler: Int, arguments: ByteArray, count: Int, surface: Surface)
    }

    /** Replaced in tests. */
    internal var ask: Ask = object : Ask {
        override fun ask(id: Long, handler: Int, arguments: ByteArray, count: Int, answer: ByteArray): Int =
            nativeAsk(id, handler, arguments, count, answer)

        override fun copy(into: ByteArray) = nativeAnswer(into)

        override fun askWithSurface(id: Long, handler: Int, arguments: ByteArray, count: Int, surface: Surface) =
            nativeAskWithSurface(id, handler, arguments, count, surface)
    }

    @JvmStatic
    private external fun nativeAsk(
        id: Long,
        handler: Int,
        arguments: ByteArray,
        count: Int,
        answer: ByteArray,
    ): Int

    @JvmStatic
    private external fun nativeAnswer(into: ByteArray)

    @JvmStatic
    private external fun nativeAskWithSurface(
        id: Long,
        handler: Int,
        arguments: ByteArray,
        count: Int,
        surface: Surface,
    )

    @JvmStatic
    public fun get(id: Long): ModuleObject {
        val slot = id.toInt()
        check(slot < ids.size && ids[slot] == id) { "no module object has the id $id" }
        return objects[slot]!!
    }

    @JvmStatic
    public fun close(id: Long) {
        val ended = get(id)
        objects[id.toInt()] = null
        ids[id.toInt()] = 0
        ended.ended = true
        AppEventReceivers.remove(ended)
        ended.closeWhenIdle()
    }

    private fun ModuleInstance.closeWhenIdle() {
        if (!ended || running > 0) return
        orCrash {
            when (this) {
                is ModuleObject -> close()
                is ModuleView -> close()
            }
        }
    }

    private class Started(val target: ModuleInstance, val job: Job)

    private val scope = MainScope()
    private val calls = HashMap<Long, Started>()

    /** Runs the [body] of an `async` method after the current Rust work. */
    @JvmStatic
    public fun start(id: Long, call: Long, body: suspend (ModuleObject) -> Any?) {
        val target = get(id)
        start(target, call) { body(target) }
    }

    /** Runs the [body] of an `async` operation of a View, also after the current Rust work. */
    @JvmStatic
    public fun start(target: ModuleInstance, call: Long, body: suspend () -> Any?) {
        target.running++
        val job = scope.launch {
            try {
                finish(call, body())
            } catch (thrown: Throwable) {
                finish(call, true, 0, describe(thrown))
            }
        }
        calls[call] = Started(target, job)
        job.invokeOnCompletion {
            calls.remove(call)
            target.running--
            target.closeWhenIdle()
        }
    }

    @JvmStatic
    public fun cancel(call: Long) {
        calls[call]?.job?.cancel()
    }

    private fun finish(call: Long, value: Any?) {
        when (value) {
            is Boolean -> finish(call, false, if (value) 1 else 0, null)
            is Int -> finish(call, false, value.toLong(), null)
            is Long -> finish(call, false, value, null)
            is Float -> finish(call, false, value.toDouble().toRawBits(), null)
            is Double -> finish(call, false, value.toRawBits(), null)
            Unit -> finish(call, false, 0, null)
            else -> finish(call, false, 0, value)
        }
    }

    /** The last argument is a `String`, a `ByteArray` or `null`. Replaced in tests. */
    internal var finish: (Long, Boolean, Long, Any?) -> Unit = ::nativeFinish

    @JvmStatic
    private external fun nativeFinish(call: Long, failed: Boolean, integer: Long, value: Any?)

    /** For methods that cannot report an error. */
    public inline fun orCrash(body: () -> Unit) {
        try {
            body()
        } catch (thrown: Throwable) {
            crash(thrown)
        }
    }

    /** Stops the app as if nothing had caught [thrown], so a crash report shows where it came from. */
    @JvmStatic
    public fun crash(thrown: Throwable): Nothing {
        val thread = Thread.currentThread()
        thread.uncaughtExceptionHandler?.uncaughtException(thread, thrown)
        Runtime.getRuntime().halt(10)
        throw thrown
    }

    /** One byte for the case of `ModuleError` or 3 for a [ModuleFailure], then the message. */
    @JvmStatic
    @JvmName("describe")
    internal fun describe(thrown: Throwable): ByteArray = when (thrown) {
        is ModuleError.Unavailable -> byteArrayOf(0)
        is ModuleError.Detached -> byteArrayOf(1)
        is ModuleError.Host -> byteArrayOf(2) + thrown.message.toByteArray()
        is ModuleFailure -> byteArrayOf(3) + ModuleWriter().apply {
            text(thrown.toString())
            thrown.whiskerWrite(this)
        }.finish()
        // `OutOfMemoryError` and the like leave the process in an unknown state.
        is Error -> crash(thrown)
        else -> byteArrayOf(2) + thrown.toString().toByteArray()
    }
}

/** Reads what Rust packed. Used by generated code. */
public class ModuleReader internal constructor(bytes: ByteBuffer) {
    public constructor(bytes: ByteArray) : this(ByteBuffer.wrap(bytes))

    private val buffer = bytes.order(ByteOrder.LITTLE_ENDIAN)
    private var scratch = ByteArray(64)

    internal var offset: Int
        get() = buffer.position()
        set(value) {
            buffer.position(value)
        }

    internal val hasMore: Boolean
        get() = buffer.hasRemaining()

    public fun bool(): Boolean = buffer.get() != 0.toByte()

    public fun position(): Int = buffer.getInt()

    public fun f32(): Float = buffer.getFloat()

    public fun integer(): Long = buffer.getLong()

    public fun number(): Double = buffer.getDouble()

    public fun text(): String {
        val length = position()
        if (length > scratch.size) scratch = ByteArray(length)
        buffer.get(scratch, 0, length)
        return String(scratch, 0, length, Charsets.UTF_8)
    }

    public fun byteArray(): ByteArray = ByteArray(position()).also { buffer.get(it) }

    /** The memory of the frame itself, which is only valid during the call. */
    public fun bytes(): ByteBuffer {
        val end = position().let { offset + it }
        val all = buffer.limit()
        buffer.limit(end)
        val taken = buffer.slice().asReadOnlyBuffer()
        buffer.limit(all)
        offset = end
        return taken
    }

    public inline fun <T : Any> optional(read: (ModuleReader) -> T): T? = if (bool()) read(this) else null

    public inline fun <T> list(read: (ModuleReader) -> T): List<T> = List(position()) { read(this) }

    public inline fun <T> map(read: (ModuleReader) -> T): Map<String, T> {
        val count = position()
        return LinkedHashMap<String, T>().apply {
            repeat(count) { put(text(), read(this@ModuleReader)) }
        }
    }

    /** A collection in a frame, where the length in bytes comes first. */
    public fun packed(): ModuleReader = apply { position() }
}

/** Packs values for Rust. Used by generated code. */
public class ModuleWriter(capacity: Int = 256) {
    private var bytes = ByteArray(capacity)
    private var length = 0

    public fun bool(value: Boolean) {
        reserve(1)
        bytes[length++] = if (value) 1 else 0
    }

    public fun position(value: Int) {
        reserve(4)
        for (shift in 0..24 step 8) bytes[length++] = (value ushr shift).toByte()
    }

    public fun i32(value: Int): Unit = position(value)

    public fun i64(value: Long) {
        position(value.toInt())
        position((value ushr 32).toInt())
    }

    public fun f32(value: Float): Unit = position(value.toRawBits())

    public fun f64(value: Double): Unit = i64(value.toRawBits())

    public fun text(value: String): Unit = bytes(value.toByteArray())

    public fun bytes(value: ByteArray) {
        position(value.size)
        reserve(value.size)
        value.copyInto(bytes, length)
        length += value.size
    }

    public inline fun <T : Any> optional(value: T?, write: (T) -> Unit) {
        bool(value != null)
        if (value != null) write(value)
    }

    public inline fun <T> list(items: List<T>, write: (T) -> Unit) {
        position(items.size)
        for (item in items) write(item)
    }

    public inline fun <T> map(entries: Map<String, T>, write: (T) -> Unit) {
        position(entries.size)
        for ((key, value) in entries) {
            text(key)
            write(value)
        }
    }

    public fun finish(): ByteArray = bytes.copyOf(length)

    internal fun restart() {
        length = 0
    }

    internal fun ask(id: Long, handler: Int, answer: ByteArray): Int =
        ModuleGlue.ask.ask(id, handler, bytes, length, answer)

    internal fun ask(id: Long, handler: Int, surface: Surface): Unit =
        ModuleGlue.ask.askWithSurface(id, handler, bytes, length, surface)

    internal fun send(id: Long, handler: Int): Unit = ModuleGlue.send.send(id, handler, bytes, length)

    private fun reserve(count: Int) {
        if (length + count > bytes.size) {
            bytes = bytes.copyOf(maxOf(bytes.size * 2, length + count))
        }
    }
}
