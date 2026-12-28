package rs.whisker.module

import android.app.Activity
import android.content.Context
import android.view.View
import rs.whisker.runtime.WhiskerAppContext

/** What a module's class receives when Rust creates it. */
public class ModuleContext(public val applicationContext: Context) {
    /** The Activity of the frontmost Whisker view, or `null` when there is none. */
    public val currentActivity: Activity?
        get() = WhiskerAppContext.shared.currentActivity
}

/** The space that layout has for the content of a View, in dp. */
public class MeasureSpace(
    /** `null` without a limit. `0.0` asks for the narrowest width the content can have. */
    public val maxWidth: Double?,
    /** The pixels of one dp. */
    public val scaleFactor: Double,
)

/** In dp. */
public data class Size(public val width: Double, public val height: Double)

/** What a View's class receives when Whisker places it. */
public class ViewContext(
    /** The Context of the screen, for creating Android views. */
    public val context: Context,
) {
    public val applicationContext: Context
        get() = context.applicationContext

    /** The Activity of the frontmost Whisker view, or `null` when there is none. */
    public val currentActivity: Activity?
        get() = WhiskerAppContext.shared.currentActivity
}

/** What Whisker keeps for each object a class of a module implements. */
public sealed class ModuleInstance {
    /** How many `suspend` methods run. */
    internal var running = 0

    /** Handlers do nothing from then on. */
    @Volatile
    internal var ended = false

    /** 0 until Rust knows the object. */
    @Volatile
    internal var id = 0L

    /** What the handlers were called with before that. Also the lock for connecting the object. */
    internal val waiting = ArrayList<Pair<Int, ModuleWriter>>(0)

    internal fun connect(id: Long) {
        synchronized(waiting) {
            for ((handler, arguments) in waiting) arguments.send(id, handler)
            waiting.clear()
            this.id = id
        }
    }
}

/** The base of every class generated for a `#[whisker::view]`. */
public abstract class ModuleView : ModuleInstance() {
    /** What appears on screen. Whisker sets its size and position. */
    public abstract val view: View

    internal lateinit var glue: ViewGlue
    internal var hasNewProps = false

    /** Runs after all props of one frame. */
    public open fun propsApplied() {}

    /**
     * Releases what the object holds. Runs once, when the View has left the screen and its
     * `suspend` operations, which that cancels, have finished.
     */
    public open fun close() {}
}

/** The base of every class generated for a `#[whisker::module]`. */
public abstract class ModuleObject : ModuleInstance() {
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
