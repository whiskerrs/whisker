package rs.whisker.runtime.scene

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class HostNodeOverlapTest {
    @Test
    fun `a leaf painting one layer fades per draw`() {
        assertFalse(drawsOverlap(boxPaintLayers = 0, childDraws = 0))
        assertFalse(drawsOverlap(boxPaintLayers = 1, childDraws = 0))
        assertFalse(drawsOverlap(boxPaintLayers = 0, childDraws = 1))
    }

    @Test
    fun `a leaf with a background and a border fades as one layer`() {
        // Per-draw alpha would show the fill through the partially transparent border.
        assertTrue(drawsOverlap(boxPaintLayers = 2, childDraws = 0))
    }

    @Test
    fun `content over a painted box fades as one layer`() {
        assertTrue(drawsOverlap(boxPaintLayers = 1, childDraws = 1))
        assertTrue(drawsOverlap(boxPaintLayers = 0, childDraws = 2))
    }
}
