#if canImport(UIKit)
import UIKit
#else
import AppKit
#endif
import WhiskerHostConformanceStubs
@testable import WhiskerRuntime
import XCTest

/// What the callbacks of the C ABI receive for `view`.
func hostData(_ view: WhiskerView) -> UnsafeMutableRawPointer {
    Unmanaged.passRetained(HostToken(view)).toOpaque()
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
}
