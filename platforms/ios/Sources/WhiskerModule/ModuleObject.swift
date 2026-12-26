import Foundation

/// Why a call to a module gave no value. The same cases as `whisker::ModuleError` in Rust.
public enum ModuleError: Error, Equatable {
    /// This platform has no implementation.
    case unavailable
    /// The object no longer exists.
    case detached
    /// The Host threw an unexpected error.
    case host(message: String)
}

/// What a module's class receives when Rust creates it.
public final class ModuleContext {
    public init() {}
}

/// The base of every class generated for a `#[whisker::module]`.
open class ModuleObject: NSObject {}
