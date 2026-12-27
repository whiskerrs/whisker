import Foundation
#if canImport(UIKit)
import UIKit
#else
import AppKit
#endif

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

    #if canImport(UIKit)
    /// The window of the frontmost Whisker view. `nil` when there is none.
    public var window: UIWindow? { WhiskerInsetsDispatcher.current?.window }

    /// The view controller on top of `window`, over which another one can be presented.
    public var viewController: UIViewController? {
        var top = window?.rootViewController
        while let next = top?.presentedViewController, !next.isBeingDismissed { top = next }
        return top
    }
    #else
    /// The window of the frontmost Whisker view. `nil` when there is none.
    public var window: NSWindow? { WhiskerInsetsDispatcher.current?.window }

    /// The content view controller of `window`. `nil` in a window that has none.
    public var viewController: NSViewController? { window?.contentViewController }
    #endif
}

/// The base of every class generated for a `#[whisker::module]`.
open class ModuleObject: NSObject {
    var running = 0
    /// Set when the object has ended while its `async` methods still run.
    var close: (() -> Void)?

    /// Guards the two values below, because handlers are called from any thread.
    let lock = NSLock()
    /// 0 until Rust knows the object.
    var id: Int64 = 0
    /// What the handlers were called with before that.
    var waiting: [(handler: UInt32, arguments: ModuleWriter)] = []

    /// Ends the object, from any thread. Handlers called before this still run, later ones do
    /// not. Its running `async` methods are cancelled, and `close` runs after them.
    public final func end() { ModuleGlue.notify(self, ModuleGlue.end) { _ in } }
}
