import Foundation
import QuartzCore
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

/// The space that layout has for the content of a View, in points.
public struct MeasureSpace {
    /// `nil` without a limit. `0` asks for the narrowest width the content can have.
    public let maxWidth: CGFloat?
    /// The pixels of one point.
    public let scaleFactor: CGFloat
}

/// What a View's class receives when Whisker places it.
public final class ViewContext {
    /// `nil` in tests.
    let frames: ViewFrames?

    init(frames: ViewFrames?) { self.frames = frames }

    /// Calls `callback` once before Whisker's own update of the next frame, with the time in
    /// seconds, unless the View has ended by then.
    public func requestFrame(_ callback: @escaping (CFTimeInterval) -> Void) {
        frames?.request(callback)
    }

    #if canImport(UIKit)
    /// The window of the frontmost Whisker view. `nil` when there is none.
    public var window: UIWindow? { ModuleGlue.context.window }

    /// The view controller on top of `window`, over which another one can be presented.
    public var viewController: UIViewController? { ModuleGlue.context.viewController }
    #else
    /// The window of the frontmost Whisker view. `nil` when there is none.
    public var window: NSWindow? { ModuleGlue.context.window }

    /// The content view controller of `window`. `nil` in a window that has none.
    public var viewController: NSViewController? { ModuleGlue.context.viewController }
    #endif
}

/// The frames that one View asked for.
final class ViewFrames: WhiskerFrameClient {
    // The View that owns the runtime also owns this.
    private weak var host: WhiskerFrameHost?
    private var waiting: [(CFTimeInterval) -> Void] = []
    // Keeps its memory between the frames.
    private var spare: [(CFTimeInterval) -> Void] = []
    private var ended = false

    init(host: WhiskerFrameHost) { self.host = host }

    func request(_ callback: @escaping (CFTimeInterval) -> Void) {
        if ended { return }
        waiting.append(callback)
        if waiting.count == 1 { host?.requestViewFrame(self) }
    }

    func end() {
        ended = true
        waiting = []
    }

    func runWhiskerFrame(_ timestamp: CFTimeInterval) {
        var due = spare
        spare = []
        swap(&due, &waiting)
        for callback in due where !ended { callback(timestamp) }
        due.removeAll(keepingCapacity: true)
        spare = due
    }
}

/// What Whisker keeps for each object a class of a module implements.
open class ModuleInstance: NSObject {
    /// Guards the values below, because handlers are called from any thread.
    let lock = NSLock()
    /// 0 until Rust knows the object.
    var id: Int64 = 0
    /// What the handlers were called with before that.
    var waiting: [(handler: UInt32, arguments: ModuleWriter)] = []
    /// Handlers do nothing from then on.
    var ended = false
    /// How many `async` methods run.
    var running = 0
    /// Set when the object has ended while its `async` methods still run.
    var closeWhenIdle: (() -> Void)?

    func connect(_ id: Int64) {
        lock.lock()
        defer { lock.unlock() }
        for (handler, arguments) in waiting { arguments.send(to: id, handler) }
        waiting = []
        self.id = id
    }
}

/// What the class of a View provides. The generated protocol adds its props and operations.
public protocol ModuleViewMethods: AnyObject {
    /// What appears on screen. Whisker sets its size and position.
    var view: WhiskerPlatformView { get }

    /// Runs after all props of one frame.
    func propsApplied()

    /// Releases what the object holds. Runs once, when the View has left the screen and its
    /// `async` operations, which that cancels, have finished.
    func close()
}

extension ModuleViewMethods {
    public func propsApplied() {}
    public func close() {}
}

/// The base of every class generated for a `#[whisker::view]`.
open class ModuleView: ModuleInstance {
    var run: ModuleGlue.RunMember?
    var frames: ViewFrames?
    var hasNewProps = false
}

/// The base of every class generated for a `#[whisker::module]`.
open class ModuleObject: ModuleInstance {
    /// Ends the object, from any thread. Handlers called before this still run, later ones do
    /// not. Its running `async` methods are cancelled, and `close` runs after them.
    public final func end() { ModuleGlue.notify(self, ModuleGlue.end) { _ in } }
}
