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
import rs.whisker.runtime.paint.HostBoxShadow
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
}
