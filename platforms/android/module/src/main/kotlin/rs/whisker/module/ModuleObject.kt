package rs.whisker.module

import android.app.Activity
import android.content.Context
import rs.whisker.runtime.WhiskerAppContext

/** What a module's class receives when Rust creates it. */
public class ModuleContext(public val applicationContext: Context) {
    /** The Activity of the frontmost Whisker view, or `null` when there is none. */
    public val currentActivity: Activity?
        get() = WhiskerAppContext.shared.currentActivity
}

/** The base of every class generated for a `#[whisker::module]`. */
public abstract class ModuleObject {
    internal var running = 0
    internal var ended = false

    /** 0 until Rust knows the object. */
    @Volatile
    internal var id = 0L

    /** What the handlers were called with before that. Also the lock for connecting the object. */
    internal val waiting = ArrayList<Pair<Int, ModuleWriter>>(0)

    /**
     * Releases what the object holds. Runs once, whichever side ends the object,
     * and after its `suspend` methods have finished.
     */
    public abstract fun close()

    /**
     * Ends the object, from any thread. Handlers called before this still run, later ones do
     * not. Its running `suspend` methods are cancelled, and `close` runs after them.
     */
    protected fun end(): Unit = ModuleGlue.notify(this, ModuleGlue.END, ModuleWriter(0))
}
