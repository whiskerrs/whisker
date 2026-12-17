package rs.whisker.runtime.paint

import org.junit.Assert.assertEquals
import org.junit.Test

class BoxPaintLayersTest {
    @Test
    fun `a fill alone or a stroke alone is one draw`() {
        assertEquals(1, boxPaintLayerCount(true, false, true, 0))
        assertEquals(1, boxPaintLayerCount(false, true, true, 0))
    }

    @Test
    fun `a fill under a border overlaps`() {
        // One GradientDrawable fills and then strokes over the fill's edge.
        assertEquals(2, boxPaintLayerCount(true, true, true, 0))
    }

    @Test
    fun `a border drawn side by side counts as overlapping draws`() {
        assertEquals(2, boxPaintLayerCount(false, true, false, 0))
    }

    @Test
    fun `background layers stack over the fill`() {
        assertEquals(1, boxPaintLayerCount(false, false, false, 1))
        assertEquals(2, boxPaintLayerCount(false, false, false, 2))
        assertEquals(2, boxPaintLayerCount(true, false, false, 1))
        assertEquals(0, boxPaintLayerCount(false, false, true, 0))
    }
}
