package rs.whisker.runtime

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.view.Choreographer
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import androidx.core.view.ViewCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.findViewTreeLifecycleOwner
import java.nio.ByteBuffer
import rs.whisker.runtime.WhiskerValue
import rs.whisker.runtime.bridge.AndroidFrameBatch
import rs.whisker.runtime.bridge.AndroidHostCapabilities
import rs.whisker.runtime.bridge.MobileAbi
import rs.whisker.runtime.input.normalizePointerInput
import rs.whisker.runtime.measure.HostMeasurementProvider
import rs.whisker.runtime.measure.HostMeasureBatchAbi
import rs.whisker.runtime.measure.HostMeasureBatchResponse
import rs.whisker.runtime.module.HostModuleDispatcher
import rs.whisker.runtime.module.PendingModuleEvent
import rs.whisker.runtime.module.PendingModuleEvents
import rs.whisker.runtime.paint.HostRasterResourceStore
import rs.whisker.runtime.paint.fitsNestedBackdropBudget
import rs.whisker.runtime.paint.paintBoundsMissCrop
import rs.whisker.runtime.paint.unionPaintBounds
import rs.whisker.runtime.resource.HostResourceAbiEvent
import rs.whisker.runtime.resource.HostResourceChannel
import rs.whisker.runtime.resource.HostRasterSource
import rs.whisker.runtime.resource.HostResourceService
import rs.whisker.runtime.resource.HostResourceSnapshot
import rs.whisker.runtime.scene.BackdropChange
import rs.whisker.runtime.scene.BackdropDependency
import rs.whisker.runtime.scene.BackdropRegistry
import rs.whisker.runtime.scene.HostElementBootstrap
import rs.whisker.runtime.scene.HostNode
import rs.whisker.runtime.scene.HostScene
import rs.whisker.runtime.scene.HostSceneOperation

private const val HOST_APPLY_ACCEPTED = MobileAbi.APPLY_ACCEPTED
private const val HOST_APPLY_REJECTED = MobileAbi.APPLY_REJECTED

/** Logical pixels one mouse wheel notch moves. */
private const val WHEEL_STEP = 48f

private class ScrollOffsetBatch(val nodes: LongArray, val offsets: FloatArray)

/** The single Android View that owns a Whisker runtime and its native scene. */
class WhiskerView(context: Context) :
    WhiskerContainerView(context),
    Choreographer.FrameCallback,
    WhiskerFrameHost,
    WhiskerRuntimeOwner {
    override val runtimeContext: Context
        get() = context

    private val choreographer = Choreographer.getInstance()
    private var nativeHandle = 0L
    private var creatingRuntime = false
    private var runtimePaused = false
    private var permanentlyDestroyed = false
    private var lifecycleOwner: LifecycleOwner? = null
    private val lifecycleObserver = LifecycleEventObserver { owner, event ->
        if (event == Lifecycle.Event.ON_DESTROY && owner === lifecycleOwner) {
            destroyRuntime(permanent = true)
        }
    }
    private var frameScheduled = false
    private var runningFrame = false
    // Android's own animations, such as the progress of a back gesture, reach a frame only when they run before it.
    private val moveFrameLast = Runnable {
        if (frameScheduled) {
            choreographer.removeFrameCallback(this)
            choreographer.postFrameCallback(this)
        }
    }
    private var windowVisible = true
    private var viewFrames = ArrayList<WhiskerFrameClient>()
    private var spareViewFrames: ArrayList<WhiskerFrameClient>? = null
    private var runningViewFrames = false
    private val mainHandler = Handler(Looper.getMainLooper())
    private var backgroundDriveScheduled = false
    private val backgroundDrive = Runnable {
        backgroundDriveScheduled = false
        if (nativeHandle != 0L && !runtimePaused && isAttachedToWindow && !windowVisible) {
            nativeDriveBackground(nativeHandle)
        }
    }
    private val elements = WhiskerElementRegistry.newBindings()
    private val measurements = HostMeasurementProvider(context, elements)
    private val bootstrap = HostElementBootstrap(elements)
    private val rasterResources = HostRasterResourceStore()
    private val dirtyScrollOffsets = LinkedHashMap<Long, FloatArray>()
    private val emptyScrollNodes = LongArray(0)
    private val emptyScrollOffsets = FloatArray(0)
    private val scene = HostScene(
        this,
        context,
        ::dispatchElementEvent,
        ::recordScrollOffset,
        { node -> dirtyScrollOffsets.remove(node) },
        rasterResources,
        elements,
        measurements.preparedParagraphs,
    )
    private val resourceService = HostResourceService(
        rasterResources,
        ::handleResourceEvent,
        { path -> context.assets.open(path) },
    )
    private val resourceChannel = HostResourceChannel(resourceService)
    private var resourceEventObserver: ((HostResourceSnapshot) -> Unit)? = null
    private val modules = HostModuleDispatcher(::nativeResolveModule)
    private var backdropCaptureTarget: HostNode? = null
    private var backdropCaptureReached = false
    private val backdropCaptureInlineNodes = HashSet<View>()
    private var backdropCaptureNestedVisits = 0
    private val backdropNodes = BackdropRegistry<View>(
        parentOf = { it.parent as? View },
        drawsBefore = { parent, first, second ->
            val group = parent as ViewGroup
            val firstIndex = group.indexOfChild(first)
            firstIndex >= 0 && firstIndex < group.indexOfChild(second)
        },
        paintsBefore = { parent, child ->
            val node = parent as? HostNode
            node == null || node.paintsBeforeChild(child)
        },
    )
    private var invalidatingBackdrops = false

    // The node whose RenderNode properties are being set, and what kind they are. Android reports
    // a property change through onDescendantInvalidated synchronously from inside the setter.
    private var propertyChangeSource: View? = null
    private var propertyChangeKind = BackdropChange.Content
    private var boundsChangeSource: View? = null
    private var boundsBeforeChange: FloatArray? = null
    private val pendingContinuousEvents = PendingContinuousEvents()
    private var continuousEventFlushPending = false
    private val pendingModuleEvents = PendingModuleEvents()
    private val moduleEventFlush = Runnable {
        val pending = pendingModuleEvents.drain(moduleEventSinkEpoch)
        if (pending.isEmpty()) return@Runnable
        scene.dispatchOrDefer {
            val handle = nativeHandle
            if (handle == 0L) return@dispatchOrDefer
            var dispatched = false
            pending.forEach { moduleEvent ->
                dispatched = nativeDispatchModuleEvent(
                    handle,
                    moduleEvent.module,
                    moduleEvent.event,
                    moduleEvent.payload,
                ) || dispatched
            }
            if (dispatched) requestFrameFromNative()
        }
    }
    private var moduleEventSinkEpoch = 0L
    private val continuousEventFlush = Runnable {
        val pending = pendingContinuousEvents.drain()
        if (nativeHandle == 0L || pending.isEmpty()) return@Runnable
        pending.forEach(::dispatchElementEventNow)
        requestFrameFromNative()
    }

    init {
        WhiskerApplication.initialize(context)
        setBackgroundColor(Color.TRANSPARENT)
        clipChildren = false
    }

    internal val isRecordingBackdrop: Boolean
        get() = backdropCaptureTarget != null

    /** False when an ancestor of [target] is a View whose child drawing capture cannot intercept. */
    internal fun canRecordBackdrop(target: HostNode): Boolean {
        var current = target.parent
        while (current is HostNode) current = current.parent
        return current === this
    }

    /** Records only content painted before [target] in Host draw order; returns the nested recordings' visits. */
    internal fun recordBackdrop(canvas: Canvas, target: HostNode): Int {
        check(backdropCaptureTarget == null)
        // Earlier backdrops replay inline because their View RenderNodes, which hold their own
        // captures, would make N stacked backdrops a 2^N node DAG for HWUI's prepareTree.
        var current = target.parent
        while (current is HostNode) {
            backdropCaptureInlineNodes.add(current)
            current = current.parent
        }
        backdropNodes.collectAllPathsInto(backdropCaptureInlineNodes)
        backdropCaptureTarget = target
        backdropCaptureReached = false
        backdropCaptureNestedVisits = 0
        try {
            super.draw(canvas)
            return backdropCaptureNestedVisits
        } finally {
            backdropCaptureTarget = null
            backdropCaptureReached = false
            backdropCaptureNestedVisits = 0
            backdropCaptureInlineNodes.clear()
        }
    }

    /** Reserves [visits] for an earlier recording drawn into the current capture, if they fit. */
    internal fun admitNestedBackdropRecording(visits: Int): Boolean {
        if (!fitsNestedBackdropBudget(backdropCaptureNestedVisits, visits)) return false
        backdropCaptureNestedVisits += visits
        return true
    }

    /** Replays target ancestors and earlier backdrop chains inline; null keeps the normal path. */
    internal fun drawBackdropCaptureChild(canvas: Canvas, child: View): Boolean? {
        val target = backdropCaptureTarget ?: return null
        if (child === target) backdropCaptureReached = true
        if (backdropCaptureReached) return false
        if (child.visibility != VISIBLE) return false
        if (child !in backdropCaptureInlineNodes) {
            // A clipped subtree outside the recording crop adds no pixels, only prepareTree work.
            if (
                canvas.isHardwareAccelerated &&
                child is HostNode &&
                child.hasOverflowClip() &&
                child.matrix.isIdentity &&
                (Build.VERSION.SDK_INT < 29 || child.animationMatrix == null) &&
                canvas.quickReject(
                    child.left.toFloat(),
                    child.top.toFloat(),
                    child.right.toFloat(),
                    child.bottom.toFloat(),
                )
            ) {
                return false
            }
            return null
        }
        if (!canvas.isHardwareAccelerated) return null
        val save = canvas.save()
        canvas.translate(child.left.toFloat(), child.top.toFloat())
        if (Build.VERSION.SDK_INT >= 29) child.animationMatrix?.let(canvas::concat)
        if (!child.matrix.isIdentity) canvas.concat(child.matrix)
        if (child.alpha < 1f) {
            canvas.saveLayerAlpha(
                0f,
                0f,
                child.width.toFloat(),
                child.height.toFloat(),
                (child.alpha * 255).toInt(),
            )
        }
        canvas.translate(-child.scrollX.toFloat(), -child.scrollY.toFloat())
        child.draw(canvas)
        canvas.restoreToCount(save)
        return false
    }

    override fun drawChild(canvas: Canvas, child: View, drawingTime: Long): Boolean =
        drawBackdropCaptureChild(canvas, child) ?: super.drawChild(canvas, child, drawingTime)

    internal fun updateBackdropNode(node: HostNode, active: Boolean) {
        backdropNodes.update(node, active)
    }

    /**
     * Marks the following setter calls as changing only RenderNode properties of [node], so
     * backdrops below it can keep their recordings when nothing [node] paints before them is part
     * of one. Returns false (and marks nothing) when another change is already being marked; only
     * a true result must be paired with [endBackdropPropertyChange].
     */
    internal fun beginBackdropPropertyChange(node: View, kind: BackdropChange): Boolean {
        if (propertyChangeSource != null) return false
        propertyChangeSource = node
        propertyChangeKind = kind
        return true
    }

    internal fun endBackdropPropertyChange() {
        propertyChangeSource = null
        propertyChangeKind = BackdropChange.Content
    }

    /**
     * Notes where [node] paints before a setter moves it, so a crop it leaves still redraws. Only
     * a true result must be paired with [endBackdropBoundsChange].
     */
    internal fun beginBackdropBoundsChange(node: View): Boolean {
        if (boundsChangeSource != null || backdropNodes.isEmpty) return false
        boundsChangeSource = node
        boundsBeforeChange = clippedRootBounds(node)
        return true
    }

    internal fun endBackdropBoundsChange() {
        boundsChangeSource = null
        boundsBeforeChange = null
    }

    // Property-only changes (an ancestor's translation during a route transition) and repaints of
    // the content beneath do not re-record a backdrop node, so its baked offset and snapshot go stale.
    override fun onDescendantInvalidated(child: View, target: View) {
        super.onDescendantInvalidated(child, target)
        val change = if (target === propertyChangeSource) propertyChangeKind else BackdropChange.Content
        invalidateBackdropCaptures(target, change)
    }

    // A child added to or removed from the root changes what a backdrop recording references, and
    // the root does not report its own invalidation as a descendant one.
    override fun onViewAdded(child: View) {
        super.onViewAdded(child)
        invalidateBackdropCaptures(this)
    }

    override fun onViewRemoved(child: View) {
        super.onViewRemoved(child)
        invalidateBackdropCaptures(this)
    }

    private fun invalidateBackdropCaptures(
        target: View,
        change: BackdropChange = BackdropChange.Content,
    ) {
        if (invalidatingBackdrops || backdropCaptureTarget != null || backdropNodes.isEmpty) return
        invalidatingBackdrops = true
        try {
            var targetBoundsComputed = false
            var targetBounds: FloatArray? = null
            backdropNodes.forEachAffectedBy(target, change) { node, dependency ->
                when (dependency) {
                    BackdropDependency.Recapture -> (node as HostNode).invalidateBackdropCapture()
                    BackdropDependency.Reposition -> (node as HostNode).repositionBackdrop()
                    BackdropDependency.Redraw -> {
                        val backdropNode = node as HostNode
                        val crop = backdropNode.recordedBackdropCrop()
                        if (crop != null) {
                            if (!targetBoundsComputed) {
                                targetBoundsComputed = true
                                val after = clippedRootBounds(target)
                                // A setter reports its change after applying it, hiding the bounds it left.
                                targetBounds = if (target === boundsChangeSource) {
                                    unionPaintBounds(boundsBeforeChange, after)
                                } else {
                                    after
                                }
                            }
                            if (paintBoundsMissCrop(targetBounds, crop)) return@forEachAffectedBy
                        }
                        backdropNode.invalidate()
                    }
                }
            }
        } finally {
            invalidatingBackdrops = false
        }
    }

    /** Root-space `[left, top, right, bottom]` that [target] paints within, or null when unbounded. */
    private fun clippedRootBounds(target: View): FloatArray? {
        var host = target as? HostNode ?: return null
        // A scaled or rotated node still paints within its nearest clipping ancestor.
        if (
            host.scaleX != 1f || host.scaleY != 1f || host.rotation != 0f ||
            (Build.VERSION.SDK_INT >= 29 && host.animationMatrix != null)
        ) {
            var ancestor = host.parent as? View
            while (ancestor != null && ancestor !== this) {
                if (ancestor is HostNode && ancestor.hasOverflowClip()) {
                    host = ancestor
                    break
                }
                ancestor = ancestor.parent as? View
            }
        }
        // A child Host node can be translated anywhere; a lone mounted view stays in the content box.
        val bounded = host.hasOverflowClip() || (
            host.boxShadows.isEmpty() &&
                (host.childCount == 0 || (host.childCount == 1 && host.getChildAt(0) !is HostNode))
            )
        if (!bounded || host.width <= 0 || host.height <= 0) return null
        var x = 0f
        var y = 0f
        var current: View? = host
        while (current != null && current !== this) {
            if (current.scaleX != 1f || current.scaleY != 1f || current.rotation != 0f) return null
            if (Build.VERSION.SDK_INT >= 29 && current.animationMatrix != null) return null
            x += current.x - current.scrollX
            y += current.y - current.scrollY
            current = current.parent as? View
        }
        if (current !== this) return null
        return floatArrayOf(x, y, x + host.width, y + host.height)
    }

    override fun dispatchDraw(canvas: Canvas) {
        super.dispatchDraw(canvas)
        if (backdropCaptureTarget == null && continuousEventFlushPending) {
            continuousEventFlushPending = false
            mainHandler.post(continuousEventFlush)
        }
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        bindLifecycleOwner()
        WhiskerAppContext.pushRuntimeOwner(this)
        mountWhenSized()
        resumeRuntime()
    }

    override fun onSizeChanged(width: Int, height: Int, oldWidth: Int, oldHeight: Int) {
        super.onSizeChanged(width, height, oldWidth, oldHeight)
        invalidateBackdropCaptures(this)
        mountWhenSized()
        requestFrameFromNative()
    }

    private fun mountWhenSized() {
        if (
            !permanentlyDestroyed && nativeHandle == 0L && !creatingRuntime &&
            isAttachedToWindow && width > 0 && height > 0
        ) {
            moduleEventSinkEpoch += 1
            val sinkEpoch = moduleEventSinkEpoch
            WhiskerModuleEventCenter.installEventSink(this) { module, event, payload ->
                val shouldPost = pendingModuleEvents.offer(
                    PendingModuleEvent(sinkEpoch, module, event, payload),
                )
                if (shouldPost) {
                    mainHandler.post(moduleEventFlush)
                }
            }
            val density = resources.displayMetrics.density
            creatingRuntime = true
            val created = nativeCreate(
                width / density,
                height / density,
                density,
                AndroidHostCapabilities.current().wireValues(),
            )
            creatingRuntime = false
            if (permanentlyDestroyed) {
                if (created != 0L) nativeDestroy(created)
                return
            }
            nativeHandle = created
            if (nativeHandle != 0L) {
                runtimePaused = false
                requestFrameFromNative()
                // Module channels this runtime joined after another surface only reach it on the next inset dispatch.
                mainHandler.post { if (isAttachedToWindow) ViewCompat.requestApplyInsets(this) }
            } else {
                moduleEventSinkEpoch += 1
                WhiskerModuleEventCenter.installEventSink(this, null)
                Log.e("WhiskerView", "Unable to create the Rust runtime; see bootstrap diagnostics above")
            }
        }
    }

    override fun onDetachedFromWindow() {
        pauseRuntime()
        frameScheduled = false
        continuousEventFlushPending = false
        choreographer.removeFrameCallback(this)
        cancelBackgroundDrive()
        mainHandler.removeCallbacks(continuousEventFlush)
        pendingContinuousEvents.clear()
        WhiskerAppContext.popRuntimeOwner(this)
        super.onDetachedFromWindow()
    }

    /**
     * Permanently releases this View's Rust runtime and retained Host scene.
     *
     * A View without a ViewTreeLifecycleOwner is only paused when detached,
     * because Android does not distinguish temporary reparenting from final
     * removal at that callback. Its owner must call this method when the View
     * will not be attached again.
     */
    fun destroy() {
        check(Looper.myLooper() == Looper.getMainLooper()) {
            "WhiskerView.destroy() must run on the main thread"
        }
        destroyRuntime(permanent = true)
    }

    private fun bindLifecycleOwner() {
        val next = findViewTreeLifecycleOwner()
        if (next === lifecycleOwner) return
        lifecycleOwner?.lifecycle?.removeObserver(lifecycleObserver)
        lifecycleOwner = next
        next?.lifecycle?.addObserver(lifecycleObserver)
    }

    private fun pauseRuntime() {
        val handle = nativeHandle
        if (handle != 0L && !runtimePaused && nativePause(handle)) {
            runtimePaused = true
        }
    }

    private fun resumeRuntime() {
        val handle = nativeHandle
        if (handle != 0L && runtimePaused && nativeResume(handle)) {
            runtimePaused = false
            requestFrameFromNative()
        }
    }

    private fun destroyRuntime(permanent: Boolean = false) {
        permanentlyDestroyed = permanentlyDestroyed || permanent
        lifecycleOwner?.lifecycle?.removeObserver(lifecycleObserver)
        lifecycleOwner = null
        moduleEventSinkEpoch += 1
        WhiskerModuleEventCenter.installEventSink(this, null)
        val handle = nativeHandle
        nativeHandle = 0L
        runtimePaused = false
        if (handle != 0L) nativeDestroy(handle)
        frameScheduled = false
        continuousEventFlushPending = false
        choreographer.removeFrameCallback(this)
        cancelBackgroundDrive()
        mainHandler.removeCallbacks(continuousEventFlush)
        mainHandler.removeCallbacks(moduleEventFlush)
        scene.clear()
        viewFrames.clear()
        pendingContinuousEvents.clear()
        pendingModuleEvents.clear()
        WhiskerAppContext.popRuntimeOwner(this)
    }

    override fun onWindowVisibilityChanged(visibility: Int) {
        super.onWindowVisibilityChanged(visibility)
        windowVisible = visibility == View.VISIBLE
        if (windowVisible) {
            cancelBackgroundDrive()
            mountWhenSized()
            requestFrameFromNative()
        } else {
            frameScheduled = false
            continuousEventFlushPending = false
            choreographer.removeFrameCallback(this)
            mainHandler.removeCallbacks(continuousEventFlush)
            pendingContinuousEvents.clear()
            requestFrameFromNative()
        }
    }

    private fun cancelBackgroundDrive() {
        mainHandler.removeCallbacks(backgroundDrive)
        backgroundDriveScheduled = false
    }

    override fun dispatchTouchEvent(event: MotionEvent): Boolean {
        val childConsumed = super.dispatchTouchEvent(event)
        val runtimeReceived = dispatchPointerInput(event)
        return childConsumed || runtimeReceived
    }

    override fun dispatchGenericMotionEvent(event: MotionEvent): Boolean {
        if (event.actionMasked == MotionEvent.ACTION_SCROLL && dispatchWheel(event)) return true
        val childConsumed = super.dispatchGenericMotionEvent(event)
        val runtimeConsumed = dispatchPointerInput(event)
        return childConsumed || runtimeConsumed
    }

    /** Returns whether a catching listener took the wheel, which keeps it from native scroll views. */
    private fun dispatchWheel(event: MotionEvent): Boolean {
        val handle = nativeHandle
        if (handle == 0L) return false
        val deltaX = event.getAxisValue(MotionEvent.AXIS_HSCROLL) * WHEEL_STEP
        val deltaY = -event.getAxisValue(MotionEvent.AXIS_VSCROLL) * WHEEL_STEP
        if (deltaX == 0f && deltaY == 0f) return false
        val ctrlKey = (event.metaState and KeyEvent.META_CTRL_ON) != 0
        val scroller = if (ctrlKey) null else scene.wheelScroller(this, event.rawX, event.rawY, deltaX, deltaY)
        val density = resources.displayMetrics.density
        val scrollBatch = takeScrollOffsets()
        return nativeDispatchWheel(
            handle,
            event.eventTime.toDouble(),
            event.x / density,
            event.y / density,
            deltaX.toDouble(),
            deltaY.toDouble(),
            ctrlKey,
            scroller ?: 0L,
            scrollBatch?.nodes ?: emptyScrollNodes,
            scrollBatch?.offsets ?: emptyScrollOffsets,
        )
    }

    private fun dispatchPointerInput(event: MotionEvent): Boolean {
        val density = resources.displayMetrics.density
        val pointers = normalizePointerInput(event, density)
        pointers.forEach { pointer ->
            val handle = nativeHandle
            if (handle != 0L) {
                val scrollBatch = takeScrollOffsets()
                nativeDispatchPointer(
                    handle,
                    pointer.timestampMs,
                    pointer.event,
                    pointer.pointerId,
                    pointer.kind,
                    pointer.x,
                    pointer.y,
                    pointer.buttons,
                    pointer.changedButton,
                    scrollBatch?.nodes ?: emptyScrollNodes,
                    scrollBatch?.offsets ?: emptyScrollOffsets,
                )
            }
        }
        // Android requires the View that accepted ACTION_DOWN to retain the
        // complete stream. Listener consumption is a Rust routing result, not
        // an Android ownership decision, so receiving a normalized sample is
        // enough to claim it while the runtime is mounted.
        return nativeHandle != 0L && pointers.isNotEmpty()
    }

    private fun recordScrollOffset(node: Long, x: Float, y: Float) {
        val offset = dirtyScrollOffsets[node]
        if (offset == null) dirtyScrollOffsets[node] = floatArrayOf(x, y)
        else {
            offset[0] = x
            offset[1] = y
        }
    }

    private fun takeScrollOffsets(): ScrollOffsetBatch? {
        if (dirtyScrollOffsets.isEmpty()) return null
        val nodes = LongArray(dirtyScrollOffsets.size)
        val offsets = FloatArray(dirtyScrollOffsets.size * 2)
        dirtyScrollOffsets.entries.forEachIndexed { index, entry ->
            nodes[index] = entry.key
            offsets[index * 2] = entry.value[0]
            offsets[index * 2 + 1] = entry.value[1]
        }
        dirtyScrollOffsets.clear()
        return ScrollOffsetBatch(nodes, offsets)
    }

    /** Called from Rust through JNI. Safe even when the wake originates off-main. */
    fun requestFrameFromNative() {
        if (Looper.myLooper() != Looper.getMainLooper()) {
            mainHandler.post { requestFrameFromNative() }
            return
        }
        if (!isAttachedToWindow || runtimePaused || nativeHandle == 0L) return
        if (!windowVisible) {
            if (!backgroundDriveScheduled) {
                backgroundDriveScheduled = true
                mainHandler.post(backgroundDrive)
            }
            return
        }
        if (!isLaidOut) {
            post { requestFrameFromNative() }
            return
        }
        // The tick that follows the View frames picks up anything they wake.
        if (runningViewFrames) return
        if (!frameScheduled) {
            frameScheduled = true
            choreographer.postFrameCallback(this)
            if (!runningFrame) mainHandler.post(moveFrameLast)
        }
    }

    override fun doFrame(frameTimeNanos: Long) {
        frameScheduled = false
        val handle = nativeHandle
        if (handle == 0L) {
            mountWhenSized()
            return
        }
        runningFrame = true
        runViewFrames(frameTimeNanos)
        // Queued module events (such as the first safe-area insets) must land before this frame lays out.
        moduleEventFlush.run()
        val density = resources.displayMetrics.density
        val idle = nativeTick(
            handle,
            frameTimeNanos / 1_000_000.0,
            width / density,
            height / density,
            density,
        )
        measurements.endFrame()
        if (!idle || viewFrames.isNotEmpty()) requestFrameFromNative()
        runningFrame = false
    }

    override fun requestViewFrame(view: WhiskerFrameClient) {
        if (view !in viewFrames) viewFrames.add(view)
        requestFrameFromNative()
    }

    private fun runViewFrames(frameTimeNanos: Long) {
        if (viewFrames.isEmpty()) return
        val due = viewFrames
        viewFrames = spareViewFrames ?: ArrayList()
        spareViewFrames = null
        runningViewFrames = true
        try {
            for (index in due.indices) due[index].runWhiskerFrame(frameTimeNanos)
        } finally {
            runningViewFrames = false
        }
        due.clear()
        spareViewFrames = due
    }

    fun beginBootstrapFromNative() = bootstrap.begin()

    @Suppress("LongParameterList")
    fun registerElementFromNative(
        elementType: Int,
        name: String,
        childPolicy: Int,
        measurement: Int,
        textStyle: Int,
        propertyIds: IntArray,
        propertyKinds: IntArray,
        propertyNames: Array<String>,
        eventIds: IntArray,
        eventKinds: IntArray,
        eventNames: Array<String>,
        commandIds: IntArray,
        commandKinds: IntArray,
        commandNames: Array<String>,
    ) = bootstrap.register(
        elementType,
        name,
        childPolicy,
        measurement,
        textStyle,
        propertyIds,
        propertyKinds,
        propertyNames,
        eventIds,
        eventKinds,
        eventNames,
        commandIds,
        commandKinds,
        commandNames,
    )

    fun finishBootstrapFromNative(): Boolean = bootstrap.finish()

    internal fun beginFrame(
        mode: Int,
        epoch: Int,
        baseRevision: Long,
        targetRevision: Long,
    ): Int = scene.beginFrame(mode, epoch, baseRevision, targetRevision)

    fun currentRevisionFromNative(): Long = scene.currentRevision()

    /**
     * Accepts one complete scene transaction through a single JNI method invocation.
     *
     * Each operation occupies ten longs in [metadata]: tag, flags, node, parent, child,
     * index, member, integer, scalar bits, and wide. Variable-sized typed payloads remain
     * in parallel arrays so JNI owns them for the duration of this call.
     */
    @Suppress("LongParameterList")
    fun presentFrameFromNative(
        mode: Int,
        epoch: Int,
        baseRevision: Long,
        targetRevision: Long,
        metadata: LongArray,
        numbers: Array<FloatArray?>,
        texts: Array<String?>,
        names: Array<Array<String>?>,
        values: Array<WhiskerValue?>,
        views: ByteBuffer?,
        response: LongArray,
    ): Boolean {
        if (response.size < 2) return false
        val operationCount = metadata.size / AndroidFrameBatch.STRIDE
        if (
            metadata.size % AndroidFrameBatch.STRIDE != 0 ||
            numbers.size != operationCount ||
            texts.size != operationCount ||
            names.size != operationCount ||
            values.size != operationCount
        ) {
            response[0] = HOST_APPLY_REJECTED.toLong()
            response[1] = scene.currentRevision()
            return true
        }

        val beginStatus = scene.beginFrame(mode, epoch, baseRevision, targetRevision)
        if (beginStatus != HOST_APPLY_ACCEPTED) {
            response[0] = beginStatus.toLong()
            response[1] = scene.currentRevision()
            return true
        }

        repeat(operationCount) { index ->
            val offset = index * AndroidFrameBatch.STRIDE
            scene.stage(
                HostSceneOperation(
                    tag = metadata[offset + AndroidFrameBatch.TAG].toInt(),
                    flags = metadata[offset + AndroidFrameBatch.FLAGS].toInt(),
                    node = metadata[offset + AndroidFrameBatch.NODE],
                    parent = metadata[offset + AndroidFrameBatch.PARENT],
                    child = metadata[offset + AndroidFrameBatch.CHILD],
                    index = metadata[offset + AndroidFrameBatch.INDEX].toInt(),
                    member = metadata[offset + AndroidFrameBatch.MEMBER].toInt(),
                    integer = metadata[offset + AndroidFrameBatch.INTEGER].toInt(),
                    scalar = Float.fromBits(metadata[offset + AndroidFrameBatch.SCALAR].toInt()),
                    wide = metadata[offset + AndroidFrameBatch.WIDE],
                    numbers = numbers[index],
                    text = texts[index],
                    names = names[index],
                    value = values[index],
                    views = views,
                ),
            )
        }

        val accepted = scene.commit()
        response[0] = (if (accepted) HOST_APPLY_ACCEPTED else HOST_APPLY_REJECTED).toLong()
        response[1] = if (accepted) targetRevision else scene.currentRevision()
        return true
    }

    /** Registers an already decoded raster. Acquisition and eviction are separate Host concerns. */
    internal fun registerRasterResource(resourceId: Long, bitmap: Bitmap): Boolean =
        rasterResources.register(resourceId, bitmap)

    internal fun loadRasterResourceBytes(
        resourceId: Long,
        generation: Long,
        mediaType: String,
        data: ByteArray,
    ): Boolean = resourceService.load(
        resourceId,
        generation,
        HostRasterSource.Bytes(mediaType, data.copyOf()),
    )

    internal fun loadRasterResourceUrl(
        resourceId: Long,
        generation: Long,
        url: String,
    ): Boolean = resourceService.load(resourceId, generation, HostRasterSource.Url(url))

    internal fun releaseRasterResource(resourceId: Long, generation: Long): Boolean =
        resourceService.release(resourceId, generation)

    /** Receives one typed command whose JNI-owned arguments outlive the C callback. */
    @Suppress("LongParameterList")
    fun resourceCommandFromNative(
        command: Int,
        kind: Int,
        source: Int,
        resourceId: Long,
        generation: Long,
        identifier: String,
        data: ByteArray,
    ): Boolean = resourceChannel.accept(
        command,
        kind,
        source,
        resourceId,
        generation,
        identifier,
        data,
    )

    internal fun awaitRasterResource(
        resourceId: Long,
        generation: Long,
        timeoutMillis: Long,
    ): HostResourceSnapshot? =
        resourceService.awaitTerminal(resourceId, generation, timeoutMillis)

    /** Observes owned Android lifecycle messages after asynchronous completion. */
    internal fun observeRasterResourceEvents(observer: ((HostResourceSnapshot) -> Unit)?) {
        resourceEventObserver = observer
    }

    @Suppress("LongParameterList")
    internal fun stageOperation(
        tag: Int,
        flags: Int,
        node: Long,
        parent: Long,
        child: Long,
        index: Int,
        member: Int,
        integer: Int,
        scalar: Float,
        wide: Long,
        numbers: FloatArray?,
        text: String?,
        names: Array<String>?,
        value: WhiskerValue?,
    ): Boolean = scene.stage(
        HostSceneOperation(
            tag,
            flags,
            node,
            parent,
            child,
            index,
            member,
            integer,
            scalar,
            wide,
            numbers,
            text,
            names,
            value,
        ),
    )

    internal fun commitFrame(): Boolean = scene.commit()

    private fun handleResourceEvent(event: HostResourceSnapshot) {
        val abiEvent = HostResourceChannel.encodeEvent(event)
        mainHandler.post {
            resourceEventObserver?.invoke(event)
            val handle = nativeHandle
            if (handle != 0L && abiEvent != null) {
                dispatchResourceEvent(handle, abiEvent)
            }
            invalidate()
            requestFrameFromNative()
        }
    }

    private fun dispatchResourceEvent(handle: Long, event: HostResourceAbiEvent) {
        nativeDispatchResourceEvent(
            handle,
            event.status,
            event.failureCode,
            event.resourceId,
            event.generation,
            event.width,
            event.height,
            event.scale,
            event.dimensionsMask,
            event.diagnostic,
        )
    }

    private fun dispatchElementEvent(node: Long, name: String, detail: WhiskerValue) {
        scene.dispatchOrDefer {
            val event = PendingElementEvent(
                node,
                name,
                detail,
                android.os.SystemClock.uptimeMillis().toDouble(),
            )
            if (name == "scroll") {
                pendingContinuousEvents.offer(event)
                scheduleContinuousEventFlush()
                return@dispatchOrDefer
            }
            dispatchElementEventNow(event)
        }
    }

    private fun scheduleContinuousEventFlush() {
        if (nativeHandle == 0L) return
        continuousEventFlushPending = true
        postInvalidateOnAnimation()
    }

    private fun dispatchElementEventNow(event: PendingElementEvent) {
        val handle = nativeHandle
        if (handle != 0L) {
            nativeDispatchEvent(
                handle,
                event.node,
                event.name,
                event.detail,
                event.timestampMs,
            )
        }
    }

    /** Called by the retained Rust runtime through its small JNI callback. */
    fun invokeModuleFromNative(
        module: String,
        method: String,
        args: Array<WhiskerValue>,
        isAsync: Boolean,
        callbackPtr: Long,
        userDataPtr: Long,
    ): Boolean = modules.invoke(module, method, args, isAsync, callbackPtr, userDataPtr)

    /** Called by Rust on the first and last listener transition. */
    fun observeModuleFromNative(module: String, event: String, observing: Boolean) {
        modules.observe(this, module, event, observing)
    }

    /** Processes one native intrinsic-measurement batch in a single Host call. */
    fun measureBatchFromNative(
        requestLongs: LongArray,
        requestInts: IntArray,
        requestFloats: FloatArray,
        requestStrings: Array<String>,
        fontFamilies: Array<Array<String>>,
        fontSettings: Array<Array<String>>,
        payloads: Array<WhiskerValue?>,
        paragraphs: Array<ByteArray?> = arrayOfNulls(payloads.size),
    ): HostMeasureBatchResponse = HostMeasureBatchAbi.measure(
        measurements,
        requestLongs,
        requestInts,
        requestFloats,
        requestStrings,
        fontFamilies,
        fontSettings,
        payloads,
        paragraphs,
    )

    private external fun nativeCreate(
        width: Float,
        height: Float,
        scale: Float,
        capabilities: LongArray,
    ): Long
    private external fun nativeTick(
        handle: Long,
        timestampMs: Double,
        width: Float,
        height: Float,
        scale: Float,
    ): Boolean
    private external fun nativePause(handle: Long): Boolean
    private external fun nativeDriveBackground(handle: Long)
    private external fun nativeResume(handle: Long): Boolean
    private external fun nativeDestroy(handle: Long)
    private external fun nativeDispatchEvent(
        handle: Long,
        node: Long,
        name: String,
        detail: WhiskerValue,
        timestampMs: Double,
    ): Boolean
    private external fun nativeDispatchPointer(
        handle: Long,
        timestampMs: Double,
        event: Int,
        pointerId: Long,
        pointerKind: Int,
        x: Float,
        y: Float,
        buttons: Int,
        changedButton: Int,
        scrollNodes: LongArray,
        scrollOffsets: FloatArray,
    ): Boolean
    private external fun nativeDispatchWheel(
        handle: Long,
        timestampMs: Double,
        x: Float,
        y: Float,
        deltaX: Double,
        deltaY: Double,
        ctrlKey: Boolean,
        scroller: Long,
        scrollNodes: LongArray,
        scrollOffsets: FloatArray,
    ): Boolean
    private external fun nativeResolveModule(
        callbackPtr: Long,
        userDataPtr: Long,
        payload: WhiskerValue,
    )
    private external fun nativeDispatchModuleEvent(
        handle: Long,
        module: String,
        event: String,
        payload: WhiskerValue,
    ): Boolean
    private external fun nativeDispatchResourceEvent(
        handle: Long,
        status: Int,
        failureCode: Int,
        resourceId: Long,
        generation: Long,
        width: Float,
        height: Float,
        scale: Float,
        dimensionsMask: Int,
        diagnostic: String,
    ): Boolean
}
