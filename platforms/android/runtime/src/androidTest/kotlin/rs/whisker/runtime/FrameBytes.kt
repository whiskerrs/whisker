package rs.whisker.runtime

import java.io.ByteArrayOutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import rs.whisker.runtime.bridge.MobileAbi
import rs.whisker.runtime.measure.ValueBytes
import rs.whisker.runtime.scene.BACKGROUND_GEOMETRY_PACKED_SIZE
import rs.whisker.runtime.scene.BOX_SHADOW_PACKED_SIZE
import rs.whisker.runtime.scene.CLIP_PATH_HEADER_SIZE
import rs.whisker.runtime.scene.HostSceneOperation
import rs.whisker.runtime.scene.PATH_COMMAND_PACKED_SIZE
import rs.whisker.runtime.scene.decodeResourceId
import rs.whisker.runtime.scene.projectedBackgroundLayerOperations

/** Packs a snapshot of a fixture as `frame_bytes.rs` packs one of Rust. */
internal fun frameBytes(
    epoch: Int,
    target: Long,
    operations: List<HostSceneOperation>,
): ByteBuffer {
    val packed = Packer().apply { operations.forEach(::operation) }.out.toByteArray()
    val frame = Writer().apply {
        i32(MobileAbi.FRAME_SNAPSHOT)
        i32(epoch)
        i64(0)
        i64(target)
        i32(packed.size)
        write(packed)
    }.toByteArray()
    return ByteBuffer.allocateDirect(frame.size).order(ByteOrder.LITTLE_ENDIAN).put(frame).apply { flip() }
}

private class Packer {
    val out = Writer()

    private fun floats(values: FloatArray, range: IntRange) = range.forEach { out.f32(values[it]) }

    private fun color(named: Boolean, name: String, values: FloatArray, offset: Int) {
        out.bool(!named)
        if (named) return out.text(name)
        val (red, green, blue) = List(3) { values[offset + it].toInt().coerceIn(0, 255) }
        out.i32((red shl 16) or (green shl 8) or blue)
        out.f32(values[offset + 3])
    }

    /** The kind, or 0 for a name, comes before the channels. */
    private fun color(values: FloatArray, offset: Int, name: String) =
        color(values[offset] == 0f, name, values, offset + 1)

    fun operation(operation: HostSceneOperation) {
        val numbers = operation.numbers ?: FloatArray(0)
        val names = operation.names ?: emptyArray()
        val isChild = operation.tag in
            listOf(MobileAbi.OP_INSERT, MobileAbi.OP_MOVE, MobileAbi.OP_REMOVE)
        out.i32(operation.tag)
        out.i64(if (isChild) operation.child else operation.node)
        if (isChild) out.i64(operation.parent)
        when (operation.tag) {
            MobileAbi.OP_DELETE, MobileAbi.OP_REMOVE -> Unit
            MobileAbi.OP_INSERT, MobileAbi.OP_MOVE -> out.i32(operation.index)
            MobileAbi.OP_CREATE, MobileAbi.OP_CLEAR_PROPERTY -> out.i32(operation.member)
            MobileAbi.OP_LAYOUT -> floats(numbers, 0..7)
            MobileAbi.OP_TRANSFORM -> floats(numbers, 0..15)
            MobileAbi.OP_PAINT -> {
                color(numbers, 0, names[0])
                floats(numbers, 5..12)
                repeat(4) { color(numbers, 13 + it * 5, names[it + 1]) }
                (49..52).forEach { out.i32(numbers[it].toInt()) }
                floats(numbers, 33..48)
            }
            MobileAbi.OP_BACKGROUND_LAYERS -> {
                val layers =
                    if (numbers.isEmpty()) emptyList() else projectedBackgroundLayerOperations(operation)!!
                out.list(layers, ::layer)
            }
            MobileAbi.OP_BOX_SHADOWS ->
                out.list(numbers.indices.step(BOX_SHADOW_PACKED_SIZE).toList()) { offset ->
                    floats(numbers, offset..offset + 3)
                    color(numbers, offset + 5, names[offset / BOX_SHADOW_PACKED_SIZE])
                    out.bool(numbers[offset + 4] != 0f)
                }
            MobileAbi.OP_CLIP_PATH -> {
                out.bool(numbers.isNotEmpty())
                if (numbers.isNotEmpty()) clip(numbers)
            }
            MobileAbi.OP_BACKDROP_BLUR, MobileAbi.OP_OPACITY -> out.f32(operation.scalar)
            MobileAbi.OP_CLIP -> {
                out.bool(operation.flags and 1 != 0)
                out.bool(operation.flags and 2 != 0)
            }
            MobileAbi.OP_VISIBILITY -> out.bool(operation.integer != 0)
            MobileAbi.OP_IMAGE_RENDERING, MobileAbi.OP_Z_ORDER, MobileAbi.OP_HIT_TEST,
            MobileAbi.OP_CURSOR,
            -> out.i32(operation.integer)
            MobileAbi.OP_TEXT -> {
                out.text(operation.text!!)
                style(numbers, names)
                out.bool(numbers[27] != 0f)
                out.i32(numbers[28].toInt())
                out.bool(numbers[30] != 0f)
                out.i32(numbers[29].toInt())
                floats(numbers, 25..26)
                out.i64(operation.wide)
                out.optional(operation.value, ::value)
            }
            MobileAbi.OP_TEXT_STYLE -> style(numbers, names)
            MobileAbi.OP_ACCESSIBILITY -> accessibility(operation.value as WhiskerValue.Map)
            MobileAbi.OP_PROPERTY, MobileAbi.OP_COMMAND -> {
                out.i32(operation.member)
                value(operation.value!!)
            }
            else -> out.i64(operation.wide)
        }
    }

    private fun layer(layer: HostSceneOperation) {
        val numbers = layer.numbers!!
        val image = BACKGROUND_GEOMETRY_PACKED_SIZE
        out.i32(layer.flags)
        val stops = when (layer.flags) {
            MobileAbi.BACKGROUND_RESOURCE -> null.also { out.i64(decodeResourceId(numbers, image)!!) }
            MobileAbi.BACKGROUND_RADIAL -> (image + 8).also { floats(numbers, image until it) }
            MobileAbi.BACKGROUND_CONIC -> (image + 4).also {
                out.f32(layer.scalar)
                floats(numbers, image until it)
            }
            else -> image.also { out.f32(layer.scalar) }
        }
        if (stops != null) {
            out.list((stops until numbers.size step 7).toList()) { offset ->
                color(numbers, offset, layer.names!![(offset - stops) / 7])
                floats(numbers, offset + 5..offset + 6)
            }
        }
        floats(numbers, 0..3)
        val size = numbers[8].toInt()
        val hasWidth = size == MobileAbi.BACKGROUND_SIZE_EXPLICIT || size == MobileAbi.BACKGROUND_SIZE_WIDTH
        val hasHeight = size == MobileAbi.BACKGROUND_SIZE_EXPLICIT || size == MobileAbi.BACKGROUND_SIZE_HEIGHT
        out.i32(if (hasWidth || hasHeight) MobileAbi.BACKGROUND_SIZE_EXPLICIT else size)
        out.bool(hasWidth)
        if (hasWidth) floats(numbers, 4..5)
        out.bool(hasHeight)
        if (hasHeight) floats(numbers, 6..7)
        (9..12).forEach { out.i32(numbers[it].toInt()) }
    }

    private fun clip(numbers: FloatArray) {
        val shape = numbers[1].toInt()
        out.i32(numbers[0].toInt())
        out.i32(shape)
        if (shape != MobileAbi.CLIP_SHAPE_PATH) return floats(numbers, 2 until numbers.size)
        out.bool(numbers[2].toInt() == MobileAbi.FILL_RULE_EVEN_ODD)
        out.list(List(numbers[3].toInt()) { CLIP_PATH_HEADER_SIZE + it * PATH_COMMAND_PACKED_SIZE }) {
            val kind = numbers[it].toInt()
            out.i32(kind)
            val points = when (kind) {
                MobileAbi.PATH_MOVE_TO, MobileAbi.PATH_LINE_TO -> 4
                MobileAbi.PATH_QUADRATIC_TO -> 8
                MobileAbi.PATH_CUBIC_TO -> 12
                else -> 0
            }
            floats(numbers, it + 1..it + points)
        }
    }

    private fun style(numbers: FloatArray, names: Array<String>) {
        val families = numbers[33].toInt()
        val features = numbers[32].toInt()
        val settings = names.drop(3 + families)
        out.list(names.slice(3 until 3 + families)) { out.text(it) }
        out.f32(numbers[0])
        out.i32(numbers[1].toInt())
        out.i32(numbers[2].toInt())
        floats(numbers, 34..35)
        out.list(settings.take(features)) {
            out.write(it.take(4).toByteArray())
            out.i32(it.substring(5).toDouble().toLong().toInt())
        }
        out.list(settings.drop(features)) {
            out.write(it.take(4).toByteArray())
            out.f32(it.substring(5).toFloat())
        }
        out.bool(numbers[31] == 0f)
        out.i32(numbers[36].toInt())
        out.i32(numbers[24].toInt())
        color(numbers[7] == 0f, names[0], numbers, 3)
        out.i32(numbers[17].toInt())
        if (numbers[17] != 0f) {
            out.i32(numbers[18].toInt())
            color(numbers[23] == 0f, names[2], numbers, 19)
        }
        out.bool(numbers[8] != 0f)
        if (numbers[8] != 0f) {
            floats(numbers, 9..11)
            color(numbers[16] == 0f, names[1], numbers, 12)
        }
    }

    private fun accessibility(raw: WhiskerValue.Map) {
        val state = (raw.value["state"] as? WhiskerValue.Map)?.value.orEmpty()
        fun text(value: WhiskerValue?) = out.optional((value as? WhiskerValue.Str)?.value, out::text)
        fun flag(value: WhiskerValue?) = out.optional((value as? WhiskerValue.Bool)?.value, out::bool)
        listOf("label", "hint", "role", "identifier").forEach { text(raw.value[it]) }
        listOf("hidden", "modal").forEach { out.bool((raw.value[it] as? WhiskerValue.Bool)?.value ?: false) }
        flag(state["disabled"])
        flag(state["selected"])
        text(state["checked"])
        flag(state["expanded"])
    }

    private fun value(value: WhiskerValue) {
        val bytes = ValueBytes.encode(value)
        out.i32(bytes.size)
        out.write(bytes)
    }
}

private class Writer : ByteArrayOutputStream() {
    fun bool(value: Boolean) = write(if (value) 1 else 0)

    fun i32(value: Int) = (0..24 step 8).forEach { write(value ushr it) }

    fun i64(value: Long) {
        i32(value.toInt())
        i32((value ushr 32).toInt())
    }

    fun f32(value: Float) = i32(value.toRawBits())

    fun text(value: String) {
        val bytes = value.toByteArray()
        i32(bytes.size)
        write(bytes)
    }

    fun <T> list(items: List<T>, item: (T) -> Unit) {
        i32(items.size)
        items.forEach(item)
    }

    fun <T : Any> optional(value: T?, write: (T) -> Unit) {
        bool(value != null)
        value?.let(write)
    }
}
