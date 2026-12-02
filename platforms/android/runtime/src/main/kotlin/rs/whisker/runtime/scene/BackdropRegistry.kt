package rs.whisker.runtime.scene

/**
 * Tracks the nodes that paint a backdrop blur, which must re-record when an ancestor moves because
 * their recording bakes the ancestors in.
 */
internal class BackdropRegistry<N : Any, V : Any>(
    private val isAncestorOf: (ancestor: V, node: N) -> Boolean,
) {
    private val nodes = LinkedHashSet<N>()

    val isEmpty: Boolean
        get() = nodes.isEmpty()

    fun update(node: N, active: Boolean) {
        if (active) nodes.add(node) else nodes.remove(node)
    }

    /** Backdrop nodes below [target], whose recording bakes in its transform, alpha and scroll. */
    fun affectedBy(target: V): List<N> = nodes.filter { it !== target && isAncestorOf(target, it) }
}
