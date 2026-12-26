package rs.whisker.module

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Assert.assertThrows
import org.junit.Test

class ModuleGlueTest {
    private class Counted : ModuleObject() {
        var closes = 0

        override fun close() {
            closes++
        }
    }

    private fun id(slot: Long, generation: Long) = (generation shl 32) or slot

    @Test
    fun aReusedSlotDoesNotAnswerToTheOldId() {
        val first = Counted()
        ModuleGlue.attach(id(40, 1), first)
        assertSame(first, ModuleGlue.get(id(40, 1)))
        ModuleGlue.close(id(40, 1))
        assertEquals(1, first.closes)
        assertThrows(IllegalStateException::class.java) { ModuleGlue.get(id(40, 1)) }

        val second = Counted()
        ModuleGlue.attach(id(40, 2), second)
        assertSame(second, ModuleGlue.get(id(40, 2)))
        assertThrows(IllegalStateException::class.java) { ModuleGlue.get(id(40, 1)) }
        ModuleGlue.close(id(40, 2))
        assertEquals(1, first.closes)
    }

    @Test
    fun valuesArePackedInTheLayoutRustReads() {
        val writer = ModuleWriter()
        writer.text("é")
        writer.bool(true)
        writer.optional(null as String?) { writer.text(it) }
        writer.optional("") { writer.text(it) }
        assertArrayEquals(
            byteArrayOf(2, 0, 0, 0, 0xC3.toByte(), 0xA9.toByte(), 1, 0, 1, 0, 0, 0, 0),
            writer.finish(),
        )
        val long = "x".repeat(1000)
        assertEquals(1004, ModuleWriter().apply { text(long) }.finish().size)
    }

    @Test
    fun errorsKeepTheirCase() {
        assertArrayEquals(byteArrayOf(0), ModuleGlue.describe(ModuleError.Unavailable()))
        assertArrayEquals(byteArrayOf(1), ModuleGlue.describe(ModuleError.Detached()))
        assertArrayEquals(
            byteArrayOf(2) + "é".toByteArray(),
            ModuleGlue.describe(ModuleError.Host("é")),
        )
        assertArrayEquals(
            byteArrayOf(2) + "java.io.IOException: full".toByteArray(),
            ModuleGlue.describe(java.io.IOException("full")),
        )
    }
}
