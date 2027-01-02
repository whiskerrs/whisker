package rs.whisker.module

import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import android.view.View
import android.widget.FrameLayout
import java.lang.ref.WeakReference
import rs.whisker.runtime.AttachedViews
import rs.whisker.runtime.WhiskerFrameClient
import rs.whisker.runtime.WhiskerFrameHost

/**
 * What a module's class receives when Rust creates it.
 *
 * It belongs to the window that Rust created the object in, which is one `WhiskerView`. An object
 * in `runtime_local!` has no window, so its context follows the frontmost one.
 */
public class ModuleContext internal constructor(
    public val applicationContext: Context,
    private val window: WeakReference<View>?,
) {
    /** Follows the frontmost window. */
    public constructor(applicationContext: Context) : this(applicationContext, null)

    /** The `WhiskerView` of the window, or `null` while there is none on screen. */
    public val whiskerView: View?
        get() = if (window == null) AttachedViews.frontmost else window.get()?.takeIf { it in AttachedViews }

    /** The Activity of the window, or `null` while there is none on screen. */
    public val currentActivity: Activity?
        get() = whiskerView?.context?.findActivity()
}

/** Dialogs, Compose, and themes wrap the Activity. */
private tailrec fun Context.findActivity(): Activity? = when (this) {
    is Activity -> this
    is ContextWrapper -> baseContext?.findActivity()
    else -> null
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

/** What [ViewContext.requestFrame] calls. */
public fun interface FrameCallback {
    /** [time] is in seconds. */
    public fun onFrame(time: Double)
}

/** What a View's class receives when Whisker places it. */
public class ViewContext internal constructor(
    /** The Context of the screen, for creating Android views. */
    public val context: Context,
    /** The `WhiskerView` that the View is placed in. `null` in tests. */
    public val whiskerView: View?,
    private var ownContainer: View?,
) {
    private var isInTest = false

    /** For tests, where the [container] is an empty View. */
    public constructor(context: Context) : this(context, null, null) {
        isInTest = true
    }

    /**
     * Shows the children of a `#[whisker::view(children)]`. The class adds it to its own view
     * before the constructor returns, where it fills its parent unless the class gives it other
     * layout parameters.
     */
    public val container: View
        get() {
            if (isInTest && ownContainer == null) ownContainer = FrameLayout(context)
            return checkNotNull(ownContainer) { "only a `#[whisker::view(children)]` has a `container`" }
        }

    public val applicationContext: Context
        get() = context.applicationContext

    /** The Activity that the View is placed in, or `null` when there is none. */
    public val currentActivity: Activity?
        get() = context.findActivity()

    internal var frames: ViewFrames? = null

    /**
     * Calls [callback] once before Whisker's own update of the next frame, unless the View has
     * ended by then. A lambda is a new object each time, so a View that draws all the time should
     * keep one.
     */
    public fun requestFrame(callback: FrameCallback) {
        frames?.request(callback)
    }
}

/** The frames that one View asked for. */
internal class ViewFrames(private val host: WhiskerFrameHost) : WhiskerFrameClient {
    private var waiting = ArrayList<FrameCallback>(1)
    private var spare: ArrayList<FrameCallback>? = null
    private var ended = false

    fun request(callback: FrameCallback) {
        if (ended) return
        waiting.add(callback)
        if (waiting.size == 1) host.requestViewFrame(this)
    }

    fun end() {
        ended = true
        waiting.clear()
    }

    override fun runWhiskerFrame(frameTimeNanos: Long) {
        val due = waiting
        waiting = spare ?: ArrayList(1)
        spare = null
        for (index in due.indices) {
            if (!ended) due[index].onFrame(frameTimeNanos / 1e9)
        }
        due.clear()
        spare = due
    }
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
    internal var frames: ViewFrames? = null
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
