package rs.whisker.runtime

/** Installs the built-in elements once per test process: a second install throws. */
internal object BuiltInElementsFixture {
    private val installed by lazy { WhiskerModuleKernel.install(BuiltInElementModule()) }

    fun install() = installed
}
