import XCTest

@testable import WhiskerModule

/// Calls of handlers without `&self`, before and after Rust has started.
final class ModuleClassHandlersTests: XCTestCase {
    private static let lock = NSLock()
    private static var log: [String] = []
    private static var reply: (Int64, ModuleGlue.ClassCalls.Reply)?
    private static var isRustRunning = false

    private let handlers = ModuleClassHandlers("test:Inbox", check: 7)
    private var before: ModuleGlue.ClassCalls?

    private static func add(_ line: String) { lock.withLock { log.append(line) } }

    override func setUp() {
        before = RustStart.calls
        Self.log = []
        Self.reply = nil
        Self.isRustRunning = false
        ModuleGlue.connect(
            ModuleGlue.ClassCalls(
                start: { Self.add("start") },
                notify: { name, length, check, handler, data, count in
                    let name = String(
                        decoding: UnsafeBufferPointer(start: name, count: length), as: UTF8.self)
                    let bytes = Array(UnsafeBufferPointer(start: data, count: count))
                    Self.add("notify \(name) \(check) \(handler) \(bytes)")
                },
                ask: { _, _, _, handler, data, count, answered in
                    if Self.isRustRunning { return nil }
                    Self.add("ask \(handler)")
                    answered?.pointee = count
                    return data
                },
                request: { _, _, _, handler, _, _, call, reply in
                    Self.add("request \(handler)")
                    Self.reply = (call, reply)
                },
                cancel: { Self.add("cancel \($0 == Self.reply?.0)") }))
    }

    override func tearDown() { RustStart.calls = before }

    private func notify(_ value: Int32) { ModuleGlue.notify(handlers, 1) { $0.i32(value) } }

    private func wait(until condition: () -> Bool) {
        let limit = Date(timeIntervalSinceNow: 5)
        while !condition() && Date() < limit {
            RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.005))
        }
    }

    func testTheFirstCallStartsRustAndTheOrderStays() {
        let sent = expectation(description: "sent")
        DispatchQueue.global().async {
            for value: Int32 in 1...2 { self.notify(value) }
            sent.fulfill()
        }
        wait(for: [sent])
        wait { Self.log.count == 3 }
        notify(3)
        XCTAssertEqual(
            Self.log, ["start"] + (1...3).map { "notify test:Inbox 7 1 [\($0), 0, 0, 0]" })
    }

    func testACallThatWaitsStartsRustAtOnce() {
        notify(1)
        let answer: Int32 = ModuleGlue.ask(handlers, 2) { $0.i32(5) } read: { $0.i32() }
        XCTAssertEqual(answer, 5)
        XCTAssertEqual(Self.log, ["start", "notify test:Inbox 7 1 [1, 0, 0, 0]", "ask 2"])
    }

    private func request() -> Task<Int32, Error> {
        Task.detached { [handlers] in
            try await ModuleGlue.request(handlers, 3) { _ in } read: { $0.i32() }
        }
    }

    private func result(_ task: Task<Int32, Error>) -> Result<Int32, Error> {
        let done = expectation(description: "done")
        var result: Result<Int32, Error>!
        Task { @MainActor in
            result = await task.result
            done.fulfill()
        }
        wait(for: [done], timeout: 5)
        return result
    }

    func testAnAsyncHandlerAnswersOrIsGone() throws {
        var task = request()
        wait { Self.reply != nil }
        var (call, reply) = try XCTUnwrap(Self.reply)
        [UInt8]([9, 0, 0, 0]).withUnsafeBufferPointer { reply(call, $0.baseAddress, 4) }
        XCTAssertEqual(try result(task).get(), 9)
        Self.reply = nil
        task = request()
        wait { Self.reply != nil }
        (call, reply) = try XCTUnwrap(Self.reply)
        reply(call, nil, 0)
        reply(call, nil, 0)
        XCTAssertThrowsError(try result(task).get()) {
            XCTAssertEqual($0 as? ModuleError, .detached)
        }
    }

    func testACancelledTaskStopsRust() {
        let task = request()
        wait { Self.reply != nil }
        task.cancel()
        XCTAssertThrowsError(try result(task).get()) { XCTAssertTrue($0 is CancellationError) }
        wait { Self.log.count == 3 }
        XCTAssertEqual(Self.log, ["start", "request 3", "cancel true"])
    }

    func testATaskCancelledBeforeItsRequestStopsRust() {
        let task = Task.detached { [handlers] () -> Int32 in
            while !Task.isCancelled { await Task.yield() }
            return try await ModuleGlue.request(handlers, 3) { _ in } read: { $0.i32() }
        }
        task.cancel()
        XCTAssertThrowsError(try result(task).get()) { XCTAssertTrue($0 is CancellationError) }
        wait { Self.log.last == "cancel true" }
        XCTAssertEqual(Self.log.last, "cancel true")
    }
}
