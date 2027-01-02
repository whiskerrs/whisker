package rs.whisker.runtime

import android.content.Intent
import android.widget.OverScroller
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlin.math.abs
import org.junit.Assert.assertTrue
import org.junit.BeforeClass
import org.junit.Test
import org.junit.runner.RunWith

/** The `scrollTo` command's `preserveMomentum` argument, through the element command path. */
@RunWith(AndroidJUnit4::class)
class ScrollMomentumTest {
    private class Outcome(val before: Int, val undisturbedEnd: Int, val samples: List<Int>)

    private fun shiftDuringFling(horizontal: Boolean, shift: Int, nativeSnap: Boolean = false): Outcome {
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val intent = Intent(instrumentation.context, ScrollCancellationActivity::class.java)
            .putExtra("horizontal", horizontal)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        ActivityScenario.launch<ScrollCancellationActivity>(intent).use { scenario ->
            instrumentation.waitForIdleSync()
            val rested = CountDownLatch(1)
            val samples = mutableListOf<Int>()
            var before = 0
            var undisturbedEnd = 0
            lateinit var mounted: WhiskerMountedElement
            scenario.onActivity { activity ->
                mounted = checkNotNull(scrollViewBindings().mount(ELEMENT_TYPE, activity) { _, _ -> })
                activity.host(mounted.view as WhiskerScrollContainerView)
            }
            instrumentation.waitForIdleSync()
            scenario.onActivity { activity ->
                if (nativeSnap) activity.scroll.setItemSnap(0.0, 0.0)
                val probe = OverScroller(activity)
                probe.fling(0, START, 0, VELOCITY, 0, 0, 0, Int.MAX_VALUE)
                undisturbedEnd = probe.finalY
                val interrupt = Runnable {
                    before = activity.offset
                    val density = activity.resources.displayMetrics.density
                    mounted.invokeCommand(
                        SCROLL_TO,
                        WhiskerValue.Map(
                            mapOf(
                                "offset" to WhiskerValue.Float((before + shift).toDouble() / density),
                                "smooth" to WhiskerValue.Bool(false),
                                "preserveMomentum" to WhiskerValue.Bool(true),
                            ),
                        ),
                    )
                    activity.scroll.post {
                        samples.add(activity.offset)
                        var still = 0
                        val sample = object : Runnable {
                            override fun run() {
                                still = if (activity.offset == samples.last()) still + 1 else 0
                                samples.add(activity.offset)
                                if (still == RESTING_FRAMES) rested.countDown()
                                else activity.scroll.postOnAnimation(this)
                            }
                        }
                        activity.scroll.postOnAnimation(sample)
                    }
                }
                activity.scroll.installWhiskerPresentationSink { _, _ ->
                    if (activity.offset > START) {
                        activity.scroll.installWhiskerPresentationSink(null)
                        activity.scroll.post(interrupt)
                    }
                }
                activity.startMotion(smooth = false)
            }
            assertTrue("the scroll must come to rest", rested.await(10, TimeUnit.SECONDS))
            assertTrue("fixture must interrupt a moving fling: before=$before", before > START)
            return Outcome(before, undisturbedEnd, samples)
        }
    }

    private fun verifyFlingContinues(horizontal: Boolean, shift: Int) {
        val outcome = shiftDuringFling(horizontal, shift)
        val samples = outcome.samples
        // The fling may advance a frame between the command and its deferred application.
        assertTrue(
            "the shift must apply to the moving offset: before=${outcome.before}, $samples",
            samples.first() >= outcome.before + shift,
        )
        assertTrue(
            "the fling must keep moving forward: $samples",
            samples.last() > samples.first() &&
                samples.zipWithNext().all { (previous, next) -> next >= previous },
        )
        assertTrue(
            "the fling must cover the distance it had left: " +
                "rest=${samples.last()}, undisturbedEnd=${outcome.undisturbedEnd}, shift=$shift",
            abs(samples.last() - (outcome.undisturbedEnd + shift)) <= END_TOLERANCE,
        )
    }

    @Test fun verticalFlingContinuesAfterForwardShift() = verifyFlingContinues(false, 400)
    @Test fun verticalFlingContinuesAfterBackwardShift() = verifyFlingContinues(false, -400)
    @Test fun horizontalFlingContinuesAfterForwardShift() = verifyFlingContinues(true, 400)
    @Test fun horizontalFlingContinuesAfterBackwardShift() = verifyFlingContinues(true, -400)

    @Test
    fun snappingScrollStopsWhenShifted() {
        for (horizontal in listOf(false, true)) {
            val outcome = shiftDuringFling(horizontal, -400, nativeSnap = true)
            assertTrue(
                "snap must not be overridden by a restarted fling: ${outcome.samples}",
                outcome.samples.all { it == outcome.samples.first() },
            )
        }
    }

    companion object {
        @JvmStatic
        @BeforeClass
        fun registerBuiltIns() {
            BuiltInElementsFixture.install()
        }

        private fun scrollViewBindings(): WhiskerElementBindings {
            val bindings = WhiskerElementRegistry.newBindings()
            val registration = WhiskerElementRegistration(
                elementType = ELEMENT_TYPE,
                name = WhiskerBuiltInElements.SCROLL_VIEW,
                childPolicy = WhiskerChildPolicy.Elements,
                measurement = WhiskerMeasurement.None,
                properties = listOf(
                    WhiskerPropertyBinding(1, "scroll-orientation", WhiskerValueKind.String),
                    WhiskerPropertyBinding(2, "item-snap", WhiskerValueKind.Map),
                    WhiskerPropertyBinding(3, "scroll-snap-stop", WhiskerValueKind.Bool),
                    WhiskerPropertyBinding(4, "enable-scroll", WhiskerValueKind.Bool),
                    WhiskerPropertyBinding(5, "show-scroll-indicator", WhiskerValueKind.Bool),
                    WhiskerPropertyBinding(6, "enable-refresh", WhiskerValueKind.Bool),
                    WhiskerPropertyBinding(7, "refreshing", WhiskerValueKind.Bool),
                ),
                events = listOf(
                    WhiskerEventBinding(1, "scroll", WhiskerValueKind.Map),
                    WhiskerEventBinding(2, "refresh", WhiskerValueKind.Map),
                ),
                commands = listOf(
                    WhiskerCommandBinding(SCROLL_TO, "scrollTo", WhiskerValueKind.Map),
                    WhiskerCommandBinding(2, "scrollBy", WhiskerValueKind.Map),
                ),
            )
            check(WhiskerElementRegistry.bind(bindings, listOf(registration)))
            return bindings
        }

        private const val ELEMENT_TYPE = 1
        private const val SCROLL_TO = 1
        const val START = 1_000
        const val VELOCITY = 8_000
        const val RESTING_FRAMES = 12
        const val END_TOLERANCE = 2
    }
}
