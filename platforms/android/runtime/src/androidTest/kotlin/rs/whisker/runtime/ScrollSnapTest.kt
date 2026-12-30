package rs.whisker.runtime

import android.content.Intent
import android.os.SystemClock
import android.view.MotionEvent
import android.widget.HorizontalScrollView
import android.widget.ScrollView
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/** The fixture has one child, so its only snap target is offset 0. */
@RunWith(AndroidJUnit4::class)
class ScrollSnapTest {
    /** Offsets reported from `start` until the content rests on the snap target. */
    private fun offsetsUntilSnapped(
        horizontal: Boolean,
        onOffset: (ScrollCancellationActivity) -> Unit = {},
        start: (ScrollCancellationActivity) -> Unit,
    ): List<Int> {
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val intent = Intent(instrumentation.context, ScrollCancellationActivity::class.java)
            .putExtra("horizontal", horizontal)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        ActivityScenario.launch<ScrollCancellationActivity>(intent).use { scenario ->
            instrumentation.waitForIdleSync()
            val snapped = CountDownLatch(1)
            val offsets = mutableListOf<Int>()
            scenario.onActivity { activity ->
                activity.scroll.setItemSnap(0.0, 0.0)
                activity.scroll.scrollTo(START, START)
                activity.scroll.installWhiskerPresentationSink { _, _ ->
                    offsets.add(activity.offset)
                    onOffset(activity)
                    if (activity.offset == 0) snapped.countDown()
                }
                start(activity)
            }
            assertTrue("the content must snap", snapped.await(10, TimeUnit.SECONDS))
            var result = emptyList<Int>()
            scenario.onActivity { result = offsets.toList() }
            return result
        }
    }

    /** Drags 150 px toward the end and returns the offset at release. */
    private fun drag(activity: ScrollCancellationActivity, holdBeforeRelease: Boolean): Int {
        val now = SystemClock.uptimeMillis()
        fun send(action: Int, time: Long, position: Float) {
            val x = if (activity.horizontal) position else 100f
            val y = if (activity.horizontal) 100f else position
            val event = MotionEvent.obtain(now, now + time, action, x, y, 0)
            activity.scroll.dispatchTouchEvent(event)
            event.recycle()
        }
        send(MotionEvent.ACTION_DOWN, 0, 250f)
        send(MotionEvent.ACTION_MOVE, 20, 200f)
        send(MotionEvent.ACTION_MOVE, 40, 150f)
        send(MotionEvent.ACTION_MOVE, 60, 100f)
        if (holdBeforeRelease) {
            for (time in 80L..300L step 20) send(MotionEvent.ACTION_MOVE, time, 100f)
        }
        send(MotionEvent.ACTION_UP, if (holdBeforeRelease) 310 else 70, 100f)
        return activity.offset
    }

    private fun verifyDragWithoutVelocitySnaps(horizontal: Boolean) {
        var released = 0
        val offsets = offsetsUntilSnapped(horizontal) { released = drag(it, holdBeforeRelease = true) }
        assertTrue("fixture must drag the content: released=$released", released > START)
        assertEquals("fixture must release without a fling: $offsets", released, offsets.max())
    }

    private fun verifyTouchFlingSurvivesStall(horizontal: Boolean) {
        var released = 0
        val offsets = offsetsUntilSnapped(horizontal) {
            it.stallDrawing()
            released = drag(it, holdBeforeRelease = false)
        }
        assertTrue(
            "the snap must wait for the fling: released=$released, $offsets",
            offsets.max() > released + MINIMUM_FLING,
        )
    }

    private fun verifyMovingFlingSurvivesStall(horizontal: Boolean) {
        var stalledAt = 0
        val offsets = offsetsUntilSnapped(
            horizontal,
            onOffset = {
                if (stalledAt == 0 && it.offset > START) {
                    stalledAt = it.offset
                    it.stallDrawing()
                }
            },
        ) { it.startMotion(smooth = false) }
        assertTrue(
            "the snap must wait for the fling: stalledAt=$stalledAt, $offsets",
            offsets.max() > stalledAt + MINIMUM_FLING,
        )
    }

    private fun verifyFlingAtEdgeSnaps(horizontal: Boolean) {
        var edge = 0
        val offsets = offsetsUntilSnapped(horizontal) {
            it.scroll.scrollTo(Int.MAX_VALUE, Int.MAX_VALUE)
            edge = it.offset
            if (horizontal) (it.nativeScroller as HorizontalScrollView).fling(8_000)
            else (it.nativeScroller as ScrollView).fling(8_000)
        }
        assertTrue("fixture must reach the edge: edge=$edge", edge > START)
        assertEquals("the edge must stop the fling: $offsets", edge, offsets.max())
    }

    @Test fun horizontalDragWithoutVelocitySnaps() = verifyDragWithoutVelocitySnaps(true)
    @Test fun verticalDragWithoutVelocitySnaps() = verifyDragWithoutVelocitySnaps(false)
    @Test fun horizontalTouchFlingSurvivesStall() = verifyTouchFlingSurvivesStall(true)
    @Test fun verticalTouchFlingSurvivesStall() = verifyTouchFlingSurvivesStall(false)
    @Test fun horizontalMovingFlingSurvivesStall() = verifyMovingFlingSurvivesStall(true)
    @Test fun verticalMovingFlingSurvivesStall() = verifyMovingFlingSurvivesStall(false)
    @Test fun horizontalFlingAtEdgeSnaps() = verifyFlingAtEdgeSnaps(true)
    @Test fun verticalFlingAtEdgeSnaps() = verifyFlingAtEdgeSnaps(false)

    private companion object {
        const val START = 1_000
        const val MINIMUM_FLING = 100
    }
}
