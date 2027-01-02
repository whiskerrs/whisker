#if canImport(UIKit)
import UIKit
#else
import AppKit
#endif

/// Tells modules the safe area of their window.
public enum WhiskerInsetsDispatcher {
    /// What `removeListener` takes.
    public final class Registration {
        fileprivate let context: ModuleContext
        fileprivate let callback: (WhiskerPlatformEdgeInsets) -> Void

        fileprivate init(
            _ context: ModuleContext, _ callback: @escaping (WhiskerPlatformEdgeInsets) -> Void
        ) {
            self.context = context
            self.callback = callback
        }
    }

    private struct AttachedView {
        weak var view: WhiskerPlatformView?
    }

    private static let lock = NSLock()
    private static var views: [AttachedView] = []
    private static var listeners: [Registration] = []

    /// The `WhiskerView` that was attached to a window last. On macOS that of the key window, or of
    /// the last one that was.
    static var current: WhiskerPlatformView? {
        lock.lock()
        defer { lock.unlock() }
        return views.last { $0.view != nil }?.view
    }

    /// Used by the runtime. Not an API for module authors.
    public static func attach(_ view: WhiskerPlatformView) {
        lock.lock()
        views.removeAll { $0.view == nil || $0.view === view }
        views.append(AttachedView(view: view))
        lock.unlock()
        update(view)
    }

    /// Used by the runtime. Not an API for module authors.
    public static func detach(_ view: WhiskerPlatformView) {
        lock.lock()
        views.removeAll { $0.view == nil || $0.view === view }
        lock.unlock()
        if let current { update(current) }
    }

    /// Used by the runtime. Not an API for module authors.
    public static func update(_ view: WhiskerPlatformView) {
        lock.lock()
        let listeners = listeners
        lock.unlock()
        for listener in listeners where listener.context.whiskerView === view {
            listener.callback(view.safeAreaInsets)
        }
    }

    /// Calls `callback` with the safe area of the window of `context`, now if it has one and after
    /// each change. When `context` belongs to no window, it follows the frontmost one.
    @discardableResult
    public static func addListener(
        _ context: ModuleContext, _ callback: @escaping (WhiskerPlatformEdgeInsets) -> Void
    ) -> Registration {
        let registration = Registration(context, callback)
        lock.lock()
        listeners.append(registration)
        lock.unlock()
        if let view = context.whiskerView { callback(view.safeAreaInsets) }
        return registration
    }

    public static func removeListener(_ registration: Registration) {
        lock.lock()
        listeners.removeAll { $0 === registration }
        lock.unlock()
    }
}
