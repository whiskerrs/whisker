package rs.whisker.runtime.scene

import android.content.Context
import android.graphics.RectF
import android.util.LongSparseArray
import android.view.View
import android.view.ViewGroup
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.ArrayDeque
import rs.whisker.module.ModuleGlue
import rs.whisker.module.ModuleView
import rs.whisker.runtime.WhiskerBuiltInElements
import rs.whisker.runtime.WhiskerContainerView
import rs.whisker.runtime.WhiskerFrameHost
import rs.whisker.runtime.WhiskerScrollContainerView
import rs.whisker.runtime.WhiskerView
import rs.whisker.runtime.WhiskerElementBindings
import rs.whisker.runtime.WhiskerTextContent
import rs.whisker.runtime.WhiskerValue
import rs.whisker.runtime.bridge.MobileAbi
import rs.whisker.runtime.styleSnapshot
import rs.whisker.runtime.paint.HostBackgroundLayer
import rs.whisker.runtime.paint.HostBoxPaint
import rs.whisker.runtime.paint.HostBoxShadow
import rs.whisker.runtime.paint.HostBackgroundLayers
import rs.whisker.runtime.paint.HostImageRendering
import rs.whisker.runtime.paint.HostRasterResourceStore
import rs.whisker.runtime.paint.applyBoxPaint
import rs.whisker.runtime.paint.resolveClipPath
import kotlin.math.roundToInt

/** Owns the Android projection of one Whisker surface. */
internal class HostScene(
    private val root: WhiskerContainerView,
    private val context: Context,
    private val emitElementEvent: (Long, String, WhiskerValue) -> Unit,
    private val updateScrollOffset: (Long, Float, Float) -> Unit,
    private val removeScrollOffset: (Long) -> Unit,
    private val rasterResources: HostRasterResourceStore,
    private val elements: WhiskerElementBindings,
    private val preparedParagraphs: rs.whisker.runtime.measure.PreparedParagraphs = rs.whisker.runtime.measure.PreparedParagraphs(),
) {
    private val nodes = LinkedHashMap<Long, HostNode>()
    private val topology = SceneTopology()
    private val presentationPool = HashMap<Int, ArrayDeque<rs.whisker.runtime.WhiskerMountedElement>>()
    private var sceneEpoch = 0
    private var revision = 0L
    private val eventGate = HostEventGate { event -> root.post(event) }
    private val pointerCaptures = HashMap<Long, Long>()

    /** The node of the innermost ScrollView at a screen point that can still move by a wheel delta. */
    fun wheelScroller(root: View, screenX: Float, screenY: Float, deltaX: Float, deltaY: Float): Long? {
        var view: View? = deepestViewAt(root, screenX.toInt(), screenY.toInt())
        while (view != null && view !== root) {
            if (view is WhiskerScrollContainerView && view.canScrollByWheel(deltaX, deltaY)) {
                var owner: View? = view
                while (owner != null && owner !is HostNode) owner = owner.parent as? View
                return nodes.entries.firstOrNull { it.value === owner }?.key
            }
            view = view.parent as? View
        }
        return null
    }

    private fun deepestViewAt(view: View, x: Int, y: Int): View? {
        val bounds = android.graphics.Rect()
        if (view.visibility != View.VISIBLE || !view.getGlobalVisibleRect(bounds) || !bounds.contains(x, y)) {
            return null
        }
        if (view is ViewGroup) {
            for (index in view.childCount - 1 downTo 0) {
                deepestViewAt(view.getChildAt(index), x, y)?.let { return it }
            }
        }
        return view
    }

    /** Applies a frame of `frame_bytes.rs`, which Rust has checked. */
    fun applyFrame(frame: ByteBuffer) {
        frame.order(ByteOrder.LITTLE_ENDIAN)
        val snapshot = frame.int == MobileAbi.FRAME_SNAPSHOT
        val epoch = frame.int
        val base = frame.long
        val target = frame.long
        check(snapshot || (epoch == sceneEpoch && base == revision)) {
            "a frame for revision $epoch.$base of a scene at $sceneEpoch.$revision"
        }
        eventGate.beginFrame()
        if (snapshot) clear()
        reader.density = root.resources.displayMetrics.density
        reader.fill(frame, frame.int)
        val reordered = HashSet<Long?>()
        while (reader.hasMore) apply(reader, reordered)
        if (frame.hasRemaining()) ModuleGlue.applyViews(frame.slice(), viewNodes)
        attachRoots()
        reapplyNativePointerInterception()
        if (snapshot) refreshAllZOrderProjections() else reordered.forEach(::refreshZOrderProjection)
        sceneEpoch = epoch
        revision = target
        eventGate.endFrame()
    }

    private val reader = FrameReader(rasterResources)

    /** Adds the parents whose children may have a new order to [reordered], where `null` is the root. */
    private fun apply(frame: FrameReader, reordered: HashSet<Long?>) {
        val tag = frame.int()
        val id = frame.long()
        if (tag == MobileAbi.OP_CREATE) {
            createNode(id, frame.int())
            reordered += null
            return
        }
        val node = checkNotNull(nodes[id]) { "operation $tag without a node" }
        when (tag) {
            MobileAbi.OP_DELETE -> {
                reordered += topology.parentOf(id)
                deleteNode(id)
            }
            MobileAbi.OP_INSERT -> {
                val parent = frame.long()
                reordered += null
                reordered += parent
                topology.attach(parent, id)
                placeChild(parent, id, frame.int())
            }
            MobileAbi.OP_MOVE -> {
                val parent = frame.long()
                reordered += parent
                placeChild(parent, id, frame.int())
            }
            MobileAbi.OP_REMOVE -> {
                val parent = frame.long()
                reordered += null
                reordered += parent
                detachChild(parent, id)
            }
            MobileAbi.OP_LAYOUT -> {
                node.geometry.apply {
                    x = frame.float()
                    y = frame.float()
                    width = frame.float()
                    height = frame.float()
                    contentX = frame.float()
                    contentY = frame.float()
                    contentWidth = frame.float()
                    contentHeight = frame.float()
                }
                applyLayout(id, node)
            }
            MobileAbi.OP_PAINT -> applyPaint(node, frame.boxPaint())
            MobileAbi.OP_BACKGROUND_LAYERS ->
                setBackgroundLayers(node, frame.list(frame::backgroundLayer).filterNotNull())
            MobileAbi.OP_BOX_SHADOWS -> setBoxShadows(node, frame.list(frame::boxShadow))
            MobileAbi.OP_CLIP_PATH -> {
                node.clipPath = frame.optional(frame::clipPath)
                refreshClipPath(node)
            }
            MobileAbi.OP_BACKDROP_BLUR -> node.backdropBlur = frame.float() * frame.density
            MobileAbi.OP_IMAGE_RENDERING -> {
                node.imageRendering = HostImageRendering.entries[frame.int()]
                node.paint?.let { applyPaint(node, it) }
            }
            MobileAbi.OP_CLIP -> node.setDescendantClip(horizontal = frame.bool(), vertical = frame.bool())
            MobileAbi.OP_TRANSFORM -> node.setLocalTransform(frame.floats(16), frame.density)
            MobileAbi.OP_OPACITY -> node.setOpacity(frame.float())
            MobileAbi.OP_VISIBILITY -> node.setWhiskerVisibility(frame.bool())
            MobileAbi.OP_Z_ORDER -> {
                reordered += topology.parentOf(id)
                node.zOrder = frame.int()
            }
            MobileAbi.OP_TEXT -> setText(checkNotNull(node.mountedElement), frame.textContent(), styleOnly = false)
            MobileAbi.OP_TEXT_STYLE -> setText(checkNotNull(node.mountedElement), frame.style(), styleOnly = true)
            MobileAbi.OP_ACCESSIBILITY -> node.setAccessibility(frame.accessibility())
            MobileAbi.OP_PROPERTY -> {
                val property = frame.int()
                val value = frame.value()
                node.mountedElement?.setProperty(property, value)
            }
            MobileAbi.OP_CLEAR_PROPERTY -> {
                val property = frame.int()
                node.mountedElement?.clearProperty(property)
            }
            MobileAbi.OP_EVENT_MASK -> {
                val mask = frame.long()
                node.mountedElement?.setEventMask(mask)
            }
            MobileAbi.OP_HIT_TEST -> node.setHitTestBehavior(frame.int())
            MobileAbi.OP_CURSOR -> node.setCursorKeyword(frame.int())
            MobileAbi.OP_CAPTURE -> capturePointer(id, frame.long())
            MobileAbi.OP_RELEASE_CAPTURE -> releasePointer(id, frame.long())
            MobileAbi.OP_COMMAND -> {
                val command = frame.int()
                val arguments = frame.value()
                node.mountedElement?.invokeCommand(command, arguments)
            }
            else -> error("unknown operation $tag")
        }
    }

    fun dispatchOrDefer(event: () -> Unit) {
        eventGate.dispatch(event)
    }

    fun clear() {
        nodes.keys.forEach(removeScrollOffset)
        pointerCaptures.values.forEach { nodeId ->
            nodes[nodeId]?.parent?.requestDisallowInterceptTouchEvent(false)
        }
        nodes.entries.toList().forEach { (id, node) -> releasePresentation(id, node) }
        nodes.clear()
        topology.clear()
        pointerCaptures.clear()
        root.parent?.requestDisallowInterceptTouchEvent(false)
        root.removeAllViews()
    }

    private fun createNode(id: Long, elementType: Int) {
        val registration = requireNotNull(
            elements.registration(elementType),
        )
        val node = HostNode(context, registration.name, root as? WhiskerView)
        node.elementType = elementType
        nodes[id] = node
        check(topology.add(id))
        if (registration.name == WhiskerBuiltInElements.MODULE_VIEW) return
        if (node.moduleContainer != null) return
        val eventSink: rs.whisker.runtime.WhiskerElementEventSink = { event, detail ->
            emitElementEvent(id, event.name, detail)
        }
        val mounted = presentationPool[elementType]?.pollFirst()?.also {
            it.prepareForReuse(eventSink)
        } ?: requireNotNull(
            elements.mount(elementType, context, eventSink),
        )
        node.mountedElement = mounted
        (mounted.view as? WhiskerScrollContainerView)
            ?.installWhiskerPresentationSink { x, y -> updateScrollOffset(id, x, y) }
        node.addView(
            mounted.view,
            ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT,
            ),
        )
    }

    private fun attachRoots() {
        nodes.forEach { (id, node) ->
            if (topology.parentOf(id) == null && node.parent !== root) {
                (node.parent as? ViewGroup)?.removeView(node)
                root.addView(node)
            }
        }
    }

    private fun refreshAllZOrderProjections() {
        val parentIds = HashSet<Long?>()
        parentIds += null
        parentIds.addAll(topology.parentIds())
        parentIds.forEach(::refreshZOrderProjection)
    }

    /**
     * Projects CSS z-order into sibling order without using Android elevation.
     *
     * Kotlin's stable sort preserves the structural order established by insert/move for equal
     * z-order values. Reordering the actual children avoids the shadows Android draws for Views
     * with positive translationZ.
     */
    private fun refreshZOrderProjection(parentId: Long?) {
        val host = if (parentId == null) {
            root
        } else {
            val parent = nodes[parentId] ?: return
            parent.moduleContainer ?: parent.mountedElement?.childrenHost() ?: parent
        }
        val structuralOrder = buildList {
            repeat(host.childCount) { index ->
                (host.getChildAt(index) as? HostNode)?.let(::add)
            }
        }
        if (structuralOrder.isEmpty()) return

        // Clear state written by older Hosts and keep z-order independent from Android elevation.
        structuralOrder.forEach { it.translationZ = 0f }

        val desiredOrder = structuralOrder.sortedBy { it.zOrder }
        if (structuralOrder == desiredOrder) return

        desiredOrder.forEach(host::bringChildToFront)
        host.invalidate()
    }

    private fun placeChild(parentId: Long, childId: Long, requestedIndex: Int) {
        val parent = nodes[parentId] ?: return
        val child = nodes[childId] ?: return
        val mounted = parent.mountedElement
        require(
            parent.moduleContainer != null ||
                mounted?.registration?.childPolicy?.acceptsElements == true,
        ) {
            "${parent.element} does not accept element children"
        }
        (child.parent as? ViewGroup)?.removeView(child)
        val childHost = parent.moduleContainer ?: mounted?.childrenHost()
        if (childHost != null) {
            childHost.addView(child, requestedIndex)
        } else {
            parent.addView(child, requestedIndex + 1)
        }
    }

    private fun detachChild(parentId: Long, childId: Long) {
        val child = nodes[childId] ?: return
        (child.parent as? ViewGroup)?.removeView(child)
        topology.detach(childId)
        check(nodes.containsKey(parentId))
    }

    private fun deleteNode(id: Long) {
        if (id !in nodes) return
        val removedNodes = topology.removeSubtree(id)
        val removedIds = removedNodes.toSet()
        pointerCaptures.entries.removeAll { (_, capturedNode) ->
            if (capturedNode !in removedIds) return@removeAll false
            nodes[capturedNode]?.parent?.requestDisallowInterceptTouchEvent(false)
            true
        }
        reapplyNativePointerInterception()
        removedNodes.asReversed().forEach { child ->
            removeScrollOffset(child)
            nodes.remove(child)?.let { releasePresentation(child, it) }
        }
    }

    private fun capturePointer(id: Long, pointer: Long) {
        pointerCaptures.put(pointer, id)?.let { previousNode ->
            nodes[previousNode]?.parent?.requestDisallowInterceptTouchEvent(false)
        }
        reapplyNativePointerInterception()
    }

    private fun releasePointer(id: Long, pointer: Long) {
        if (pointerCaptures[pointer] == id) {
            pointerCaptures.remove(pointer)
            nodes[id]?.parent?.requestDisallowInterceptTouchEvent(false)
            reapplyNativePointerInterception()
        }
    }

    /** Propagates capture from its actual node through nested native scrollers to the window. */
    private fun reapplyNativePointerInterception() {
        if (pointerCaptures.isEmpty()) {
            root.parent?.requestDisallowInterceptTouchEvent(false)
            return
        }
        pointerCaptures.values.forEach { nodeId ->
            (nodes[nodeId]?.parent ?: root.parent)?.requestDisallowInterceptTouchEvent(true)
        }
    }

    private fun releasePresentation(id: Long, node: HostNode) {
        (node.parent as? ViewGroup)?.removeView(node)
        node.removeModuleView()?.let {
            moduleViews.remove(id)
            ModuleGlue.closeView(it)
        }
        val mounted = node.mountedElement ?: return
        (mounted.view.parent as? ViewGroup)?.removeView(mounted.view)
        node.mountedElement = null
        mounted.dispose()
        if (
            mounted.registration.name != "whisker.ui/View" &&
            mounted.registration.name != "whisker.ui/Text"
        ) return
        val pool = presentationPool.getOrPut(mounted.registration.elementType, ::ArrayDeque)
        if (pool.size < PRESENTATION_POOL_LIMIT_PER_TYPE) pool.addLast(mounted)
    }

    /** Places a node after its geometry changed. */
    private fun applyLayout(id: Long, node: HostNode) {
        val density = root.resources.displayMetrics.density
        val parentNode = topology.parentOf(id)?.let(nodes::get)
        val customHost = parentNode?.mountedElement?.childrenHost() != null
        node.setLayoutPosition(
            (node.geometry.x - if (customHost) parentNode!!.geometry.contentX else 0f) * density,
            (node.geometry.y - if (customHost) parentNode!!.geometry.contentY else 0f) * density,
        )
        node.layoutParams = (node.layoutParams ?: ViewGroup.LayoutParams(0, 0)).apply {
            width = (node.geometry.width * density).roundToInt().coerceAtLeast(0)
            height = (node.geometry.height * density).roundToInt().coerceAtLeast(0)
        }
        layoutContent(node)
        node.paint?.let { applyPaint(node, it) }
        refreshClipPath(node)
    }

    private fun layoutContent(node: HostNode) {
        val content = node.content ?: return
        val density = root.resources.displayMetrics.density
        node.moduleContainer?.let { container ->
            // Unlike a leaf it also covers the padding, which only insets the children.
            val (top, right, bottom, left) = node.resolvedBorderWidths().map(Float::roundToInt)
            content.x = left.toFloat()
            content.y = top.toFloat()
            content.layoutParams = (content.layoutParams ?: ViewGroup.LayoutParams(0, 0)).apply {
                width = ((node.geometry.width * density).roundToInt() - left - right).coerceAtLeast(0)
                height = ((node.geometry.height * density).roundToInt() - top - bottom).coerceAtLeast(0)
            }
            // Keeps the children in this node's coordinates.
            container.scrollTo(left, top)
            return
        }
        content.x = node.geometry.contentX * density
        content.y = node.geometry.contentY * density
        content.layoutParams = (content.layoutParams ?: ViewGroup.LayoutParams(0, 0)).apply {
            width = (node.geometry.contentWidth * density).roundToInt().coerceAtLeast(0)
            height = (node.geometry.contentHeight * density).roundToInt().coerceAtLeast(0)
        }
    }

    /** Finds a View without boxing its number, which `nodes` does. */
    private val moduleViews = LongSparseArray<ModuleView>()

    private val viewNodes = object : ModuleGlue.ViewNodes {
        override val context: Context get() = this@HostScene.context

        override val whiskerView: View get() = root

        override val frames: WhiskerFrameHost? get() = root as? WhiskerFrameHost

        override fun find(node: Long): ModuleView? = moduleViews.get(node)

        override fun container(node: Long): View? = nodes[node]?.moduleContainer

        override fun place(node: Long, created: ModuleView) {
            val host = checkNotNull(nodes[node]) { "a View without a node" }
            host.placeModuleView(created)
            moduleViews.put(node, created)
            layoutContent(host)
        }
    }

    private fun setText(
        mounted: rs.whisker.runtime.WhiskerMountedElement,
        content: WhiskerTextContent,
        styleOnly: Boolean,
    ) {
        require(if (styleOnly) mounted.setTextStyle(content.styleSnapshot()) else mounted.setText(content)) {
            "text operation sent to element ${mounted.registration.name} without the declared text implementation"
        }
        preparedParagraphs.get(content.preparedContent)?.let { layout ->
            (mounted.view as? rs.whisker.runtime.WhiskerTextView)?.installPreparedParagraph(layout)
        }
    }

    private fun applyPaint(node: HostNode, paint: HostBoxPaint) {
        node.paint = paint
        val density = root.resources.displayMetrics.density
        val contentBox = RectF(
            node.geometry.contentX,
            node.geometry.contentY,
            node.geometry.contentX + node.geometry.contentWidth,
            node.geometry.contentY + node.geometry.contentHeight,
        )
        val geometry = applyBoxPaint(
            node,
            paint,
            node.geometry.width,
            node.geometry.height,
            density,
            node.backgroundLayers,
            node.imageRendering,
            contentBox,
        )
        node.refreshWillNotDraw()
        node.setOverflowClipGeometry(
            geometry,
            RectF(
                contentBox.left * density,
                contentBox.top * density,
                contentBox.right * density,
                contentBox.bottom * density,
            ),
        )
        if (node.moduleContainer != null) layoutContent(node)
        refreshClipPath(node)
    }

    private fun setBackgroundLayers(node: HostNode, layers: List<HostBackgroundLayer>) {
        node.backgroundLayers = if (layers.isEmpty()) null else HostBackgroundLayers(layers)
        node.paint?.let { applyPaint(node, it) }
    }

    private fun setBoxShadows(node: HostNode, shadows: List<HostBoxShadow>) {
        node.boxShadows = shadows
        node.invalidate()
        (node.parent as? View)?.invalidate()
    }

    private fun refreshClipPath(node: HostNode) {
        val clip = node.clipPath
        if (clip == null) {
            node.setPaintClipPath(null)
            return
        }
        val density = root.resources.displayMetrics.density
        node.setPaintClipPath(
            resolveClipPath(
                clip,
                node.geometry.width * density,
                node.geometry.height * density,
                node.resolvedBorderWidths(),
                RectF(
                    node.geometry.contentX * density,
                    node.geometry.contentY * density,
                    (node.geometry.contentX + node.geometry.contentWidth) * density,
                    (node.geometry.contentY + node.geometry.contentHeight) * density,
                ),
            ),
        )
    }

}

private const val PRESENTATION_POOL_LIMIT_PER_TYPE = 128
