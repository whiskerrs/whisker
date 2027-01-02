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
///
/// It belongs to the window that Rust created the object in, which is one `WhiskerView`. An object
/// in `runtime_local!` has no window, so its context follows the frontmost one.
public final class ModuleContext {
    private let own: ModuleWindow?

    /// Follows the frontmost window.
    public convenience init() { self.init(window: nil) }

    init(window: ModuleWindow?) { own = window }

    /// The `WhiskerView` of the window. `nil` while there is none on screen.
    public var whiskerView: WhiskerPlatformView? {
        guard let own else { return WhiskerInsetsDispatcher.current }
        return own.view.flatMap { $0.window == nil ? nil : $0 }
    }

    #if canImport(UIKit)
    /// The system's window that shows `whiskerView`. `nil` when there is none.
    public var window: UIWindow? { whiskerView?.window }

    /// The view controller on top of `window`, over which another one can be presented.
    public var viewController: UIViewController? { window?.topViewController }
    #else
    /// The system's window that shows `whiskerView`. `nil` when there is none.
    public var window: NSWindow? { whiskerView?.window }

    /// The content view controller of `window`. `nil` in a window that has none.
    public var viewController: NSViewController? { window?.contentViewController }
    #endif
}

#if canImport(UIKit)
extension UIWindow {
    fileprivate var topViewController: UIViewController? {
        var top = rootViewController
        while let next = top?.presentedViewController, !next.isBeingDismissed { top = next }
        return top
    }
}
#endif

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

    /// The `WhiskerView` that the View is placed in. `nil` in tests.
    public private(set) weak var whiskerView: WhiskerPlatformView?

    private let ownContainer: WhiskerPlatformView?

    init(
        frames: ViewFrames?,
        whiskerView: WhiskerPlatformView?,
        container: WhiskerPlatformView?
    ) {
        self.frames = frames
        self.whiskerView = whiskerView
        ownContainer = container
    }

    /// Shows the children of a `#[whisker::view(children)]`. The class adds it to its own view
    /// before `init` returns, where it fills its superview unless the class lays it out.
    public var container: WhiskerPlatformView {
        guard let ownContainer else {
            preconditionFailure("only a `#[whisker::view(children)]` has a `container`")
        }
        return ownContainer
    }

    /// Calls `callback` once before Whisker's own update of the next frame, with the time in
    /// seconds, unless the View has ended by then.
    public func requestFrame(_ callback: @escaping (CFTimeInterval) -> Void) {
        frames?.request(callback)
    }

    #if canImport(UIKit)
    /// The system's window that shows `whiskerView`. `nil` when there is none.
    public var window: UIWindow? { whiskerView?.window }

    /// The view controller on top of `window`, over which another one can be presented.
    public var viewController: UIViewController? { window?.topViewController }
    #else
    /// The system's window that shows `whiskerView`. `nil` when there is none.
    public var window: NSWindow? { whiskerView?.window }

    /// The content view controller of `window`. `nil` in a window that has none.
    public var viewController: NSViewController? { window?.contentViewController }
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
