#if !canImport(UIKit) && canImport(AppKit)
import AppKit
import WhiskerHostConformanceStubs
@testable import WhiskerModule
@testable import WhiskerRuntime
import XCTest

@MainActor
final class WhiskerWindowsTests: XCTestCase {
    override func setUp() async throws {
        await MainActor.run {
            _ = NSApplication.shared
            whisker_stub_view = UnsafeMutableRawPointer(bitPattern: 1)
            WhiskerRust.connect()
        }
    }

    override func tearDown() async throws {
        await MainActor.run {
            WhiskerWindows.windows.forEach { $0.close() }
            whisker_stub_view = nil
        }
    }

    private func runEventLoop(until done: () -> Bool) {
        let deadline = Date(timeIntervalSinceNow: 2)
        while !done(), Date() < deadline {
            RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.01))
        }
        XCTAssertTrue(done())
    }

    private func data(_ window: NSWindow) -> UnsafeMutableRawPointer {
        hostData(window.contentView as! WhiskerView)
    }

    func testRustOpensAndClosesWindows() throws {
        let destroyed = whisker_stub_destroyed_views
        XCTAssertTrue(whisker_stub_open_window("Größe", 300, 200))
        XCTAssertTrue(whisker_stub_open_window("Second", 0, 0))
        let first = try XCTUnwrap(WhiskerWindows.windows.first)
        let second = try XCTUnwrap(WhiskerWindows.windows.last)
        XCTAssertEqual([first.title, second.title], ["Größe", "Second"])
        XCTAssertEqual(first.contentLayoutRect.size, NSSize(width: 300, height: 200))
        XCTAssertEqual(second.contentLayoutRect.size, NSSize(width: 1024, height: 768))
        XCTAssertNotEqual(first.frame.origin, second.frame.origin)
        XCTAssertFalse(first.isVisible, "Rust has not built its content yet")
        runEventLoop { first.isVisible && second.isVisible }

        autoreleasepool { whisker_stub_close_window(data(first)) }
        XCTAssertTrue(first.isVisible, "Rust can still be running below the caller")
        runEventLoop { whisker_stub_destroyed_views == destroyed + 1 }
        XCTAssertFalse(first.isVisible)
        XCTAssertEqual(WhiskerWindows.windows, [second])
    }

    func testTheKeyWindowIsTheFrontmostOne() throws {
        XCTAssertTrue(whisker_stub_open_window("a", 100, 100))
        XCTAssertTrue(whisker_stub_open_window("b", 100, 100))
        let windows = WhiskerWindows.windows
        let frontmost = ModuleContext()
        XCTAssertIdentical(frontmost.window, windows[1])
        NotificationCenter.default.post(name: NSWindow.didBecomeKeyNotification, object: windows[0])
        XCTAssertIdentical(frontmost.window, windows[0])
    }

    func testTheAppDecidesAboutItsFirstWindow() {
        whisker_stub_app_opens_window = false
        WhiskerWindows.start(title: "App")
        XCTAssertTrue(WhiskerWindows.windows.isEmpty)
        XCTAssertFalse(WhiskerWindows.endsWithLastWindow)
        whisker_stub_app_opens_window = true
        WhiskerWindows.start(title: "App")
        XCTAssertEqual(WhiskerWindows.windows.map(\.title), ["App"])
        XCTAssertTrue(WhiskerWindows.endsWithLastWindow)

        XCTAssertTrue(WhiskerWindows.reopen(), "AppKit brings a window to the front")
        whisker_stub_app_reopens = true
        defer { whisker_stub_app_reopens = false }
        XCTAssertFalse(WhiskerWindows.reopen())
    }
}
#endif
