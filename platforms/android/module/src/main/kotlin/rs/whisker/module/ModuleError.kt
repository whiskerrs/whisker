package rs.whisker.module

/** Why a call to a module gave no value. The same cases as `whisker::ModuleError` in Rust. */
public sealed class ModuleError(message: String) : Exception(message) {
    /** This platform has no implementation. */
    public class Unavailable : ModuleError("not available on this platform")

    /** The object no longer exists. */
    public class Detached : ModuleError("the object no longer exists")

    /** The Host threw an unexpected exception. */
    public class Host(override val message: String) : ModuleError(message)
}
