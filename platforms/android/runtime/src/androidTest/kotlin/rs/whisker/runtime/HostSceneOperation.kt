package rs.whisker.runtime

import rs.whisker.runtime.bridge.MobileAbi

/** One operation of a fixture, whose numbers `frameBytes` packs. */
internal data class HostSceneOperation(
    val tag: Int,
    val flags: Int,
    val node: Long,
    val parent: Long,
    val child: Long,
    val index: Int,
    val member: Int,
    val integer: Int,
    val scalar: Float,
    val wide: Long,
    val numbers: FloatArray?,
    val text: String?,
    val names: Array<String>?,
    val value: WhiskerValue?,
)

internal const val BACKGROUND_GEOMETRY_PACKED_SIZE = 15
internal const val BACKGROUND_SIZE_WIDTH = 4
internal const val BACKGROUND_SIZE_HEIGHT = 5
internal const val BOX_SHADOW_PACKED_SIZE = 10
internal const val CLIP_PATH_HEADER_SIZE = 4
internal const val PATH_COMMAND_PACKED_SIZE = 13
internal const val BACKGROUND_PACKED_LAYERS = 256
private const val BACKGROUND_GRADIENT_STOP_PACKED_SIZE = 7
private const val BACKGROUND_PACKED_LAYER_HEADER_SIZE = 3
private const val MAX_BACKGROUND_LAYERS = 256
private const val BACKGROUND_RESOURCE_ID_WORDS = 4
private const val RESOURCE_ID_WORD_BITS = 16
private const val RESOURCE_ID_WORD_MAX = 0xffff

internal fun projectedBackgroundLayerOperations(
    operation: HostSceneOperation,
): List<HostSceneOperation>? {
    if (operation.flags != BACKGROUND_PACKED_LAYERS) return listOf(operation)
    val packed = operation.numbers ?: return null
    val names = operation.names ?: return null
    if (packed.isEmpty()) return null
    val layerCount = packedCount(packed[0], MAX_BACKGROUND_LAYERS) ?: return null
    if (layerCount == 0) return null
    var cursor = 1
    var nameCursor = 0
    val result = ArrayList<HostSceneOperation>(layerCount)
    repeat(layerCount) {
        if (cursor + BACKGROUND_PACKED_LAYER_HEADER_SIZE > packed.size) return null
        val kind = packedCount(packed[cursor], MobileAbi.BACKGROUND_RESOURCE) ?: return null
        val scalar = packed[cursor + 1]
        val valueCount = packedCount(packed[cursor + 2], packed.size) ?: return null
        cursor += BACKGROUND_PACKED_LAYER_HEADER_SIZE
        if (valueCount > packed.size - cursor) return null
        val values = packed.copyOfRange(cursor, cursor + valueCount)
        cursor += valueCount
        val imagePrefix = when (kind) {
            MobileAbi.BACKGROUND_RADIAL -> 8
            MobileAbi.BACKGROUND_CONIC -> 4
            MobileAbi.BACKGROUND_RESOURCE -> BACKGROUND_RESOURCE_ID_WORDS
            else -> 0
        }
        val stopValues = valueCount - BACKGROUND_GEOMETRY_PACKED_SIZE - imagePrefix
        if (stopValues < 0 || stopValues % BACKGROUND_GRADIENT_STOP_PACKED_SIZE != 0) return null
        val nameCount = stopValues / BACKGROUND_GRADIENT_STOP_PACKED_SIZE
        if (nameCount > names.size - nameCursor) return null
        val layerNames = names.copyOfRange(nameCursor, nameCursor + nameCount)
        nameCursor += nameCount
        result += operation.copy(
            flags = kind,
            scalar = scalar,
            numbers = values,
            names = layerNames,
        )
    }
    return result.takeIf { cursor == packed.size && nameCursor == names.size }
}

private fun packedCount(value: Float, maximum: Int): Int? {
    if (!value.isFinite() || value < 0f || value > maximum.toFloat()) return null
    val integer = value.toInt()
    return integer.takeIf { it.toFloat() == value }
}

internal fun decodeResourceId(numbers: FloatArray, offset: Int): Long? {
    if (offset + BACKGROUND_RESOURCE_ID_WORDS > numbers.size) return null
    var resourceId = 0L
    repeat(BACKGROUND_RESOURCE_ID_WORDS) { wordIndex ->
        val word = packedCount(numbers[offset + wordIndex], RESOURCE_ID_WORD_MAX) ?: return null
        resourceId = resourceId or (word.toLong() shl (wordIndex * RESOURCE_ID_WORD_BITS))
    }
    return resourceId.takeIf { it != 0L }
}
