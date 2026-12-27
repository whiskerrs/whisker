package rs.whisker.module

import kotlinx.coroutines.Job
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.launch
import rs.whisker.runtime.WhiskerApplication

/** The generated glue of one class. Read by `whisker_module_android.c`. */
public class ModuleClass internal constructor(
    @JvmField internal val check: Long,
    @JvmField internal val glue: Class<*>,
    @JvmField internal val methods: Array<out String>,
)

/** Used by generated code. Not an API for module authors. */
public object ModuleGlue {
    private val classes = HashMap<String, ModuleClass>()

    // Slots of the ids Rust hands out, which carry a generation in the upper half.
    private var objects = arrayOfNulls<ModuleObject>(16)
    private var ids = LongArray(16)

    @JvmStatic
    public val context: ModuleContext by lazy(LazyThreadSafetyMode.NONE) {
        ModuleContext(
            checkNotNull(WhiskerApplication.appContext) {
                "Whisker has no application context yet"
            },
        )
    }

    /** [methods] alternates names and JNI signatures, in the order of the method numbers. */
    @JvmStatic
    public fun register(name: String, check: Long, glue: Class<*>, vararg methods: String) {
        synchronized(classes) { classes[name] = ModuleClass(check, glue, methods) }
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
        synchronized(created.waiting) {
            for ((handler, arguments) in created.waiting) arguments.send(id, handler)
            created.waiting.clear()
            created.id = id
        }
    }

    /** The number that ends the object instead of calling a handler. */
    internal const val END: Int = -1

    /** Calls a handler of the Rust object by its number, from any thread. */
    @JvmStatic
    public fun notify(from: ModuleObject, handler: Int, arguments: ModuleWriter) {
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
        ended.closeWhenIdle()
    }

    private fun ModuleObject.closeWhenIdle() {
        if (ended && running == 0) orCrash { close() }
    }

    private val scope = MainScope()
    private val calls = HashMap<Long, Job>()

    /** Runs the [body] of an `async` method after the current Rust work. */
    @JvmStatic
    public fun start(id: Long, call: Long, body: suspend (ModuleObject) -> Any?) {
        val target = get(id)
        target.running++
        val job = scope.launch {
            try {
                finish(call, body(target))
            } catch (thrown: Throwable) {
                finish(call, true, 0, describe(thrown))
            }
        }
        calls[call] = job
        job.invokeOnCompletion {
            calls.remove(call)
            target.running--
            target.closeWhenIdle()
        }
    }

    @JvmStatic
    public fun cancel(call: Long) {
        calls[call]?.cancel()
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

    /** One byte for the case of `ModuleError`, then the message. */
    @JvmStatic
    @JvmName("describe")
    internal fun describe(thrown: Throwable): ByteArray = when (thrown) {
        is ModuleError.Unavailable -> byteArrayOf(0)
        is ModuleError.Detached -> byteArrayOf(1)
        is ModuleError.Host -> byteArrayOf(2) + thrown.message.toByteArray()
        // `OutOfMemoryError` and the like leave the process in an unknown state.
        is Error -> crash(thrown)
        else -> byteArrayOf(2) + thrown.toString().toByteArray()
    }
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

    public fun text(value: String) {
        val encoded = value.toByteArray()
        position(encoded.size)
        reserve(encoded.size)
        encoded.copyInto(bytes, length)
        length += encoded.size
    }

    public inline fun <T : Any> optional(value: T?, write: (T) -> Unit) {
        bool(value != null)
        if (value != null) write(value)
    }

    public fun finish(): ByteArray = bytes.copyOf(length)

    internal fun send(id: Long, handler: Int): Unit = ModuleGlue.send.send(id, handler, bytes, length)

    private fun reserve(count: Int) {
        if (length + count > bytes.size) {
            bytes = bytes.copyOf(maxOf(bytes.size * 2, length + count))
        }
    }
}
