package rs.whisker.modules.paths

import java.io.File
import rs.whisker.module.ModuleContext

class Paths(context: ModuleContext) : PathsSpec() {
    private val app = context.applicationContext

    // Android has no separate support and temporary directories.
    override fun directories() = Directories(
        cache = app.cacheDir.absolutePath,
        document = app.filesDir.absolutePath,
        support = File(app.filesDir, "support").absolutePath,
        temp = File(app.cacheDir, "tmp").absolutePath,
    )

    /** Android configures this in the manifest, not per file. */
    override fun setExcludedFromBackup(path: String, excluded: Boolean) {}

    override fun close() {}
}
