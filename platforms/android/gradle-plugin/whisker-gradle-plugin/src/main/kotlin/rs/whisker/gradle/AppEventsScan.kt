package rs.whisker.gradle

import org.objectweb.asm.ClassReader
import org.objectweb.asm.ClassVisitor
import org.objectweb.asm.FieldVisitor
import org.objectweb.asm.Opcodes
import java.io.File
import java.util.zip.ZipFile

private const val APP_EVENTS = "rs/whisker/module/AppEvents"
private val CREATED_BY_RUST =
    setOf("rs/whisker/module/ModuleObject", "rs/whisker/module/ModuleView")

/** The Java names of every Kotlin `object` in [jars] that implements `AppEvents`, sorted. */
internal fun findAppEvents(jars: Iterable<File>): List<String> {
    val classes = HashMap<String, ScannedClass>()
    for (jar in jars) readClasses(jar) { classes[it.name] = it }

    fun parents(name: String): Sequence<String> =
        classes[name]?.parents.orEmpty().asSequence().flatMap { sequenceOf(it) + parents(it) }

    val found = classes.values.filter { it.isConcrete && APP_EVENTS in parents(it.name) }
    val objects = found.filter { scanned -> parents(scanned.name).none { it in CREATED_BY_RUST } }
    for (scanned in objects) {
        val name = scanned.javaName
        check(scanned.isObject) {
            "$name implements AppEvents, so it has to be an `object`, or extend the class that " +
                "Whisker generates for a `#[whisker::module]` or `#[whisker::view]`"
        }
        check(scanned.isVisible) { "$name implements AppEvents, so it cannot be private" }
    }
    return objects.map { it.javaName }.sorted()
}

private class ScannedClass(
    val name: String,
    val parents: List<String>,
    private val access: Int,
) {
    var isObject = false

    val isConcrete get() = access and (Opcodes.ACC_ABSTRACT or Opcodes.ACC_INTERFACE) == 0
    val isVisible get() = access and Opcodes.ACC_PUBLIC != 0
    val javaName get() = name.replace('/', '.').replace('$', '.')
}

private fun readClasses(jar: File, found: (ScannedClass) -> Unit) {
    ZipFile(jar).use { zip ->
        for (entry in zip.entries()) {
            if (!entry.name.endsWith(".class")) continue
            val bytes = zip.getInputStream(entry).use { it.readBytes() }
            found(readClass(bytes) ?: continue)
        }
    }
}

private fun readClass(bytes: ByteArray): ScannedClass? {
    var scanned: ScannedClass? = null
    val visitor = object : ClassVisitor(Opcodes.ASM9) {
        override fun visit(
            version: Int,
            access: Int,
            name: String,
            signature: String?,
            superName: String?,
            interfaces: Array<out String>?,
        ) {
            scanned = ScannedClass(name, listOfNotNull(superName) + interfaces.orEmpty(), access)
        }

        override fun visitField(
            access: Int,
            name: String,
            descriptor: String,
            signature: String?,
            value: Any?,
        ): FieldVisitor? {
            val isStatic = access and Opcodes.ACC_STATIC != 0
            if (isStatic && name == "INSTANCE" && descriptor == "L${scanned?.name};") {
                scanned?.isObject = true
            }
            return null
        }
    }
    ClassReader(bytes).accept(
        visitor,
        ClassReader.SKIP_CODE or ClassReader.SKIP_DEBUG or ClassReader.SKIP_FRAMES,
    )
    return scanned
}
