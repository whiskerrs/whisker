package rs.whisker.modules.router

import rs.whisker.module.ModuleContext
import rs.whisker.module.ModuleError

/** Only browsers have a history. */
@Suppress("UNUSED_PARAMETER")
class BrowserHistory(context: ModuleContext) : BrowserHistorySpec() {
    init {
        throw ModuleError.Unavailable()
    }

    override fun basePath(): String = throw ModuleError.Unavailable()

    override fun current(): HistoryEntry = throw ModuleError.Unavailable()

    override fun push(path: String, state: String) = Unit

    override fun replace(path: String, state: String) = Unit

    override fun back() = Unit

    override fun close() = Unit
}
