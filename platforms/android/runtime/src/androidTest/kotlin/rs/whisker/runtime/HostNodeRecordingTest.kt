package rs.whisker.runtime

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.view.View
import android.view.View.MeasureSpec
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import rs.whisker.runtime.paint.HostBoxPaint
import rs.whisker.runtime.paint.HostBoxShadow
import rs.whisker.runtime.paint.applyBoxPaint
import rs.whisker.runtime.scene.HostNode

private class CountingView(context: Context) : View(context) {
    var draws = 0

    override fun onDraw(canvas: Canvas) {
        draws++
    }
}

@RunWith(AndroidJUnit4::class)
class HostNodeRecordingTest {
    private val context: Context = ApplicationProvider.getApplicationContext()

    private fun mounted(onMain: (HostNode, CountingView) -> Unit) {
        InstrumentationRegistry.getInstrumentation().runOnMainSync {
            val node = HostNode(context, "view", null)
            val child = CountingView(context)
            node.addView(child)
            node.measure(
                MeasureSpec.makeMeasureSpec(40, MeasureSpec.EXACTLY),
                MeasureSpec.makeMeasureSpec(40, MeasureSpec.EXACTLY),
            )
            node.layout(0, 0, 40, 40)
            child.layout(0, 0, 40, 40)
            onMain(node, child)
        }
    }

    private fun HostNode.record() {
        draw(Canvas(Bitmap.createBitmap(40, 40, Bitmap.Config.ARGB_8888)))
    }

    @Test
    fun transparentNodeRecordsNoDescendants() = mounted { node, child ->
        node.alpha = 0f
        node.record()
        assertEquals(0, child.draws)
    }

    @Test
    fun nodeRecordsAgainAfterItBecomesOpaque() = mounted { node, child ->
        node.alpha = 0f
        node.record()
        node.alpha = 1f
        node.record()
        assertEquals(1, child.draws)
        node.alpha = 0f
        node.record()
        assertEquals(1, child.draws)
    }

    @Test
    fun partiallyTransparentNodeStillRecords() = mounted { node, child ->
        node.alpha = 0.01f
        node.record()
        assertEquals(1, child.draws)
    }

    @Test
    fun hiddenNodeWithVisibleDescendantKeepsRecordingItWhenOpaque() = mounted { node, child ->
        node.setWhiskerVisibility(false)
        node.record()
        assertEquals(1, child.draws)
    }

    @Test
    fun plainContainerSkipsItsOwnDraw() {
        InstrumentationRegistry.getInstrumentation().runOnMainSync {
            val node = HostNode(context, "view", null)
            assertTrue(node.willNotDraw())
        }
    }

    @Test
    fun paintingNodeDrawsAgainAndFlipsBack() {
        InstrumentationRegistry.getInstrumentation().runOnMainSync {
            val node = HostNode(context, "view", null)
            node.boxShadows = listOf(HostBoxShadow(1f, 1f, 0f, 0f, Color.BLACK, inset = false))
            assertFalse(node.willNotDraw())
            node.boxShadows = emptyList()
            assertTrue(node.willNotDraw())
            node.background = android.graphics.drawable.ColorDrawable(Color.RED)
            node.refreshWillNotDraw()
            assertFalse(node.willNotDraw())
            node.background = null
            node.refreshWillNotDraw()
            assertTrue(node.willNotDraw())
        }
    }

    @Test
    fun identicalPaintKeepsTheDrawableAndTransparentPaintRemovesIt() {
        InstrumentationRegistry.getInstrumentation().runOnMainSync {
            val node = HostNode(context, "view", null)
            val values = FloatArray(PACKED_SIZE)
            values[0] = 1f
            values[1] = 1f
            values[4] = 1f
            val paint = HostBoxPaint(values, Array(5) { "transparent" })
            applyBoxPaint(node, paint, 20f, 20f, 1f)
            val first = node.background
            assertTrue(first != null)
            applyBoxPaint(node, paint, 20f, 20f, 1f)
            assertTrue(first === node.background)
            val clear = HostBoxPaint(FloatArray(PACKED_SIZE), Array(5) { "transparent" })
            applyBoxPaint(node, clear, 20f, 20f, 1f)
            assertTrue(node.background == null)
        }
    }

    private companion object {
        const val PACKED_SIZE = 53
    }
}
