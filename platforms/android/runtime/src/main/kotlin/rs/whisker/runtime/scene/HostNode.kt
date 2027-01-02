package rs.whisker.runtime.scene

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Canvas
import android.graphics.Matrix
import android.graphics.Path
import android.graphics.Rect
import android.graphics.RectF
import android.os.Build
import android.view.MotionEvent
import android.view.PointerIcon
import android.view.View
import android.view.accessibility.AccessibilityNodeInfo
import rs.whisker.runtime.WhiskerView
import rs.whisker.module.ModuleView
import rs.whisker.runtime.WhiskerBuiltInElements
import rs.whisker.runtime.WhiskerChildPolicy
import rs.whisker.runtime.WhiskerContainerView
import rs.whisker.runtime.WhiskerMountedElement
import rs.whisker.runtime.paint.AppliedBoxPaint
import rs.whisker.runtime.paint.HostBoxPaint
import rs.whisker.runtime.paint.HostBackgroundLayers
import rs.whisker.runtime.paint.HostBoxShadow
import rs.whisker.runtime.paint.HostBackdropBlurRenderer
import rs.whisker.runtime.paint.HostClipPath
import rs.whisker.runtime.paint.HostImageRendering
import rs.whisker.runtime.paint.ResolvedBoxGeometry
import rs.whisker.runtime.paint.normalizeRadii
import rs.whisker.runtime.paint.drawInsetBoxShadows
import rs.whisker.runtime.paint.drawOuterBoxShadows

/** Mutable logical geometry attached to one Host scene node. */
internal data class HostGeometry(
    var x: Float = 0f,
    var y: Float = 0f,
    var width: Float = 0f,
    var height: Float = 0f,
    var contentX: Float = 0f,
    var contentY: Float = 0f,
    var contentWidth: Float = 0f,
    var contentHeight: Float = 0f,
)

internal data class HostAccessibility(
    val label: String?,
    val hint: String?,
    val role: String?,
    val identifier: String?,
    val hidden: Boolean,
    val modal: Boolean,
    val disabled: Boolean?,
    val selected: Boolean?,
    val checked: String?,
    val expanded: Boolean?,
)

/**
 * Common Android wrapper for every built-in or custom Whisker element.
 *
 * The scene owner controls hierarchy and geometry. Element modules only own
 * the mounted content View placed inside this wrapper.
 */
internal class HostNode(
    context: Context,
    val element: String,
    private val root: WhiskerView?,
) : WhiskerContainerView(context) {
    val geometry = HostGeometry()
    var paint: HostBoxPaint? = null
    var backgroundLayers: HostBackgroundLayers? = null
    var boxShadows: List<HostBoxShadow> = emptyList()
        set(value) {
            field = value
            refreshWillNotDraw()
        }
    internal var appliedBoxPaint: AppliedBoxPaint? = null

    /** False when the applied box paint has no visible background, border, or image layer. */
    var paintsBox: Boolean = true

    /** Visible draws the box paint stacks; like [paintsBox], it assumes a paint until one is applied. */
    var boxPaintLayers: Int = 1
    var clipPath: HostClipPath? = null
    var mountedElement: WhiskerMountedElement? = null
    var elementType: Int = 0

    /** Takes the place of [mountedElement] in a [WhiskerBuiltInElements.MODULE_VIEW]. */
    var moduleView: ModuleView? = null
        private set

    /** What [moduleView] places inside itself, only in a [WhiskerBuiltInElements.MODULE_CONTAINER]. */
    val moduleContainer: WhiskerContainerView? =
        if (element != WhiskerBuiltInElements.MODULE_CONTAINER) null
        else WhiskerContainerView(context).apply {
            layoutParams = LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT)
        }

    val content: View?
        get() = mountedElement?.view ?: moduleView?.view

    fun placeModuleView(placed: ModuleView) {
        moduleView = placed
        if (!whiskerVisible) placed.view.visibility = INVISIBLE
        addView(placed.view, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
    }

    fun removeModuleView(): ModuleView? = moduleView?.also {
        removeView(it.view)
        moduleView = null
    }

    var zOrder: Int = 0
    var imageRendering: HostImageRendering = HostImageRendering.Auto
    var backdropBlur: Float = 0f
        set(value) {
            if (value == field) return
            if (value <= 0f) {
                backdropRenderer = null
            }
            field = value
            updateBackdropRegistration()
            refreshWillNotDraw()
            invalidate()
        }
    internal var hitTestBehavior: Int = 0
        private set
    internal var cursorKeyword: Int = 0
        private set

    private val localTransform = Matrix()
    private var layoutTranslationX = 0f
    private var layoutTranslationY = 0f
    internal var nativeTransformTranslationX = 0f
        private set
    internal var nativeTransformTranslationY = 0f
        private set
    private var needsCanvasTransformFallback = false
    private var needsSoftwareCanvasTransform = false
    private var overflowClipRect = RectF()
    private var overflowClipContentBox = RectF()
    private var overflowClipMounted: WhiskerMountedElement? = null
    private var overflowClipPath: Path? = null
    private var contentClipPath: Path? = null
    private var paintClipPath: Path? = null
    private var resolvedBoxGeometry: ResolvedBoxGeometry? = null
    private var backdropRenderer: HostBackdropBlurRenderer? = null
    private val backdropClip = Path()
    private var backdropClipGeometry: ResolvedBoxGeometry? = null
    private var whiskerVisible = true

    init {
        setWillNotDraw(true)
    }

    /**
     * A node that paints nothing of its own skips [draw] and only dispatches to
     * its children. Call after anything [draw] reads changes.
     */
    fun refreshWillNotDraw() {
        setWillNotDraw(
            background == null &&
                boxShadows.isEmpty() &&
                paintClipPath == null &&
                backdropBlur <= 0f &&
                !needsCanvasTransformFallback &&
                !needsSoftwareCanvasTransform,
        )
    }

    fun setHitTestBehavior(value: Int) {
        require(value in 0..3)
        hitTestBehavior = value
    }

    fun setAccessibility(value: HostAccessibility) {
        val hasSemantics = value.label != null || value.hint != null || value.role != null ||
            value.disabled != null || value.selected != null || value.checked != null ||
            value.expanded != null
        contentDescription = value.label
        isEnabled = value.disabled != true
        isSelected = value.selected == true
        importantForAccessibility = if (value.hidden) {
            IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
        } else if (hasSemantics) {
            IMPORTANT_FOR_ACCESSIBILITY_YES
        } else {
            IMPORTANT_FOR_ACCESSIBILITY_AUTO
        }
        if (Build.VERSION.SDK_INT >= 28) isScreenReaderFocusable = hasSemantics
        if (Build.VERSION.SDK_INT >= 28) {
            isAccessibilityHeading = value.role == "header"
            accessibilityPaneTitle = value.label.takeIf { value.modal }
        }
        accessibilityDelegate = object : View.AccessibilityDelegate() {
            override fun onInitializeAccessibilityNodeInfo(host: View, info: AccessibilityNodeInfo) {
                super.onInitializeAccessibilityNodeInfo(host, info)
                if (Build.VERSION.SDK_INT >= 18) info.viewIdResourceName = value.identifier
                info.className = when (value.role) {
                    "button" -> android.widget.Button::class.java.name
                    "image" -> android.widget.ImageView::class.java.name
                    "text", "header", "link" -> android.widget.TextView::class.java.name
                    "checkbox" -> android.widget.CheckBox::class.java.name
                    "radio" -> android.widget.RadioButton::class.java.name
                    "switch" -> android.widget.Switch::class.java.name
                    "adjustable" -> android.widget.SeekBar::class.java.name
                    "searchbox" -> android.widget.EditText::class.java.name
                    "tab" -> android.widget.Button::class.java.name
                    else -> android.view.ViewGroup::class.java.name
                }
                if (Build.VERSION.SDK_INT >= 26) info.hintText = value.hint
                value.checked?.let { checked ->
                    info.isCheckable = true
                    info.isChecked = checked == "true"
                }
                if (Build.VERSION.SDK_INT >= 30) {
                    info.stateDescription = when {
                        value.checked == "mixed" -> "mixed"
                        value.expanded == true -> "expanded"
                        value.expanded == false -> "collapsed"
                        else -> null
                    }
                }
            }
        }
    }

    fun setCursorKeyword(value: Int) {
        require(value in 0..34)
        cursorKeyword = value
        if (Build.VERSION.SDK_INT >= 24) {
            pointerIcon = if (value == 0) null else PointerIcon.getSystemIcon(
                context,
                when (value) {
                    1 -> PointerIcon.TYPE_ARROW
                    2 -> PointerIcon.TYPE_NULL
                    3 -> PointerIcon.TYPE_CONTEXT_MENU
                    4 -> PointerIcon.TYPE_HELP
                    5 -> PointerIcon.TYPE_HAND
                    6, 7 -> PointerIcon.TYPE_WAIT
                    8 -> PointerIcon.TYPE_CELL
                    9 -> PointerIcon.TYPE_CROSSHAIR
                    10 -> PointerIcon.TYPE_TEXT
                    11 -> PointerIcon.TYPE_VERTICAL_TEXT
                    12 -> PointerIcon.TYPE_ALIAS
                    13 -> PointerIcon.TYPE_COPY
                    14 -> PointerIcon.TYPE_ALL_SCROLL
                    15, 16 -> PointerIcon.TYPE_NO_DROP
                    17 -> PointerIcon.TYPE_GRAB
                    18 -> PointerIcon.TYPE_GRABBING
                    19, 22, 24, 29 -> PointerIcon.TYPE_HORIZONTAL_DOUBLE_ARROW
                    20, 21, 23, 30 -> PointerIcon.TYPE_VERTICAL_DOUBLE_ARROW
                    25, 28, 31 -> PointerIcon.TYPE_TOP_RIGHT_DIAGONAL_DOUBLE_ARROW
                    26, 27, 32 -> PointerIcon.TYPE_TOP_LEFT_DIAGONAL_DOUBLE_ARROW
                    33 -> PointerIcon.TYPE_ZOOM_IN
                    34 -> PointerIcon.TYPE_ZOOM_OUT
                    else -> PointerIcon.TYPE_ARROW
                },
            )
        }
    }

    /**
     * Sets this element's computed CSS visibility without hiding its View subtree.
     *
     * `View.INVISIBLE` would also suppress a descendant whose own computed
     * visibility is `visible`, which is not CSS visibility semantics.
     */
    fun setWhiskerVisibility(visible: Boolean) {
        if (whiskerVisible == visible) return
        whiskerVisible = visible
        if (!visible) clearFocus()
        mountedElement?.let { mounted ->
            if (mounted.childrenHost() == null) {
                mounted.view.visibility = if (visible) VISIBLE else INVISIBLE
            }
        }
        moduleView?.view?.visibility = if (visible) VISIBLE else INVISIBLE
        invalidate()
    }

    /**
     * Re-records this node when it crosses fully transparent: [draw] and
     * [dispatchDraw] record nothing at alpha 0, and an alpha-only change does
     * not dirty the display list on its own.
     */
    override fun setAlpha(alpha: Float) {
        val wasTransparent = this.alpha == 0f
        super.setAlpha(alpha)
        if (wasTransparent != (alpha == 0f)) invalidate()
    }

    override fun dispatchDraw(canvas: Canvas) {
        if (alpha == 0f) return
        super.dispatchDraw(canvas)
    }

    override fun dispatchTouchEvent(event: MotionEvent): Boolean {
        if (!whiskerVisible) return false
        return when (hitTestBehavior) {
            1 -> false
            2 -> onTouchEvent(event)
            else -> super.dispatchTouchEvent(event)
        }
    }

    override fun onTouchEvent(event: MotionEvent): Boolean =
        whiskerVisible && super.onTouchEvent(event)

    /** [contentBox] is in physical pixels relative to this node's border box. */
    fun setOverflowClipGeometry(geometry: ResolvedBoxGeometry, contentBox: RectF) {
        val previous = resolvedBoxGeometry
        resolvedBoxGeometry = geometry
        if (
            previous != null && overflowClipMounted === mountedElement &&
            overflowClipContentBox == contentBox &&
            previous.width == geometry.width && previous.height == geometry.height &&
            previous.borderWidths.contentEquals(geometry.borderWidths) &&
            previous.cornerRadii.contentEquals(geometry.cornerRadii)
        ) {
            return
        }
        overflowClipContentBox = RectF(contentBox)
        overflowClipMounted = mountedElement
        val top = geometry.borderWidths[0].coerceIn(0f, geometry.height)
        val right = geometry.borderWidths[1].coerceIn(0f, geometry.width)
        val bottom = geometry.borderWidths[2].coerceIn(0f, geometry.height)
        val left = geometry.borderWidths[3].coerceIn(0f, geometry.width)
        overflowClipRect = RectF(left, top, geometry.width - right, geometry.height - bottom)
        contentClipPath = leafContentClipPath(geometry, contentBox)
        if (overflowClipRect.isEmpty) {
            overflowClipPath = Path()
            invalidate()
            return
        }
        val inner = insetRadii(geometry.cornerRadii, top, right, bottom, left, overflowClipRect)
        overflowClipPath = Path().apply {
            addRoundRect(overflowClipRect, inner, Path.Direction.CW)
        }
        invalidate()
    }

    /**
     * Rounds a childless element's native content like a CSS replaced element,
     * or returns null when its content corners are square.
     */
    private fun leafContentClipPath(geometry: ResolvedBoxGeometry, contentBox: RectF): Path? {
        val isLeaf = element == WhiskerBuiltInElements.MODULE_VIEW ||
            mountedElement?.registration?.childPolicy == WhiskerChildPolicy.None
        if (!isLeaf) return null
        if (contentBox.isEmpty) return null
        val radii = insetRadii(
            geometry.cornerRadii,
            contentBox.top.coerceAtLeast(0f),
            (geometry.width - contentBox.right).coerceAtLeast(0f),
            (geometry.height - contentBox.bottom).coerceAtLeast(0f),
            contentBox.left.coerceAtLeast(0f),
            contentBox,
        )
        if (radii.all { it == 0f }) return null
        return Path().apply { addRoundRect(contentBox, radii, Path.Direction.CW) }
    }

    private fun insetRadii(
        outer: FloatArray,
        top: Float,
        right: Float,
        bottom: Float,
        left: Float,
        box: RectF,
    ): FloatArray = normalizeRadii(
        floatArrayOf(
            (outer[0] - left).coerceAtLeast(0f),
            (outer[1] - top).coerceAtLeast(0f),
            (outer[2] - right).coerceAtLeast(0f),
            (outer[3] - top).coerceAtLeast(0f),
            (outer[4] - right).coerceAtLeast(0f),
            (outer[5] - bottom).coerceAtLeast(0f),
            (outer[6] - left).coerceAtLeast(0f),
            (outer[7] - bottom).coerceAtLeast(0f),
        ),
        box.width(),
        box.height(),
    )

    fun setPaintClipPath(path: Path?) {
        paintClipPath = path
        refreshWillNotDraw()
        invalidate()
        (parent as? android.view.View)?.invalidate()
    }

    fun resolvedBorderWidths(): FloatArray = resolvedBoxGeometry?.borderWidths ?: FloatArray(4)

    fun setLayoutPosition(x: Float, y: Float) {
        layoutTranslationX = x
        layoutTranslationY = y
        val noted = root?.beginBackdropBoundsChange(this) == true
        val marked = root?.beginBackdropPropertyChange(this, BackdropChange.Transform) == true
        try {
            translationX = x + nativeTransformTranslationX
            translationY = y + nativeTransformTranslationY
            // The blur bakes this node's offset from the root into its own recording.
            if (backdropBlur > 0f) repositionBackdrop()
        } finally {
            if (marked) root?.endBackdropPropertyChange()
            if (noted) root?.endBackdropBoundsChange()
        }
    }

    /** Sets this node's opacity, which never changes what a backdrop below it records. */
    fun setOpacity(value: Float) {
        if (alpha == value) return
        val marked = root?.beginBackdropPropertyChange(this, BackdropChange.Opacity) == true
        try {
            alpha = value
        } finally {
            if (marked) root?.endBackdropPropertyChange()
        }
    }

    /**
     * True when this node paints anything of its own, or any child, before [child]. A backdrop
     * capture replays that content inline, so moving this node changes the recorded pixels.
     */
    fun paintsBeforeChild(child: View): Boolean {
        if (paintsBox || boxShadows.isNotEmpty()) return true
        for (index in 0 until childCount) {
            val earlier = getChildAt(index)
            if (earlier === child) return false
            if (earlier.visibility == VISIBLE) return true
        }
        return true
    }

    /** Applies a protocol transform around the local border-box origin. */
    @SuppressLint("NewApi")
    fun setLocalTransform(values: FloatArray, density: Float) {
        require(isProjectableFlatPlaneTransform(values))
        require(density.isFinite() && density > 0f)
        val drewWithCanvasTransform = drawsWithCanvasTransform()
        if (drewWithCanvasTransform) (parent as? android.view.View)?.invalidate()
        localTransform.setValues(
            floatArrayOf(
                values[0], values[4], values[12] * density,
                values[1], values[5], values[13] * density,
                values[3] / density, values[7] / density, values[15],
            ),
        )
        val isAxisAligned = values[1] == 0f && values[4] == 0f && values[3] == 0f &&
            values[7] == 0f && values[15] == 1f
        // A pure translation keeps every backdrop recording below this node valid in root space.
        // Scale is left to a full re-record, as the blur's offset math does not account for it.
        val translationOnly = isAxisAligned && values[0] == 1f && values[5] == 1f &&
            scaleX == 1f && scaleY == 1f && !drewWithCanvasTransform
        val noted = root?.beginBackdropBoundsChange(this) == true
        val marked = translationOnly &&
            root?.beginBackdropPropertyChange(this, BackdropChange.Transform) == true
        try {
            applyLocalTransform(values, density, isAxisAligned, drewWithCanvasTransform)
        } finally {
            if (marked) root?.endBackdropPropertyChange()
            if (noted) root?.endBackdropBoundsChange()
        }
    }

    private fun applyLocalTransform(
        values: FloatArray,
        density: Float,
        isAxisAligned: Boolean,
        drewWithCanvasTransform: Boolean,
    ) {
        if (isAxisAligned) {
            clearNativeTransform()
            pivotX = 0f
            pivotY = 0f
            scaleX = values[0]
            scaleY = values[5]
            nativeTransformTranslationX = values[12] * density
            nativeTransformTranslationY = values[13] * density
            translationX = layoutTranslationX + nativeTransformTranslationX
            translationY = layoutTranslationY + nativeTransformTranslationY
            needsCanvasTransformFallback = false
            needsSoftwareCanvasTransform = false
        } else {
            pivotX = 0f
            pivotY = 0f
            scaleX = 1f
            scaleY = 1f
            nativeTransformTranslationX = 0f
            nativeTransformTranslationY = 0f
            translationX = layoutTranslationX
            translationY = layoutTranslationY
            needsCanvasTransformFallback = !applyNativeTransform(localTransform)
            needsSoftwareCanvasTransform = !needsCanvasTransformFallback
        }
        refreshWillNotDraw()
        // View properties and the RenderNode animation matrix invalidate on their own without
        // re-recording any display list. Re-recording here every animated frame would also make
        // every backdrop blur painted after this node capture again.
        if (drewWithCanvasTransform || drawsWithCanvasTransform()) {
            invalidate()
            (parent as? android.view.View)?.invalidate()
        } else if (backdropBlur > 0f) {
            // The blur bakes this node's offset from the root into its own recording.
            repositionBackdrop(selfMoved = true)
        }
    }

    private fun drawsWithCanvasTransform(): Boolean =
        needsCanvasTransformFallback || (needsSoftwareCanvasTransform && !isHardwareAccelerated)

    @SuppressLint("NewApi")
    private fun applyNativeTransform(matrix: Matrix): Boolean {
        if (!animationMatrixAvailable) return false
        return try {
            // setAnimationMatrix existed on RenderNode from API 21 and became public in API 29.
            // Unlike Canvas.concat, ViewGroup uses this matrix for native child hit testing too.
            setAnimationMatrix(matrix.takeUnless(Matrix::isIdentity))
            true
        } catch (_: NoSuchMethodError) {
            // An unusual OEM implementation may omit the formerly hidden method. Remember that
            // once so animated frames do not repeatedly pay for a linkage exception.
            animationMatrixAvailable = false
            false
        }
    }

    @SuppressLint("NewApi")
    private fun clearNativeTransform() {
        if (!animationMatrixAvailable) return
        try {
            setAnimationMatrix(null)
        } catch (_: NoSuchMethodError) {
            animationMatrixAvailable = false
        }
    }

    override fun drawChild(canvas: Canvas, child: View, drawingTime: Long): Boolean {
        val clip = contentClipPath?.takeIf { child === content }
            ?: return drawUnclippedChild(canvas, child, drawingTime)
        val save = canvas.save()
        canvas.clipPath(clip)
        val result = drawUnclippedChild(canvas, child, drawingTime)
        canvas.restoreToCount(save)
        return result
    }

    private fun drawUnclippedChild(canvas: Canvas, child: View, drawingTime: Long): Boolean =
        root?.drawBackdropCaptureChild(canvas, child) ?: super.drawChild(canvas, child, drawingTime)

    override fun draw(canvas: Canvas) {
        if (alpha == 0f) return
        if (
            !needsCanvasTransformFallback &&
            (!needsSoftwareCanvasTransform || canvas.isHardwareAccelerated)
        ) {
            drawClipped(canvas)
            return
        }
        val save = canvas.save()
        canvas.concat(localTransform)
        drawClipped(canvas)
        canvas.restoreToCount(save)
    }

    private fun drawClipped(canvas: Canvas) {
        val save = canvas.save()
        paintClipPath?.let(canvas::clipPath)
        if (whiskerVisible) {
            drawOuterBoxShadows(canvas, resolvedBoxGeometry, boxShadows)
            drawBackdropBlur(canvas)
            super.draw(canvas)
        } else {
            // View.draw() paints this node's background before dispatching
            // children. Dispatch only the child phase so a visible descendant
            // can override this node's hidden computed visibility.
            dispatchDraw(canvas)
        }
        canvas.restoreToCount(save)
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        updateBackdropRegistration()
    }

    override fun onDetachedFromWindow() {
        root?.updateBackdropNode(this, active = false)
        backdropRenderer = null
        super.onDetachedFromWindow()
    }

    internal fun invalidateBackdropCapture() {
        backdropRenderer?.invalidateCapture()
        invalidate()
    }

    internal fun recordedBackdropCrop(): IntArray? =
        backdropRenderer?.recordedCropBounds()

    internal fun hasOverflowClip(): Boolean = overflowClipPath != null

    /** Lets HWUI apply a fading alpha per draw instead of through an offscreen layer when nothing overlaps. */
    override fun hasOverlappingRendering(): Boolean {
        if (backdropBlur > 0f || boxShadows.isNotEmpty()) return true
        val childDraws = when (childCount) {
            0 -> 0
            1 -> {
                val child = getChildAt(0)
                when {
                    child is android.view.ViewGroup && child.childCount > 0 -> 2
                    child is WhiskerContainerView -> 0
                    else -> 1
                }
            }
            else -> 2
        }
        return drawsOverlap(if (paintsBox) boxPaintLayers else 0, childDraws)
    }

    /** Redraws at a new offset into the existing recording, which a move does not change. */
    internal fun repositionBackdrop(selfMoved: Boolean = false) {
        backdropRenderer?.notePositionChanged(selfMoved)
        invalidate()
    }

    private fun updateBackdropRegistration() {
        val captureRoot = root ?: return
        // A blur below a native scroll container is never drawn (see drawBackdropBlur), so it
        // must not make every scrolled frame invalidate it. Re-parenting detaches and re-attaches
        // the node, which re-evaluates this.
        captureRoot.updateBackdropNode(
            this,
            active = backdropBlur > 0f && isAttachedToWindow && captureRoot.canRecordBackdrop(this),
        )
    }

    private fun drawBackdropBlur(canvas: Canvas) {
        val captureRoot = root ?: return
        if (
            backdropBlur <= 0f || Build.VERSION.SDK_INT < 31 ||
            !captureRoot.canRecordBackdrop(this)
        ) {
            return
        }
        val clip = backdropClipPath() ?: return
        if (captureRoot.isRecordingBackdrop) {
            // A later capture shows this blur as last recorded rather than nesting another capture.
            backdropRenderer?.drawIntoCapture(canvas, captureRoot, this, clip)
            return
        }
        val renderer = backdropRenderer ?: HostBackdropBlurRenderer().also {
            backdropRenderer = it
        }
        renderer.draw(canvas, captureRoot, this, backdropBlur, clip)
    }

    private fun backdropClipPath(): Path? {
        val geometry = resolvedBoxGeometry ?: return null
        // Each layout pass assigns a new geometry instance, so identity is enough to reuse the
        // clip across the redraws a moving backdrop causes.
        if (geometry !== backdropClipGeometry) {
            backdropClip.rewind()
            backdropClip.addRoundRect(
                0f,
                0f,
                geometry.width,
                geometry.height,
                geometry.cornerRadii,
                Path.Direction.CW,
            )
            backdropClipGeometry = geometry
        }
        return backdropClip
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        if (whiskerVisible) {
            drawInsetBoxShadows(canvas, resolvedBoxGeometry, boxShadows)
        }
    }

    override fun clipDescendants(
        canvas: Canvas,
        horizontal: Boolean,
        vertical: Boolean,
        visible: Rect,
    ) {
        val path = overflowClipPath
        if (path == null) {
            super.clipDescendants(canvas, horizontal, vertical, visible)
            return
        }
        if (horizontal && vertical) {
            canvas.clipPath(path)
            return
        }
        canvas.clipRect(
            if (horizontal) overflowClipRect.left else visible.left.toFloat(),
            if (vertical) overflowClipRect.top else visible.top.toFloat(),
            if (horizontal) overflowClipRect.right else visible.right.toFloat(),
            if (vertical) overflowClipRect.bottom else visible.bottom.toFloat(),
        )
    }

    private companion object {
        private var animationMatrixAvailable = true
    }
}

/**
 * True when a finite 4x4 transform can be flattened onto this View's z=0 plane.
 *
 * Android Canvas accepts a 3x3 homography. For points `(x, y, 0, 1)`, only
 * rows x, y, and w of the 4x4 matrix contribute to projected screen
 * coordinates, so every finite Whisker matrix has an exact flat-plane
 * projection. Depth is intentionally flattened at each HostNode; preserving a
 * shared 3D descendant space is a separate capability.
 */
internal fun isProjectableFlatPlaneTransform(values: FloatArray): Boolean =
    values.size == 16 && values.all(Float::isFinite)

/** True when partial alpha must apply to the composited node, not per draw; a count of 2 means "several". */
internal fun drawsOverlap(boxPaintLayers: Int, childDraws: Int): Boolean =
    boxPaintLayers + childDraws > 1
