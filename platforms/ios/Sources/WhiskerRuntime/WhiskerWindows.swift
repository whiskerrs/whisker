#if !canImport(UIKit) && canImport(AppKit)
import AppKit
import WhiskerCBridge
import WhiskerModule

/// The windows that Whisker opens itself. The generated `AppDelegate` passes it what AppKit asks.
@MainActor
public enum WhiskerWindows {
    /// For `applicationShouldTerminateAfterLastWindowClosed`. `false` for an app that opens its
    /// windows itself.
    public private(set) static var endsWithLastWindow = false

    static private(set) var windows: [NSWindow] = []
    private static let delegate = Delegate()

    /// For `applicationDidFinishLaunching`. Starts the app and shows its first window, unless it
    /// opens its windows itself.
    public static func start(title: String) {
        WhiskerRust.connect()
        endsWithLastWindow = whisker_app_start()
        guard endsWithLastWindow else { return }
        let window = open(title: title, size: nil)
        window.setFrameAutosaveName("WhiskerMainWindow")
        window.makeKeyAndOrderFront(nil)
    }

    /// For `applicationShouldHandleReopen`. Returns whether AppKit should bring a window to the
    /// front, because the app does nothing itself.
    public static func reopen() -> Bool { !whisker_app_reopen() }

    static func connect() {
        var host = WhiskerMobileAppHost(
            open_window: { options in
                guard let options = options?.pointee else { return false }
                return MainActor.assumeIsolated { WhiskerWindows.openFromRust(options) }
            },
            focus_window: { data in
                WhiskerWindows.later(data) { window in
                    guard let window else { return }
                    window.makeKeyAndOrderFront(nil)
                    NSApp.activate(ignoringOtherApps: true)
                }
            },
            close_window: { data in WhiskerWindows.later(data) { $0?.close() } },
            exit: { data in WhiskerWindows.later(data) { _ in NSApp.terminate(nil) } }
        )
        whisker_app_set_host(&host)
    }

    private static func openFromRust(_ options: WhiskerMobileWindowOptions) -> Bool {
        let size = options.width > 0 && options.height > 0
            ? NSSize(width: CGFloat(options.width), height: CGFloat(options.height)) : nil
        let window = open(title: hostString(options.title), size: size)
        // Rust builds the content after its current work.
        later {
            (window.contentView as? WhiskerView)?.drawNow()
            window.makeKeyAndOrderFront(nil)
        }
        return true
    }

    private static func open(title: String, size: NSSize?) -> NSWindow {
        let window = NSWindow(
            contentRect: NSRect(origin: .zero, size: size ?? NSSize(width: 1024, height: 768)),
            styleMask: [.titled, .closable, .miniaturizable, .resizable],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        window.title = title
        window.backgroundColor = NSColor(named: "WhiskerBackground") ?? .windowBackgroundColor
        window.contentView = WhiskerView(frame: window.contentLayoutRect)
        window.initialFirstResponder = window.contentView
        window.delegate = delegate
        if let last = windows.last {
            window.setFrameTopLeftPoint(last.cascadeTopLeft(from: .zero))
        } else {
            window.center()
        }
        windows.append(window)
        return window
    }

    /// In a new turn of the event loop, because what runs now can belong to the window. `data` is
    /// only valid until then.
    private nonisolated static func later(
        _ data: UnsafeMutableRawPointer?, _ body: @escaping @MainActor (NSWindow?) -> Void
    ) {
        let view = data.flatMap { ModuleWindow.from($0).view }
        later { body(view?.window) }
    }

    private nonisolated static func later(_ body: @escaping @MainActor () -> Void) {
        // The main queue stands still while one of its own blocks runs an event loop.
        CFRunLoopPerformBlock(CFRunLoopGetMain(), CFRunLoopMode.commonModes.rawValue) {
            MainActor.assumeIsolated(body)
        }
        CFRunLoopWakeUp(CFRunLoopGetMain())
    }

    private final class Delegate: NSObject, NSWindowDelegate {
        func windowWillClose(_ notification: Notification) {
            guard let window = notification.object as? NSWindow else { return }
            WhiskerWindows.windows.removeAll { $0 === window }
            // AppKit can keep a closed window for longer than the app should run in it.
            (window.contentView as? WhiskerView)?.unmount()
            window.contentView = nil
        }
    }
}
#endif
