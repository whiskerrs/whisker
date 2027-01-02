package rs.whisker.module

import android.content.Context
import android.os.Looper
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.launch
import rs.whisker.runtime.WhiskerApplication

/** The app's Rust code. Implemented by generated code. */
public interface RustLibrary {
    /** Registers the modules and loads the library, on the UI thread. Works several times. */
    public fun load()
}

/** Names the handlers without `&self` of one module. Used by generated code. */
public class ModuleClassHandlers(internal val name: String, internal val check: Long)

/** Starts Rust for a handler without `&self`, which the platform can call before any Activity. */
internal object RustStart {
    private const val LIBRARY = "rs.whisker.runtime.generated.AppRustLibrary"

    private val scope = MainScope()
    private val waiting = ArrayDeque<() -> Unit>()

    @Volatile
    private var isStarted = false

    /**
     * Runs [call] now, or after the earlier ones once Rust has started. Works from any thread.
     * Throws when this app cannot start Rust yet.
     */
    fun whenStarted(context: Context, call: () -> Unit) {
        if (!isStarted) {
            findLibrary(context)
            synchronized(waiting) {
                if (!isStarted) {
                    waiting.add(call)
                    if (waiting.size == 1) scope.launch { start(context) }
                    return
                }
            }
        }
        call()
    }

    /** Returns once Rust has started, on the UI thread. */
    fun start(context: Context) {
        check(Looper.myLooper() == Looper.getMainLooper()) {
            "a handler that the Host waits for is only called on the UI thread"
        }
        if (isStarted) return
        WhiskerApplication.initialize(context)
        findLibrary(context).load()
        startRuntime()
        finish()
    }

    /** Runs what waits, on the UI thread, once the runtime exists. */
    fun finish() {
        while (true) {
            val next = synchronized(waiting) {
                val next = waiting.removeFirstOrNull()
                if (next == null) isStarted = true
                next
            }
            (next ?: return)()
        }
    }

    /** Replaced in tests. */
    internal var findLibrary: (Context) -> RustLibrary = { context ->
        val library = try {
            Class.forName(LIBRARY, true, context.classLoader)
        } catch (missing: ClassNotFoundException) {
            throw IllegalStateException("only an app that Whisker generates can start Rust without a WhiskerView", missing)
        }
        library.getField("INSTANCE").get(null) as RustLibrary
    }

    /** Replaced in tests. */
    internal var startRuntime: () -> Unit = ModuleGlue::startRuntime

    /** For tests. */
    internal fun reset() {
        isStarted = false
    }
}
