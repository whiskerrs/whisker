package rs.whisker.runtime.scene

import android.content.Context
import android.os.Build
import android.graphics.RectF
import android.util.Log
import android.util.LongSparseArray
import android.view.View
import android.view.ViewGroup
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.ArrayDeque
import rs.whisker.module.ModuleGlue
import rs.whisker.module.ModuleView
import rs.whisker.runtime.WhiskerBuiltInElements
import rs.whisker.runtime.WhiskerChildPolicy
import rs.whisker.runtime.WhiskerContainerView
import rs.whisker.runtime.WhiskerFrameHost
import rs.whisker.runtime.WhiskerScrollContainerView
import rs.whisker.runtime.WhiskerView
import rs.whisker.runtime.WhiskerElementBindings
import rs.whisker.runtime.accepts
import rs.whisker.runtime.WhiskerTextContent
import rs.whisker.runtime.WhiskerParagraph
import rs.whisker.runtime.WhiskerFontStyle
import rs.whisker.runtime.WhiskerFontFeature
import rs.whisker.runtime.WhiskerFontOpticalSizing
import rs.whisker.runtime.WhiskerFontVariation
import rs.whisker.runtime.WhiskerTextDecoration
import rs.whisker.runtime.WhiskerTextDecorationLine
import rs.whisker.runtime.WhiskerTextDecorationStyle
import rs.whisker.runtime.WhiskerTextAlignment
import rs.whisker.runtime.WhiskerTextDirection
import rs.whisker.runtime.WhiskerTextIndent
import rs.whisker.runtime.WhiskerTextOverflow
import rs.whisker.runtime.WhiskerTextShadow
import rs.whisker.runtime.WhiskerTextWordBreak
import rs.whisker.runtime.WhiskerValue
import rs.whisker.runtime.bridge.MobileAbi
import rs.whisker.runtime.styleSnapshot
import rs.whisker.runtime.paint.HostBackgroundGeometry
import rs.whisker.runtime.paint.HostBackgroundBox
import rs.whisker.runtime.paint.HostBackgroundLayer
import rs.whisker.runtime.paint.HostBoxPaint
import rs.whisker.runtime.paint.HostBoxShadow
import rs.whisker.runtime.paint.HostBackgroundLayers
import rs.whisker.runtime.paint.HostBackgroundRepeat
import rs.whisker.runtime.paint.HostBackgroundSize
import rs.whisker.runtime.paint.HostConicGradient
import rs.whisker.runtime.paint.HostGradientStop
import rs.whisker.runtime.paint.HostClipReferenceBox
import rs.whisker.runtime.paint.HostCircleClipPath
import rs.whisker.runtime.paint.HostEllipseClipPath
import rs.whisker.runtime.paint.HostInsetClipPath
import rs.whisker.runtime.paint.HostImageRendering
import rs.whisker.runtime.paint.HostPathClipPath
import rs.whisker.runtime.paint.HostPathCommand
import rs.whisker.runtime.paint.HostLinearGradient
import rs.whisker.runtime.paint.HostPaintCoordinate
import rs.whisker.runtime.paint.HostRadialGradient
import rs.whisker.runtime.paint.HostRasterResourceStore
import rs.whisker.runtime.paint.applyBoxPaint
import rs.whisker.runtime.paint.parseNamedColor
import rs.whisker.runtime.paint.rgba
import rs.whisker.runtime.paint.resolveClipPath
import kotlin.math.min
import kotlin.math.roundToInt

internal data class HostSceneOperation(
    val tag: Int,
    val flags: Int,
    val node: Long,
    val parent: Long,
    val child: Long,
    val index: Int,
    val member: Int,
    val integer: Int,
    val scalar: Float,
    val wide: Long,
    val numbers: FloatArray?,
    val text: String?,
    val names: Array<String>?,
    val value: WhiskerValue?,
    val views: ByteBuffer? = null,
    var paragraph: WhiskerParagraph? = null,
)

/** Owns the transactional Android projection of one Whisker surface. */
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
    private var stagedSceneEpoch = 0
    private var stagedTargetRevision = 0L
    private var stagedSnapshot = false
    private val stagedOperations = ArrayList<HostSceneOperation>()
    private val eventGate = HostEventGate { event -> root.post(event) }
    private val pointerCaptures = HashMap<Long, Long>()

    /** 0 stages a transaction, 1 asks Rust for a snapshot, 2 rejects. */
    fun beginFrame(mode: Int, epoch: Int, baseRevision: Long, targetRevision: Long): Int {
        if (mode == 1 && (epoch != sceneEpoch || baseRevision != revision)) return 1
        if (mode == 0 && baseRevision != 0L) return 2
        stagedSnapshot = mode == 0
        stagedSceneEpoch = epoch
        stagedTargetRevision = targetRevision
        stagedOperations.clear()
        return 0
    }

    fun currentRevision(): Long = revision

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

    fun stage(operation: HostSceneOperation): Boolean {
        stagedOperations += operation
        return true
    }

    fun commit(): Boolean {
        if (!validateStagedFrame()) {
            Log.e(
                "WhiskerView",
                "Frame validation failed: snapshot=$stagedSnapshot, revision=$stagedTargetRevision, operations=${stagedOperations.size}",
            )
            stagedOperations.clear()
            return false
        }
        return try {
            eventGate.beginFrame()
            val zOrderParents = if (stagedSnapshot) {
                null
            } else {
                affectedZOrderParents()
            }
            if (stagedSnapshot) clear()
            stagedOperations.forEach(::applyOperation)
            attachRoots()
            reapplyNativePointerInterception()
            if (zOrderParents == null) {
                refreshAllZOrderProjections()
            } else if (zOrderParents.isNotEmpty()) {
                zOrderParents.forEach(::refreshZOrderProjection)
            }
            sceneEpoch = stagedSceneEpoch
            revision = stagedTargetRevision
            true
        } catch (error: Throwable) {
            Log.e("WhiskerView", "Frame commit failed", error)
            false
        } finally {
            // `views` is memory that Rust frees when the call ends.
            stagedOperations.clear()
            eventGate.endFrame()
        }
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
        if (tag == OP_CREATE) {
            createNode(id, frame.int())
            reordered += null
            return
        }
        val node = checkNotNull(nodes[id]) { "operation $tag without a node" }
        when (tag) {
            OP_DELETE -> {
                reordered += topology.parentOf(id)
                deleteNode(id)
            }
            OP_INSERT -> {
                val parent = frame.long()
                reordered += null
                reordered += parent
                topology.attach(parent, id)
                placeChild(parent, id, frame.int())
            }
            OP_MOVE -> {
                val parent = frame.long()
                reordered += parent
                placeChild(parent, id, frame.int())
            }
            OP_REMOVE -> {
                val parent = frame.long()
                reordered += null
                reordered += parent
                detachChild(parent, id)
            }
            OP_LAYOUT -> {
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
            OP_PAINT -> applyPaint(node, frame.boxPaint())
            OP_BACKGROUND_LAYERS ->
                setBackgroundLayers(node, frame.list(frame::backgroundLayer).filterNotNull())
            OP_BOX_SHADOWS -> setBoxShadows(node, frame.list(frame::boxShadow))
            OP_CLIP_PATH -> {
                node.clipPath = frame.optional(frame::clipPath)
                refreshClipPath(node)
            }
            OP_BACKDROP_BLUR -> node.backdropBlur = frame.float() * frame.density
            OP_IMAGE_RENDERING -> {
                node.imageRendering = HostImageRendering.entries[frame.int()]
                node.paint?.let { applyPaint(node, it) }
            }
            OP_CLIP -> node.setDescendantClip(horizontal = frame.bool(), vertical = frame.bool())
            OP_TRANSFORM -> node.setLocalTransform(frame.floats(16), frame.density)
            OP_OPACITY -> node.setOpacity(frame.float())
            OP_VISIBILITY -> node.setWhiskerVisibility(frame.bool())
            OP_Z_ORDER -> {
                reordered += topology.parentOf(id)
                node.zOrder = frame.int()
            }
            OP_TEXT -> setText(checkNotNull(node.mountedElement), frame.textContent(), styleOnly = false)
            OP_TEXT_STYLE -> setText(checkNotNull(node.mountedElement), frame.style(), styleOnly = true)
            OP_ACCESSIBILITY -> node.setAccessibility(frame.accessibility())
            OP_PROPERTY -> {
                val property = frame.int()
                val value = frame.value()
                node.mountedElement?.setProperty(property, value)
            }
            OP_CLEAR_PROPERTY -> {
                val property = frame.int()
                node.mountedElement?.clearProperty(property)
            }
            OP_EVENT_MASK -> {
                val mask = frame.long()
                node.mountedElement?.setEventMask(mask)
            }
            OP_HIT_TEST -> node.setHitTestBehavior(frame.int())
            OP_CURSOR -> node.setCursorKeyword(frame.int())
            OP_CAPTURE -> capturePointer(id, frame.long())
            OP_RELEASE_CAPTURE -> releasePointer(id, frame.long())
            OP_COMMAND -> {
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

    private fun validateStagedFrame(): Boolean {
        val changesTopology = stagedOperations.any {
            it.tag == OP_CREATE || it.tag == OP_DELETE || it.tag == OP_INSERT || it.tag == OP_REMOVE
        }
        val stagedTopology = when {
            stagedSnapshot -> SceneTopology()
            changesTopology -> topology.copy()
            else -> topology
        }
        val elementTypes = if (stagedSnapshot) {
            HashMap()
        } else {
            HashMap(nodes.mapValues { it.value.elementType })
        }
        for (operation in stagedOperations) when (operation.tag) {
            OP_CREATE -> {
                if (
                    operation.node == 0L || !stagedTopology.add(operation.node) ||
                    elements.registration(operation.member) == null
                ) return false
                elementTypes[operation.node] = operation.member
            }
            OP_DELETE -> {
                if (operation.node !in stagedTopology) return false
                val removed = stagedTopology.removeSubtree(operation.node)
                removed.forEach(elementTypes::remove)
            }
            OP_INSERT -> {
                val childCount = stagedTopology.childCount(operation.parent)
                val policy = elementTypes[operation.parent]
                    ?.let(elements::registration)?.childPolicy
                if (
                    operation.parent !in stagedTopology || operation.child !in stagedTopology ||
                    stagedTopology.parentOf(operation.child) != null ||
                    operation.index !in 0..childCount ||
                    stagedTopology.isDescendantOrSelf(operation.parent, operation.child) ||
                    policy?.acceptsElements != true
                ) return false
                stagedTopology.attach(operation.parent, operation.child)
            }
            OP_REMOVE -> {
                if (stagedTopology.detach(operation.child) != operation.parent) return false
            }
            OP_MOVE -> {
                val childCount = stagedTopology.childCount(operation.parent)
                if (
                    stagedTopology.parentOf(operation.child) != operation.parent ||
                    operation.index !in 0 until childCount
                ) return false
            }
            OP_LAYOUT -> {
                val values = operation.numbers
                if (
                    operation.node !in stagedTopology || values == null || values.size < 8 ||
                    !validLayoutValues(values) ||
                    values[2] < 0f || values[3] < 0f || values[6] < 0f || values[7] < 0f
                ) return false
            }
            OP_PAINT -> if (
                operation.node !in stagedTopology || operation.numbers?.size ?: 0 < 53 ||
                operation.names?.size ?: 0 < 5
            ) return false
            OP_CLIP, OP_Z_ORDER, OP_EVENT_MASK ->
                if (operation.node !in stagedTopology) return false
            OP_CLEAR_PROPERTY -> {
                val elementType = elementTypes[operation.node] ?: return false
                if (!elements.hasProperty(elementType, operation.member)) return false
            }
            OP_HIT_TEST -> if (operation.node !in stagedTopology || operation.integer !in 0..3) return false
            OP_CURSOR -> if (operation.node !in stagedTopology || operation.integer !in 0..34) return false
            OP_CAPTURE, OP_RELEASE_CAPTURE -> if (
                operation.node !in stagedTopology || operation.wide == 0L
            ) return false
            OP_BOX_SHADOWS -> if (!validBoxShadows(operation, elementTypes.keys)) return false
            OP_CLIP_PATH -> if (!validClipPath(operation, elementTypes.keys)) return false
            OP_BACKDROP_BLUR -> if (
                operation.node !in stagedTopology || !operation.scalar.isFinite() ||
                operation.scalar < 0f || (operation.scalar > 0f && Build.VERSION.SDK_INT < 31)
            ) return false
            OP_IMAGE_RENDERING -> if (operation.node !in stagedTopology || operation.integer !in 0..2) return false
            OP_TRANSFORM -> if (
                operation.node !in stagedTopology ||
                !isProjectableFlatPlaneTransform(operation.numbers ?: return false)
            ) return false
            OP_OPACITY -> if (
                operation.node !in stagedTopology || !operation.scalar.isFinite() ||
                operation.scalar !in 0f..1f
            ) return false
            OP_VISIBILITY -> if (operation.node !in stagedTopology || operation.integer !in 0..1) return false
            OP_TEXT, OP_TEXT_STYLE -> {
                val values = operation.numbers ?: return false
                val names = operation.names ?: return false
                val registration = elementTypes[operation.node]
                    ?.let(elements::registration) ?: return false
                if (
                    operation.node !in stagedTopology || operation.text == null ||
                    !validTextPayload(values, names)
                ) return false
                operation.paragraph = try {
                    WhiskerParagraph.decode(operation.value, operation.text)
                } catch (_: Exception) { return false }
                if (operation.tag == OP_TEXT && !registration.childPolicy.acceptsPlainText) return false
                if (operation.tag == OP_TEXT_STYLE && !registration.textStyle) return false
            }
            OP_PROPERTY -> {
                val value = operation.value ?: return false
                val elementType = elementTypes[operation.node] ?: return false
                val registration = elements.registration(elementType) ?: return false
                val property = registration.propertyOrNull(operation.member) ?: return false
                if (!property.value.accepts(value)) return false
            }
            OP_COMMAND -> {
                val value = operation.value ?: return false
                val elementType = elementTypes[operation.node] ?: return false
                val registration = elements.registration(elementType) ?: return false
                val command = registration.commandOrNull(operation.member) ?: return false
                if (!command.arguments.accepts(value)) return false
            }
            OP_ACCESSIBILITY -> if (
                operation.node !in stagedTopology || operation.value !is rs.whisker.runtime.WhiskerValue.Map
            ) return false
            OP_BACKGROUND_LAYERS -> if (!validBackgroundLayers(operation, elementTypes.keys, rasterResources)) return false
            OP_VIEWS -> if (operation.views == null) return false
            else -> return false
        }
        return true
    }

    private fun validTextPayload(values: FloatArray, names: Array<String>): Boolean {
        if (values.size < 37 || names.size < 3 || !values.all { it.isFinite() }) return false
        val integralIn = { index: Int, range: IntRange ->
            val integer = values[index].toInt()
            integer in range && values[index] == integer.toFloat()
        }
        if (
            values[0] <= 0f || !integralIn(1, 1..1_000) || !integralIn(2, 0..2) ||
            !integralIn(17, 0..2) || !integralIn(18, 0..4) || !integralIn(24, 0..4) ||
            (values[27] != 0f && values[27] != 1f) || !integralIn(28, 0..2) ||
            values[29] < 0f || values[29] != values[29].toInt().toFloat() ||
            (values[30] != 0f && values[30] != 1f) ||
            (values[31] != 0f && values[31] != 1f) || !integralIn(36, 0..2) ||
            values[34] < 0f
        ) return false
        val featureCount = values[32].toInt()
        val familyCount = values[33].toInt()
        if (
            featureCount < 0 || values[32] != featureCount.toFloat() || familyCount <= 0 ||
            values[33] != familyCount.toFloat() || names.size < 3 + familyCount + featureCount
        ) return false
        if (names.slice(3 until 3 + familyCount).any(String::isEmpty)) return false
        return names.drop(3 + familyCount).all { setting ->
            val separator = setting.indexOf('=')
            separator == 4 && setting.substring(separator + 1).toDoubleOrNull()?.isFinite() == true
        }
    }

    private fun validLayoutValues(values: FloatArray): Boolean {
        var index = 0
        while (index < 8) {
            if (!values[index].isFinite()) return false
            index += 1
        }
        return true
    }

    private fun applyOperation(operation: HostSceneOperation) {
        val id = operation.node
        when (operation.tag) {
            OP_CREATE -> createNode(id, operation.member)
            OP_DELETE -> deleteNode(id)
            OP_INSERT -> {
                topology.attach(operation.parent, operation.child)
                placeChild(operation.parent, operation.child, operation.index)
            }
            OP_MOVE -> placeChild(operation.parent, operation.child, operation.index)
            OP_REMOVE -> detachChild(operation.parent, operation.child)
            OP_LAYOUT -> {
                val node = nodes[id] ?: return
                val values = requireNotNull(operation.numbers)
                node.geometry.apply {
                    x = values[0]
                    y = values[1]
                    width = values[2]
                    height = values[3]
                    contentX = values[4]
                    contentY = values[5]
                    contentWidth = values[6]
                    contentHeight = values[7]
                }
                applyLayout(id, node)
            }
            OP_PAINT -> applyPaint(
                nodes[id] ?: return,
                HostBoxPaint(requireNotNull(operation.numbers), requireNotNull(operation.names)),
            )
            OP_CLIP -> (nodes[id] ?: return).setDescendantClip(
                horizontal = operation.flags and 1 != 0,
                vertical = operation.flags and 2 != 0,
            )
            OP_TRANSFORM -> (nodes[id] ?: return).setLocalTransform(
                requireNotNull(operation.numbers),
                root.resources.displayMetrics.density,
            )
            OP_OPACITY -> (nodes[id] ?: return).setOpacity(operation.scalar)
            OP_VISIBILITY -> (nodes[id] ?: return).setWhiskerVisibility(operation.integer != 0)
            OP_Z_ORDER -> (nodes[id] ?: return).zOrder = operation.integer
            OP_TEXT -> applyText(
                nodes[id] ?: return,
                requireNotNull(operation.text),
                requireNotNull(operation.numbers),
                requireNotNull(operation.names),
                paragraph = operation.paragraph,
                preparedContent = operation.wide,
            )
            OP_TEXT_STYLE -> applyText(
                nodes[id] ?: return,
                requireNotNull(operation.text),
                requireNotNull(operation.numbers),
                requireNotNull(operation.names),
                paragraph = operation.paragraph,
                preparedContent = operation.wide,
                styleOnly = true,
            )
            OP_ACCESSIBILITY -> applyAccessibility(nodes[id] ?: return, requireNotNull(operation.value))
            OP_PROPERTY -> (nodes[id] ?: return).mountedElement
                ?.setProperty(operation.member, requireNotNull(operation.value))
            OP_CLEAR_PROPERTY -> (nodes[id] ?: return).mountedElement?.clearProperty(operation.member)
            OP_EVENT_MASK -> (nodes[id] ?: return).mountedElement?.setEventMask(operation.wide)
            OP_HIT_TEST -> (nodes[id] ?: return).setHitTestBehavior(operation.integer)
            OP_COMMAND -> (nodes[id] ?: return).mountedElement
                ?.invokeCommand(operation.member, requireNotNull(operation.value))
            OP_VIEWS -> ModuleGlue.applyViews(requireNotNull(operation.views), viewNodes)
            OP_BACKGROUND_LAYERS -> applyBackgroundLayers(nodes[id] ?: return, operation)
            OP_BOX_SHADOWS -> applyBoxShadows(nodes[id] ?: return, operation)
            OP_CLIP_PATH -> applyClipPath(nodes[id] ?: return, operation)
            OP_BACKDROP_BLUR -> (nodes[id] ?: return).backdropBlur =
                operation.scalar * root.resources.displayMetrics.density
            OP_IMAGE_RENDERING -> {
                val node = nodes[id] ?: return
                node.imageRendering = HostImageRendering.fromWire(operation.integer) ?: return
                node.paint?.let { applyPaint(node, it) }
            }
            OP_CURSOR -> (nodes[id] ?: return).setCursorKeyword(operation.integer)
            OP_CAPTURE -> capturePointer(id, operation.wide)
            OP_RELEASE_CAPTURE -> releasePointer(id, operation.wide)
        }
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

    private fun applyAccessibility(node: HostNode, raw: WhiskerValue) {
        val value = (raw as? WhiskerValue.Map)?.value ?: return
        val state = (value["state"] as? WhiskerValue.Map)?.value.orEmpty()
        node.setAccessibility(
            HostAccessibility(
                label = (value["label"] as? WhiskerValue.Str)?.value,
                hint = (value["hint"] as? WhiskerValue.Str)?.value,
                role = (value["role"] as? WhiskerValue.Str)?.value,
                identifier = (value["identifier"] as? WhiskerValue.Str)?.value,
                hidden = (value["hidden"] as? WhiskerValue.Bool)?.value ?: false,
                modal = (value["modal"] as? WhiskerValue.Bool)?.value ?: false,
                disabled = (state["disabled"] as? WhiskerValue.Bool)?.value,
                selected = (state["selected"] as? WhiskerValue.Bool)?.value,
                checked = (state["checked"] as? WhiskerValue.Str)?.value,
                expanded = (state["expanded"] as? WhiskerValue.Bool)?.value,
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

    private fun affectedZOrderParents(): Set<Long?> {
        val affected = HashSet<Long?>()
        stagedOperations.forEach { operation ->
            when (operation.tag) {
                OP_CREATE -> affected += null
                OP_DELETE -> affected += topology.parentOf(operation.node)
                OP_INSERT -> {
                    affected += null
                    affected += operation.parent
                }
                OP_REMOVE -> {
                    affected += operation.parent
                    affected += null
                }
                OP_MOVE -> affected += operation.parent
                OP_Z_ORDER -> affected += topology.parentOf(operation.node)
            }
        }
        return affected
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
            parent.mountedElement?.childrenHost() ?: parent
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
        val mounted = requireNotNull(parent.mountedElement)
        require(mounted.registration.childPolicy.acceptsElements) {
            "${mounted.registration.name} does not accept element children"
        }
        (child.parent as? ViewGroup)?.removeView(child)
        val childHost = mounted.childrenHost()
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

        override fun place(node: Long, created: ModuleView) {
            val host = checkNotNull(nodes[node]) { "a View without a node" }
            host.placeModuleView(created)
            moduleViews.put(node, created)
            layoutContent(host)
        }
    }

    private fun applyText(
        node: HostNode,
        text: String,
        values: FloatArray,
        names: Array<String>,
        styleOnly: Boolean = false,
        paragraph: WhiskerParagraph? = null,
        preparedContent: Long = 0,
    ) {
        require(values.size >= 37)
        require(values[0].isFinite() && values[0] > 0f)
        require(values[1] in 1f..1000f && values[1] == values[1].toInt().toFloat())
        require(values[2] in 0f..2f && values[2] == values[2].toInt().toFloat())
        require(values[27] == 0f || values[27] == 1f)
        require(values[28] in 0f..2f && values[28] == values[28].toInt().toFloat())
        require(values[29] >= 0f && values[29] == values[29].toInt().toFloat())
        require(values[30] == 0f || values[30] == 1f)
        require(values[31] == 0f || values[31] == 1f)
        val featureCount = values[32].toInt()
        require(featureCount >= 0 && values[32] == featureCount.toFloat())
        val familyCount = values[33].toInt()
        require(familyCount > 0 && values[33] == familyCount.toFloat())
        require(values[34].isFinite() && values[34] >= 0f)
        require(values[35].isFinite())
        require(names.size >= 3 + familyCount + featureCount)
        val families = names.slice(3 until 3 + familyCount)
        require(families.all(String::isNotEmpty))
        val settings = names.drop(3 + familyCount).map(::parseFontSetting)
        val features = settings.take(featureCount).map {
            WhiskerFontFeature(it.first, it.second.toLong())
        }
        val variations = settings.drop(featureCount).map {
            WhiskerFontVariation(it.first, it.second.toFloat())
        }
        val mounted = requireNotNull(node.mountedElement)
        val content = WhiskerTextContent(
                    value = text,
                    paragraph = paragraph,
                    preparedContent = preparedContent,
                    fontFamilies = families,
                    fontSize = values[0],
                    fontWeight = values[1].toInt(),
                    fontStyle = WhiskerFontStyle.entries[values[2].toInt()],
                    lineHeight = values[34].takeIf { it > 0f },
                    letterSpacing = values[35],
                    fontFeatures = features,
                    fontVariations = variations,
                    fontOpticalSizing = if (values[31] == 0f) {
                        WhiskerFontOpticalSizing.AUTO
                    } else {
                        WhiskerFontOpticalSizing.NONE
                    },
                    color = if (values[7] == 0f) {
                        parseNamedColor(names[0])
                    } else {
                        rgba(values[3], values[4], values[5], values[6])
                    },
                    direction = WhiskerTextDirection.entries[values[36].toInt()],
                    alignment = WhiskerTextAlignment.entries[values[24].toInt()],
                    indent = WhiskerTextIndent(
                        logicalPixels = values[25],
                        percentage = values[26],
                    ),
                    wrap = values[27] != 0f,
                    wordBreak = WhiskerTextWordBreak.entries[values[28].toInt()],
                    maxLines = values[29].toInt(),
                    overflow = WhiskerTextOverflow.entries[values[30].toInt()],
                    decoration = if (values[17] == 0f) null else WhiskerTextDecoration(
                        line = if (values[17].toInt() and 1 != 0) {
                            WhiskerTextDecorationLine.UNDERLINE
                        } else {
                            WhiskerTextDecorationLine.LINE_THROUGH
                        },
                        style = WhiskerTextDecorationStyle.entries[values[18].toInt()],
                        color = if (values[23] == 0f) {
                            parseNamedColor(names[2])
                        } else {
                            rgba(values[19], values[20], values[21], values[22])
                        },
                    ),
                    shadow = if (values[8] == 0f) null else WhiskerTextShadow(
                        offsetX = values[9],
                        offsetY = values[10],
                        blurRadius = values[11],
                        color = if (values[16] == 0f) {
                            parseNamedColor(names[1])
                        } else {
                            rgba(values[12], values[13], values[14], values[15])
                        },
                    ),
                )
        setText(mounted, content, styleOnly)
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

    private fun parseFontSetting(value: String): Pair<String, Double> {
        val separator = value.indexOf('=')
        require(separator == 4)
        return value.substring(0, separator) to value.substring(separator + 1).toDouble()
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
        refreshClipPath(node)
    }

    private fun applyBackgroundLayers(node: HostNode, operation: HostSceneOperation) {
        val numbers = operation.numbers ?: FloatArray(0)
        val layers = if (numbers.isEmpty()) {
            emptyList()
        } else {
            requireNotNull(projectedBackgroundLayerOperations(operation)).map {
                decodeBackgroundLayer(
                    it,
                    root.resources.displayMetrics.density,
                    rasterResources,
                )
            }
        }
        setBackgroundLayers(node, layers)
    }

    private fun setBackgroundLayers(node: HostNode, layers: List<HostBackgroundLayer>) {
        node.backgroundLayers = if (layers.isEmpty()) null else HostBackgroundLayers(layers)
        node.paint?.let { applyPaint(node, it) }
    }

    private fun applyBoxShadows(node: HostNode, operation: HostSceneOperation) {
        val values = requireNotNull(operation.numbers)
        val names = requireNotNull(operation.names)
        val shadows = values.indices.step(BOX_SHADOW_PACKED_SIZE).map { offset ->
            HostBoxShadow(
                offsetX = values[offset] * root.resources.displayMetrics.density,
                offsetY = values[offset + 1] * root.resources.displayMetrics.density,
                blurRadius = values[offset + 2] * root.resources.displayMetrics.density,
                spreadRadius = values[offset + 3] * root.resources.displayMetrics.density,
                inset = values[offset + 4] != 0f,
                color = if (values[offset + 5] == 0f) {
                    parseNamedColor(names[offset / BOX_SHADOW_PACKED_SIZE])
                } else {
                    rgba(
                        values[offset + 6],
                        values[offset + 7],
                        values[offset + 8],
                        values[offset + 9],
                    )
                },
            )
        }
        setBoxShadows(node, shadows)
    }

    private fun setBoxShadows(node: HostNode, shadows: List<HostBoxShadow>) {
        node.boxShadows = shadows
        node.invalidate()
        (node.parent as? View)?.invalidate()
    }

    private fun applyClipPath(node: HostNode, operation: HostSceneOperation) {
        val values = operation.numbers ?: FloatArray(0)
        node.clipPath = if (values.isEmpty()) {
            null
        } else {
            val density = root.resources.displayMetrics.density
            fun coordinates(offset: Int) = (0 until 4).map { index ->
                val cursor = offset + index * 2
                HostPaintCoordinate(values[cursor] * density, values[cursor + 1])
            }
            val referenceBox = when (values[0].toInt()) {
                BACKGROUND_BOX_PADDING -> HostClipReferenceBox.Padding
                BACKGROUND_BOX_CONTENT -> HostClipReferenceBox.Content
                else -> HostClipReferenceBox.Border
            }
            when (values[1].toInt()) {
                CLIP_SHAPE_CIRCLE -> HostCircleClipPath(
                    referenceBox, coordinate(values, 2, density),
                    coordinate(values, 4, density), coordinate(values, 6, density),
                )
                CLIP_SHAPE_ELLIPSE -> HostEllipseClipPath(
                    referenceBox, coordinate(values, 2, density), coordinate(values, 4, density),
                    coordinate(values, 6, density), coordinate(values, 8, density),
                )
                CLIP_SHAPE_PATH -> {
                    val commandCount = values[3].toInt()
                    HostPathClipPath(
                        referenceBox = referenceBox,
                        evenOdd = values[2].toInt() == FILL_RULE_EVEN_ODD,
                        commands = (0 until commandCount).map { commandIndex ->
                            val offset = CLIP_PATH_HEADER_SIZE + commandIndex * PATH_COMMAND_PACKED_SIZE
                            HostPathCommand(
                                kind = values[offset].toInt(),
                                points = (0 until 6).map { pointIndex ->
                                    coordinate(values, offset + 1 + pointIndex * 2, density)
                                },
                            )
                        },
                    )
                }
                else -> HostInsetClipPath(
                    referenceBox = referenceBox,
                    edges = coordinates(2),
                    radiiHorizontal = coordinates(10),
                    radiiVertical = coordinates(18),
                )
            }
        }
        refreshClipPath(node)
    }

    private fun coordinate(values: FloatArray, offset: Int, density: Float) =
        HostPaintCoordinate(values[offset] * density, values[offset + 1])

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
