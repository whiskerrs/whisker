package rs.whisker.runtime

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Rect
import android.view.View
import android.view.ViewGroup
import android.widget.FrameLayout
import android.widget.LinearLayout
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.math.roundToInt
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotSame
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.BeforeClass
import org.junit.Test
import org.junit.runner.RunWith
import rs.whisker.module.ModuleGlue
import rs.whisker.module.ModuleReader
import rs.whisker.module.ModuleView
import rs.whisker.module.ViewContext
import rs.whisker.module.ViewGlue
import rs.whisker.runtime.bridge.MobileAbi
import rs.whisker.runtime.paint.HostRasterResourceStore
import rs.whisker.runtime.scene.HostScene

private class Card(context: ViewContext) : ModuleView() {
    val inner = LinearLayout(context.context).apply { addView(context.container) }
    override val view: View = FrameLayout(context.context).apply {
        setBackgroundColor(Color.RED)
        addView(inner)
    }

    init {
        alive += this
    }

    override fun close() {
        alive -= this
    }

    companion object {
        val alive = mutableListOf<Card>()
    }
}

@RunWith(AndroidJUnit4::class)
class ViewChildrenTest {
    companion object {
        /** The first View class of this process. */
        private const val CARD_CLASS = 1L

        @JvmStatic
        @BeforeClass
        fun registerCard() {
            BuiltInElementsFixture.install()
            ModuleGlue.registerView("test:Card", 1, object : ViewGlue {
                override fun create(context: ViewContext): ModuleView = Card(context)
                override fun run(target: ModuleView, member: Int, arguments: ModuleReader) = Unit
            })
        }
    }

    private val context = ApplicationProvider.getApplicationContext<Context>()
    private val density = context.resources.displayMetrics.density
    private val root = WhiskerContainerView(context)
    private val elements = WhiskerElementRegistry.newBindings().also {
        val names = listOf(WhiskerBuiltInElements.VIEW, WhiskerBuiltInElements.MODULE_CONTAINER)
        val registrations = names.mapIndexed { index, name ->
            WhiskerElementRegistration(
                index + 1, name, WhiskerChildPolicy.Elements, WhiskerMeasurement.None,
            )
        }
        assertTrue(WhiskerElementRegistry.bind(it, registrations))
    }
    private val scene = HostScene(
        root, context, { _, _, _ -> }, { _, _, _ -> }, { _ -> }, HostRasterResourceStore(), elements,
    )
    private var revision = 0L

    private fun onUiThread(body: () -> Unit) {
        Card.alive.clear()
        InstrumentationRegistry.getInstrumentation().runOnMainSync(body)
    }

    private fun apply(vararg operations: HostSceneOperation, views: ByteArray? = null) {
        val base = revision++
        scene.applyFrame(
            if (views == null) frameBytes(1, revision, operations.toList(), base)
            else frameBytes(1, revision, operations.toList(), views = views),
        )
        val size = View.MeasureSpec.makeMeasureSpec(px(200), View.MeasureSpec.EXACTLY)
        root.measure(size, size)
        root.layout(0, 0, px(200), px(200))
    }

    private fun px(value: Int) = (value * density).roundToInt()

    private fun create(node: Long, element: Int = 1) =
        hostOperation(MobileAbi.OP_CREATE, node, member = element)

    private fun insert(child: Long, parent: Long, index: Int = 0) =
        hostOperation(MobileAbi.OP_INSERT, parent = parent, child = child, index = index)

    private fun layout(node: Long, x: Float, y: Float, width: Float, height: Float) = hostOperation(
        MobileAbi.OP_LAYOUT, node,
        numbers = floatArrayOf(x, y, width, height, 12f, 12f, width - 24, height - 24),
    )

    /** The border is [top] above and 2 on the other sides. */
    private fun paint(node: Long, top: Float, radius: Float = 0f, background: String = "transparent") =
        hostOperation(
            MobileAbi.OP_PAINT, node,
            numbers = buildList {
                addAll(listOf(0f, 0f, 0f, 0f, 1f))
                for (width in listOf(top, 2f, 2f, 2f)) addAll(listOf(width, 0f))
                repeat(4) { addAll(listOf(0f, 0f, 0f, 0f, 1f)) }
                repeat(8) { addAll(listOf(radius, 0f)) }
                repeat(4) { add(1f) }
            }.toFloatArray(),
            names = arrayOf(background, "transparent", "transparent", "transparent", "transparent"),
        )

    /** A screen with a `Card` (2) that contains two Views (3 and 4). */
    private fun applyCard(radius: Float = 0f) {
        val views = ByteBuffer.allocate(32).order(ByteOrder.LITTLE_ENDIAN)
        views.putLong(2).putInt(0).putInt(16).putLong((1L shl 32) or 70).putLong(CARD_CLASS)
        revision = 0
        apply(
            create(1), create(2, element = 2), create(3), create(4),
            insert(3, parent = 2), insert(4, parent = 2, index = 1), insert(2, parent = 1),
            layout(2, 10f, 10f, 100f, 60f), layout(3, 12f, 15f, 20f, 10f), paint(2, 5f, radius),
            views = views.array(),
        )
    }

    /** Where [child] is in the element of [card]. */
    private fun origin(child: View, card: Card): Pair<Int, Int> {
        val rect = Rect()
        val node = card.view.parent as ViewGroup
        node.offsetDescendantRectToMyCoords(child, rect)
        return (rect.left + child.translationX + card.view.translationX).roundToInt() to
            (rect.top + child.translationY + card.view.translationY).roundToInt()
    }

    @Test
    fun childrenGoInTheContainerAtTheirOwnCoordinates() = onUiThread {
        applyCard()
        val card = Card.alive.single()
        val container = card.inner.getChildAt(0) as ViewGroup
        assertEquals(2, container.childCount)
        val (first, second) = List(2, container::getChildAt)
        assertEquals(px(100) - px(2) * 2, card.view.width)
        assertEquals(px(60) - px(5) - px(2), card.view.height)
        assertEquals(card.view.width to card.view.height, container.width to container.height)
        assertEquals(px(12) to px(15), origin(first, card))

        apply(paint(2, 8f))
        assertEquals(px(8).toFloat(), card.view.y)
        assertEquals(px(12) to px(15), origin(first, card))

        apply(hostOperation(MobileAbi.OP_Z_ORDER, 3, integer = 1))
        assertEquals(listOf(second, first), List(2, container::getChildAt))
        apply(create(5), insert(5, parent = 2, index = 2))
        assertEquals(3, container.childCount)
        assertSame(first, container.getChildAt(2))
        apply(
            hostOperation(MobileAbi.OP_REMOVE, parent = 2, child = 4),
            hostOperation(MobileAbi.OP_DELETE, 4),
        )
        assertEquals(2, container.childCount)
        assertNull(second.parent)
    }

    @Test
    fun onlyOverflowClipsTheViewToTheCorners() = onUiThread {
        applyCard(radius = 20f)
        apply(paint(2, 0f, radius = 20f), layout(2, 0f, 0f, 100f, 60f), layout(1, 0f, 0f, 200f, 200f))
        fun corner(): Int {
            val bitmap = Bitmap.createBitmap(px(200), px(200), Bitmap.Config.ARGB_8888)
            root.draw(Canvas(bitmap))
            return bitmap.getPixel(px(3), px(1))
        }
        assertEquals(Color.RED, corner())
        apply(hostOperation(MobileAbi.OP_CLIP, 2, flags = 3))
        assertEquals(0, Color.alpha(corner()))
    }

    @Test
    fun aSnapshotReplacesTheView() = onUiThread {
        applyCard()
        val old = Card.alive.single()
        applyCard()
        val card = Card.alive.single()
        assertNotSame(old, card)
        assertNull(old.view.parent)
        assertEquals(2, (card.inner.getChildAt(0) as ViewGroup).childCount)
    }

    @Test
    fun anAuthorsTestGetsAnEmptyContainer() = onUiThread {
        val card = Card(ViewContext(context))
        assertEquals(0, (card.inner.getChildAt(0) as ViewGroup).childCount)
    }
}
