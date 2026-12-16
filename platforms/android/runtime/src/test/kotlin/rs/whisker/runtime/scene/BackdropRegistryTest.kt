package rs.whisker.runtime.scene

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class BackdropRegistryTest {
    private class Node(val parent: Node?)

    private fun registry() = BackdropRegistry<Node, Node> { ancestor, node ->
        generateSequence(node.parent) { it.parent }.any { it === ancestor }
    }

    private val root = Node(null)
    private val underScreen = Node(root)
    private val topScreen = Node(root)
    private val backdrop = Node(topScreen)
    private val backdropChild = Node(backdrop)

    @Test
    fun `a moving ancestor re-records the backdrop`() {
        val registry = registry()
        registry.update(backdrop, active = true)

        assertEquals(listOf(backdrop), registry.affectedBy(topScreen))
        assertEquals(listOf(backdrop), registry.affectedBy(root))
    }

    @Test
    fun `a repainting sibling is referenced live and does not re-record the backdrop`() {
        val registry = registry()
        registry.update(backdrop, active = true)

        assertTrue(registry.affectedBy(underScreen).isEmpty())
    }

    @Test
    fun `the backdrop itself and its subtree do not re-record it`() {
        val registry = registry()
        registry.update(backdrop, active = true)

        assertTrue(registry.affectedBy(backdrop).isEmpty())
        assertTrue(registry.affectedBy(backdropChild).isEmpty())
    }

    @Test
    fun `an inactive backdrop is forgotten`() {
        val registry = registry()
        registry.update(backdrop, active = true)
        registry.update(backdrop, active = false)

        assertTrue(registry.isEmpty)
        assertTrue(registry.affectedBy(underScreen).isEmpty())
    }
}
