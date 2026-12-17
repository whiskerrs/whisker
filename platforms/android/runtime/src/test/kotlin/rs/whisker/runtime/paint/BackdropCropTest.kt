package rs.whisker.runtime.paint

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class BackdropCropTest {
    @Test
    fun `records only the target grown by the blur reach`() {
        // reach = ceil(16 * 1.75 + 1.5) = 30
        val crop = backdropCropBounds(40f, 2000f, 1000f, 200f, 1080, 2520, 16f)
        assertArrayEquals(intArrayOf(10, 1970, 1070, 2230), crop)
    }

    @Test
    fun `keeps the crop inside the root so screen edges clamp as before`() {
        val crop = backdropCropBounds(0f, 2400f, 1080f, 200f, 1080, 2520, 16f)
        assertArrayEquals(intArrayOf(0, 2370, 1080, 2520), crop)
    }

    @Test
    fun `skips a target entirely outside the root`() {
        assertNull(backdropCropBounds(0f, 3000f, 1080f, 200f, 1080, 2520, 16f))
        // A bottom sheet parked off-screen at translateY(100%) touches the bottom edge;
        // expanding by the blur reach must not trigger a capture before it enters the viewport.
        assertNull(backdropCropBounds(0f, 2520f, 1080f, 200f, 1080, 2520, 16f))
    }
}

class BackdropRecordingScaleTest {
    @Test
    fun `wide blurs are recorded at reduced resolution`() {
        assertEquals(1f, backdropRecordingScale(6f), 0f)
        assertEquals(0.5f, backdropRecordingScale(10.5f), 0f)
        assertEquals(0.25f, backdropRecordingScale(36.75f), 0f)
    }

    @Test
    fun `the reduced blur keeps the full resolution sigma`() {
        for (radius in listOf(8f, 10.5f, 31f, 32f, 36.75f, 64f)) {
            val scale = backdropRecordingScale(radius)
            val reduced = scaledBackdropBlurRadius(radius, scale)
            val fullSigma = 0.57735f * radius + 0.5f
            val reducedSigmaInScreenPixels = (0.57735f * reduced + 0.5f) / scale
            assertEquals(fullSigma, reducedSigmaInScreenPixels, 1e-3f)
            // Keeps enough of a kernel at the reduced resolution to stay smooth.
            assertTrue(reduced >= 3.5f)
        }
        assertEquals(6f, scaledBackdropBlurRadius(6f, 1f), 0f)
    }

    @Test
    fun `a settled target reuses only an exact recording`() {
        val crop = intArrayOf(10, 20, 110, 220)
        assertTrue(reusesBackdropCrop(crop.copyOf(), crop, moving = false))
        assertFalse(reusesBackdropCrop(intArrayOf(0, 0, 1080, 2400), crop, moving = false))
        assertFalse(reusesBackdropCrop(null, crop, moving = true))
    }

    @Test
    fun `a moving target reuses any recording that still covers it`() {
        val full = intArrayOf(0, 0, 1080, 2400)
        assertTrue(reusesBackdropCrop(full, intArrayOf(10, 300, 1080, 2400), moving = true))
        assertFalse(reusesBackdropCrop(intArrayOf(0, 400, 1080, 2400), intArrayOf(0, 300, 1080, 2400), moving = true))
    }

    @Test
    fun `self-translating target records only the union of current and resting crops`() {
        val current = intArrayOf(0, 2200, 1080, 2520)
        val resting = intArrayOf(0, 1780, 1080, 2520)
        assertArrayEquals(
            intArrayOf(0, 1780, 1080, 2520),
            movingBackdropCropBounds(current, resting, 1080, 2520),
        )
        assertArrayEquals(
            intArrayOf(0, 0, 1080, 2520),
            movingBackdropCropBounds(current, null, 1080, 2520),
        )
    }
}

class BackdropRedrawFilterTest {
    private val headerCrop = intArrayOf(0, 0, 1080, 330)

    @Test
    fun `a view leaving the crop redraws it through its old bounds`() {
        val before = floatArrayOf(40f, 200f, 240f, 400f)
        val after = floatArrayOf(40f, 500f, 240f, 700f)
        // Only the new bounds would skip the frame where the view leaves the header.
        assertTrue(paintBoundsMissCrop(after, headerCrop))
        assertFalse(paintBoundsMissCrop(unionPaintBounds(before, after), headerCrop))
    }

    @Test
    fun `a view entering the crop redraws it through its new bounds`() {
        val before = floatArrayOf(40f, 500f, 240f, 700f)
        val after = floatArrayOf(40f, 200f, 240f, 400f)
        assertFalse(paintBoundsMissCrop(unionPaintBounds(before, after), headerCrop))
    }

    @Test
    fun `a view moving entirely outside the crop still skips it`() {
        val before = floatArrayOf(40f, 500f, 240f, 700f)
        val after = floatArrayOf(40f, 900f, 240f, 1100f)
        assertTrue(paintBoundsMissCrop(unionPaintBounds(before, after), headerCrop))
    }

    @Test
    fun `unbounded paint before or after always redraws`() {
        val bounds = floatArrayOf(40f, 900f, 240f, 1100f)
        assertNull(unionPaintBounds(null, bounds))
        assertNull(unionPaintBounds(bounds, null))
        assertFalse(paintBoundsMissCrop(null, headerCrop))
    }

    @Test
    fun `touching the crop edge does not reach it`() {
        assertTrue(paintBoundsMissCrop(floatArrayOf(0f, 330f, 100f, 400f), headerCrop))
        assertFalse(paintBoundsMissCrop(floatArrayOf(0f, 329f, 100f, 400f), headerCrop))
    }
}

class NestedBackdropBudgetTest {
    /** Visits of the top recording when each of [count] stacked backdrops draws all earlier ones. */
    private fun stackVisits(count: Int): List<Int> {
        val visits = ArrayList<Int>()
        repeat(count) {
            var spent = 0
            for (earlier in visits) {
                if (fitsNestedBackdropBudget(spent, earlier)) spent += earlier
            }
            visits += backdropRecordingVisits(spent)
        }
        return visits
    }

    @Test
    fun `four stacked backdrops each see every blur below`() {
        // 2, 2 + 2, 2 + 2 + 4, 2 + 2 + 4 + 8: every earlier output is drawn.
        assertEquals(listOf(2, 4, 8, 16), stackVisits(4))
    }

    @Test
    fun `deeper stacks stay bounded instead of doubling`() {
        val visits = stackVisits(12)
        assertTrue(visits.all { it <= backdropRecordingVisits(BACKDROP_NESTED_VISIT_BUDGET) })
        // Without the budget the twelfth recording alone would be visited 2^12 times.
        assertTrue(visits.sum() < 12 * backdropRecordingVisits(BACKDROP_NESTED_VISIT_BUDGET))
    }
}
