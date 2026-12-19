package rs.whisker.elements.input

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class WhiskerInputDragTest {
    @Test
    fun fingerMovingUpScrollsTextThatHasMoreBelow() {
        assertTrue(textConsumesDrag(deltaX = 0f, deltaY = -30f, canScrollUp = false, canScrollDown = true))
    }

    @Test
    fun fingerMovingDownScrollsTextThatHasMoreAbove() {
        assertTrue(textConsumesDrag(deltaX = 0f, deltaY = 30f, canScrollUp = true, canScrollDown = false))
    }

    @Test
    fun dragPastTheTextEdgeGoesToTheAncestor() {
        assertFalse(textConsumesDrag(deltaX = 0f, deltaY = -30f, canScrollUp = true, canScrollDown = false))
        assertFalse(textConsumesDrag(deltaX = 0f, deltaY = 30f, canScrollUp = false, canScrollDown = true))
    }

    @Test
    fun mostlyHorizontalDragGoesToTheAncestor() {
        assertFalse(textConsumesDrag(deltaX = 40f, deltaY = -30f, canScrollUp = true, canScrollDown = true))
    }

    @Test
    fun touchInsideTheFieldIsNotMoved() {
        assertEquals(0f, offsetIntoBounds(position = 0f, size = 196), 0f)
        assertEquals(0f, offsetIntoBounds(position = 195f, size = 196), 0f)
    }

    @Test
    fun touchOnThePaddingMovesToTheNearestFieldEdge() {
        assertEquals(31f, offsetIntoBounds(position = -31f, size = 196), 0f)
        assertEquals(-20f, offsetIntoBounds(position = 215f, size = 196), 0f)
    }

    @Test
    fun unsizedFieldStillYieldsAnOffset() {
        assertEquals(-5f, offsetIntoBounds(position = 5f, size = 0), 0f)
    }
}
