package rs.whisker.gradle

import rs.whisker.module.AppEvents
import rs.whisker.module.ModuleObject
import java.io.File
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream
import kotlin.reflect.KClass
import kotlin.test.Test
import kotlin.test.assertContains
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith

internal abstract class Shared : AppEvents

internal object Direct : AppEvents

internal object Inherited : Shared()

internal object Unrelated

internal class Outer {
    object Nested : AppEvents
}

internal abstract class CounterSpec : ModuleObject()

internal class Counter : CounterSpec(), AppEvents

internal class Ordinary : AppEvents

private object Hidden : AppEvents

class AppEventsScanTest {
    /** One jar for each class, as a base class can be in another module. */
    private fun scan(vararg classes: KClass<*>): List<String> = findAppEvents(
        classes.map { scanned ->
            val path = scanned.java.name.replace('.', '/') + ".class"
            val bytes = javaClass.classLoader.getResourceAsStream(path)!!.use { it.readBytes() }
            File.createTempFile("classes", ".jar").apply {
                deleteOnExit()
                ZipOutputStream(outputStream()).use {
                    it.putNextEntry(ZipEntry(path))
                    it.write(bytes)
                }
            }
        },
    )

    @Test
    fun findsObjectsThatImplementAppEvents() {
        assertEquals(
            listOf("Direct", "Inherited", "Outer.Nested").map { "rs.whisker.gradle.$it" },
            scan(
                Shared::class, Outer.Nested::class, Inherited::class, Direct::class,
                Unrelated::class, ModuleObject::class, AppEvents::class,
            ),
        )
    }

    @Test
    fun leavesOutTheClassesOfRust() {
        assertEquals(emptyList(), scan(CounterSpec::class, Counter::class))
    }

    @Test
    fun namesAClassThatNothingCouldCreateOrReach() {
        val ordinary = assertFailsWith<IllegalStateException> { scan(Ordinary::class) }
        assertContains(ordinary.message!!, "rs.whisker.gradle.Ordinary")
        val hidden = assertFailsWith<IllegalStateException> { scan(Hidden::class) }
        assertContains(hidden.message!!, "rs.whisker.gradle.Hidden")
    }
}
