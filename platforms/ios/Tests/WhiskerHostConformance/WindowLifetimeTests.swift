#if canImport(UIKit)
import UIKit
#else
import AppKit
#endif
import WhiskerHostConformanceStubs
@testable import WhiskerModule
@testable import WhiskerRuntime
import XCTest

/// What the callbacks of the C ABI receive for `view`.
func hostData(_ view: WhiskerView) -> UnsafeMutableRawPointer {
    Unmanaged.passRetained(ModuleWindow(view)).toOpaque()
}

@MainActor
final class WindowLifetimeTests: XCTestCase {
    func testDroppingAViewClosesItsWindow() {
        whisker_stub_view = UnsafeMutableRawPointer(bitPattern: 1)
        defer { whisker_stub_view = nil }
        let closed = whisker_stub_destroyed_views
        let frame = CGRect(x: 0, y: 0, width: 40, height: 40)
        #if canImport(UIKit)
        let parent = UIWindow(frame: frame)
        #else
        let window = NSWindow(contentRect: frame, styleMask: [.borderless], backing: .buffered, defer: true)
        let parent = window.contentView!
        #endif
        weak var dropped: WhiskerView?
        autoreleasepool {
            let view = WhiskerView(frame: frame)
            parent.addSubview(view)
            view.layoutIfNeeded()
            dropped = view
            view.removeFromSuperview()
        }
        let deadline = Date(timeIntervalSinceNow: 2)
        while dropped != nil, Date() < deadline {
            RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.01))
        }
        XCTAssertNil(dropped)
        XCTAssertEqual(whisker_stub_destroyed_views, closed + 1)
    }

    func testAContextBelongsToItsWindow() {
        let views = (0..<2).map { _ in WhiskerPlatformView(frame: .zero) }
        let parents = views.map { view -> AnyObject in
            let frame = CGRect(x: 0, y: 0, width: 40, height: 40)
            #if canImport(UIKit)
            let window = UIWindow(frame: frame)
            window.addSubview(view)
            #else
            let window = NSWindow(contentRect: frame, styleMask: [.borderless], backing: .buffered, defer: true)
            window.contentView!.addSubview(view)
            #endif
            WhiskerInsetsDispatcher.attach(view)
            return window
        }
        let own = ModuleContext(window: ModuleWindow(views[0]))
        let frontmost = ModuleContext()
        XCTAssertIdentical(own.window, parents[0])
        XCTAssertIdentical(frontmost.window, parents[1])

        var told: [String] = []
        let registrations = [
            WhiskerInsetsDispatcher.addListener(own) { _ in told.append("own") },
            WhiskerInsetsDispatcher.addListener(frontmost) { _ in told.append("frontmost") },
        ]
        XCTAssertEqual(told, ["own", "frontmost"])
        told = []
        WhiskerInsetsDispatcher.update(views[0])
        XCTAssertEqual(told, ["own"])
        told = []
        views[1].removeFromSuperview()
        WhiskerInsetsDispatcher.detach(views[1])
        XCTAssertEqual(told, ["own", "frontmost"])
        XCTAssertIdentical(frontmost.whiskerView, views[0])

        registrations.forEach(WhiskerInsetsDispatcher.removeListener)
        views[0].removeFromSuperview()
        WhiskerInsetsDispatcher.detach(views[0])
        XCTAssertNil(own.whiskerView)
        XCTAssertNotIdentical(frontmost.whiskerView, views[0])
        XCTAssertEqual(told, ["own", "frontmost"])
    }
}
