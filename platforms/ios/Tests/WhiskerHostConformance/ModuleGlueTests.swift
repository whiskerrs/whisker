import QuartzCore
import WhiskerCBridge
import WhiskerModule
import XCTest

private struct Unexpected: Error {}

private enum Full: ModuleFailure {
    case disk

    func whiskerWrite(to writer: inout ModuleWriter) {
        writer.i64(-2)
        writer.list([true]) { $0.bool($1) }
        writer.map(["é": 7]) { $0.i32($1) }
    }
}

private final class Counted: ModuleObject {
    static var closes = 0
    func close() { Self.closes += 1 }
}

private final class Frames: WhiskerFrameHost {
    var asked: [WhiskerFrameClient] = []
    func requestViewFrame(_ view: WhiskerFrameClient) { asked.append(view) }
    func run(_ time: CFTimeInterval) {
        let due = asked
        asked = []
        for view in due { view.runWhiskerFrame(time) }
    }
}

private final class Clip: ModuleView, ModuleViewMethods {
    static var calls: [String] = []
    static var context: ViewContext!
#if canImport(UIKit)
    let view = UIView()
#else
    let view = NSView()
#endif

    func moved() { ModuleGlue.notify(self, 1) { $0.i32(7) } }

    func frame() -> Bool? { ModuleGlue.ask(self, 2) { _ in } read: { $0.bool() } }

    func propsApplied() {
        Self.calls.append("applied")
        moved()
    }

    func close() {
        Self.calls.append("close \(String(describing: frame()))")
        moved()
    }
}

final class ModuleGlueTests: XCTestCase {
    private static var reserved: UnsafeMutableRawBufferPointer?
    private static var finished: [String] = []
    private static let lock = NSLock()
    private static var sent: [String] = []
    private static var created: Counted?
    private static var answer: [UInt8] = []
    private var found = WhiskerMobileModuleClass()

    override func setUp() {
        Counted.closes = 0
        ModuleGlue.register("test:Counted", check: 7) { method, call in
            switch method {
            case 0:
                let counted = Counted()
                Self.created = counted
                Self.send(counted, 1, 258)
                DispatchQueue.global().async { for line in 0..<1000 { Self.send(counted, 2, Int32(line)) } }
                call.attach(counted)
            case 1: call.end(Counted.self) { $0.close() }
            case 16:
                let counted = Counted()
                Self.send(counted, 1, 7)
                counted.end()
                call.attach(counted)
                DispatchQueue.global().sync { counted.end() }
            case 2: call.answer(call.object(Counted.self) === call.object(Counted.self) && call.bool(2))
            case 3: call.answer(call.text(1))
            case 4: call.answer(nil as String?)
            case 5: throw ModuleError.detached
            case 6: throw ModuleError.host(message: "é")
            case 7: throw Unexpected()
            case 9: call.start(Counted.self, 1) { _ in .bool(true) }
            case 17: throw Full.disk
            case 10:
                call.start(Counted.self, 1) { counted in
                    Self.finished.append("started")
                    while !Task.isCancelled { await Task.yield() }
                    Self.finished.append("closes \(Counted.closes)")
                    withExtendedLifetime(counted) {}
                    throw CancellationError()
                }
            case 11: call.start(Counted.self, 1) { _ in throw ModuleError.host(message: "é") }
            case 12: call.cancel()
            case 13: call.answer((call.number(1) as Float) * 2)
            case 14: call.answer(call.integer(1) as Int32)
            case 15:
                var writer = ModuleWriter()
                writer.i64(1 << 40)
                writer.f32(1)
                writer.f64(-2)
                call.answer(writer)
            case 18: call.answer(call.data(1))
            case 19:
                let given = call.data(1)
                call.start(Counted.self, 2) { _ in .bytes(given) }
            case 20:
                var writer = ModuleWriter()
                writer.data(call.packed(1) { $0.data() })
                call.answer(writer)
            default:
                var writer = ModuleWriter()
                writer.text("é")
                writer.bool(true)
                writer.optional(nil as String?) { $0.text($1) }
                writer.optional("") { $0.text($1) }
                call.answer(writer)
            }
        }
        Self.finished = []
        ModuleGlue.connect({ resolve in
            let find = { (name: String) in
                Array(name.utf8).withUnsafeBufferPointer {
                    resolve($0.baseAddress, $0.count, &self.found)
                }
            }
            XCTAssertFalse(find("test:Missing"))
            XCTAssertTrue(find("test:Counted"))
        }, finish: { call, failed, integer, kind, data, count in
            let bytes = UnsafeRawBufferPointer(start: data, count: count).dropFirst()
            Self.finished.append("\(call) \(failed) \(integer) \(kind) \(String(decoding: bytes, as: UTF8.self))")
        }, notify: { id, handler, data, count in
            let bytes = UnsafeRawBufferPointer(start: data, count: count)
            Self.lock.withLock {
                let line = bytes.isEmpty ? "" : "\(bytes.loadUnaligned(as: Int32.self))"
                Self.sent.append("\(id) \(handler) \(line)")
            }
        }, ask: { _, handler, data, count, answered in
            let given = UnsafeRawBufferPointer(start: data, count: count)
            let end = 4 + Int(given.loadUnaligned(as: Int32.self))
            let times = Int(given.loadUnaligned(fromByteOffset: end, as: Int32.self))
            let text = String(decoding: given[4..<end], as: UTF8.self)
            // Rust calls the Host, which asks again.
            if times == 3 { XCTAssertEqual(Self.repeated("é", 2), "éé") }
            if handler == 1 { return nil }
            let answer = Array(String(repeating: text, count: times).utf8)
            Self.answer = withUnsafeBytes(of: Int32(answer.count)) { Array($0) } + answer
            answered?.pointee = Self.answer.count
            return Self.answer.withUnsafeBufferPointer(\.baseAddress)
        }, askWithSurface: { id, handler, data, count, surface in
            let layer = Unmanaged<CAMetalLayer>.fromOpaque(surface!).takeUnretainedValue()
            let given = UnsafeRawBufferPointer(start: data, count: count)
            Self.finished.append("\(id) \(handler) \(given.loadUnaligned(as: Int32.self)) \(layer.name!)")
        })
        Self.lock.withLock { Self.sent = [] }
        Self.created = nil
        XCTAssertEqual(found.check, 7)
    }

    private func call(_ method: UInt32, _ id: Int64, text: String = "", number: Int64 = 0) -> (answer: WhiskerMobileModuleAnswer, bytes: [UInt8]?) {
        var answer = WhiskerMobileModuleAnswer()
        answer.reserve = { _, _, count in
            ModuleGlueTests.reserved = .allocate(byteCount: count, alignment: 1)
            return ModuleGlueTests.reserved!.baseAddress
        }
        Array(text.utf8CString).withUnsafeBufferPointer { utf8 in
            var arguments = [WhiskerMobileModuleArgument](repeating: .init(), count: 3)
            arguments[0].integer = id
            arguments[1].text = WhiskerStringRef(ptr: utf8.baseAddress, len: utf8.count - 1)
            arguments[1].integer = number
            arguments[2].integer = 1
            found.call(found.data, method, arguments, arguments.count, &answer)
        }
        defer {
            Self.reserved?.deallocate()
            Self.reserved = nil
        }
        return (answer, Self.reserved.map(Array.init))
    }

    /// Without what an object of an earlier test still sends from its thread.
    private func heard(_ id: Int64) -> [String] {
        Self.lock.withLock { Self.sent.filter { $0.hasPrefix("\(id) ") } }
    }

    private static func send(_ counted: Counted, _ handler: UInt32, _ line: Int32) {
        ModuleGlue.notify(counted, handler) { $0.i32(line) }
    }

    func testHandlersCalledBeforeRustKnowsTheObjectGoFirst() {
        let id = Int64(1) << 32 | 11
        _ = call(0, id)
        let deadline = Date() + 10
        while heard(id).count < 1001 && Date() < deadline { usleep(1000) }
        XCTAssertEqual(heard(id), ["\(id) 1 258"] + (0..<1000).map { "\(id) 2 \($0)" })
        _ = call(1, id)
    }

    func testEndIsSentAfterTheHandlersCalledBeforeIt() {
        let id = Int64(1) << 32 | 13
        _ = call(16, id)
        XCTAssertEqual(heard(id), ["\(id) 1 7"] + Array(repeating: "\(id) \(UInt32.max) ", count: 2))
        XCTAssertEqual(Counted.closes, 0, "Rust closes it")
        _ = call(1, id)
        XCTAssertEqual(Counted.closes, 1)
    }

    private static func repeated(_ text: String, _ times: Int32, handler: UInt32 = 0) -> String? {
        ModuleGlue.ask(created!, handler) {
            $0.text(text)
            $0.i32(times)
        } read: { $0.text() }
    }

    func testAnAnswerIsReadWhenTheCallReturns() {
        let id = Int64(1) << 32 | 14
        _ = call(0, id)
        XCTAssertEqual(Self.repeated("a", 3), "aaa")
        XCTAssertEqual(Self.repeated("é", 500), String(repeating: "é", count: 500))
        XCTAssertEqual(Self.repeated("a", 0), "")
        XCTAssertNil(Self.repeated("a", 1, handler: 1))
        _ = call(1, id)
    }

    func testASurfaceIsPassedBesideThePackedArguments() {
        let id = Int64(1) << 32 | 15
        _ = call(0, id)
        let layer = CAMetalLayer()
        layer.name = "surface"
        ModuleGlue.ask(Self.created!, 4, surface: layer) { $0.i32(7) }
        XCTAssertEqual(Self.finished, ["\(id) 4 7 surface"])
        _ = call(1, id)
    }

    func testNumbersUseTheLayoutRustReads() {
        let id = Int64(1) << 32 | 12
        _ = call(0, id)
        XCTAssertEqual(call(13, id, number: Int64(bitPattern: (-1.5).bitPattern)).answer.integer,
                       Int64(bitPattern: (-3.0).bitPattern))
        XCTAssertEqual(call(14, id, number: -7).answer.integer, -7)
        var expected = Data()
        withUnsafeBytes(of: Int64(1) << 40) { expected.append(contentsOf: $0) }
        withUnsafeBytes(of: Float(1)) { expected.append(contentsOf: $0) }
        withUnsafeBytes(of: -2.0) { expected.append(contentsOf: $0) }
        XCTAssertEqual(call(15, id).bytes, Array(expected))
        _ = call(1, id)
    }

    func testAnObjectIsClosedOnce() {
        let id = Int64(1) << 32 | 9
        XCTAssertFalse(call(0, id).answer.failed)
        XCTAssertEqual(call(2, id).answer.integer, 1)
        _ = call(1, id)
        XCTAssertEqual(Counted.closes, 1)
    }

    @MainActor private func waitUntil(_ count: Int) async {
        for _ in 0..<10_000 where Self.finished.count < count { await Task.yield() }
        XCTAssertEqual(Self.finished.count, count)
    }

    @MainActor func testAsyncMethodsStartAfterTheCallAndDelayClose() async {
        let id = Int64(1) << 32 | 10
        _ = call(0, id)
        _ = call(9, id, number: 1)
        _ = call(11, id, number: 2)
        XCTAssertEqual(Self.finished, [])
        await waitUntil(2)
        let none = WHISKER_MODULE_ANSWER_NONE, bytes = WHISKER_MODULE_ANSWER_BYTES
        XCTAssertEqual(Self.finished, ["1 false 1 \(none) ", "2 true 0 \(bytes) é"])

        _ = call(10, id, number: 3)
        await waitUntil(3)
        _ = call(10, id, number: 4)
        _ = call(12, id, number: 4)
        _ = call(1, id)
        XCTAssertEqual(Counted.closes, 0)
        _ = call(12, id, number: 3)
        await waitUntil(6)
        XCTAssertEqual(Self.finished.filter { $0 == "started" }.count, 1)
        XCTAssertTrue(Self.finished.contains("closes 0"))
        XCTAssertEqual(Counted.closes, 1)
        _ = call(12, id, number: 3)
    }

    func testAnswersUseTheLayoutRustReads() {
        XCTAssertEqual(call(3, 0, text: "a\0é").bytes, [97, 0, 0xC3, 0xA9])
        XCTAssertNil(call(4, 0).bytes)
        XCTAssertEqual(call(8, 0).bytes, [2, 0, 0, 0, 0xC3, 0xA9, 1, 0, 1, 0, 0, 0, 0])
    }

    func testBytesAreCopiedInTheLayoutRustReads() {
        XCTAssertEqual(call(18, 0, text: "a\0é").bytes, [97, 0, 0xC3, 0xA9])
        XCTAssertEqual(call(20, 0, text: "\u{2}\0\0\0é").bytes, [2, 0, 0, 0, 0xC3, 0xA9])
    }

    @MainActor func testAnAsyncMethodAnswersBytes() async {
        let id = Int64(1) << 32 | 16
        _ = call(0, id)
        _ = call(19, id, text: "-é")
        await waitUntil(1)
        XCTAssertEqual(Self.finished, ["1 false 0 \(WHISKER_MODULE_ANSWER_BYTES) é"])
        _ = call(1, id)
    }

    func testErrorsKeepTheirCase() {
        XCTAssertTrue(call(5, 0).answer.failed)
        XCTAssertEqual(call(5, 0).bytes, [1])
        XCTAssertEqual(call(6, 0).bytes, [2, 0xC3, 0xA9])
        XCTAssertEqual(call(7, 0).bytes, [2] + "Unexpected()".utf8)
    }

    func testADeclaredErrorIsPackedAfterItsDescriptionAndCheckValue() {
        let description: [UInt8] = [4, 0, 0, 0] + "disk".utf8
        let check: [UInt8] = [0xFE] + Array(repeating: 0xFF, count: 7)
        let list: [UInt8] = [1, 0, 0, 0, 1]
        let map: [UInt8] = [1, 0, 0, 0, 2, 0, 0, 0, 0xC3, 0xA9, 7, 0, 0, 0]
        XCTAssertEqual(call(17, 0).bytes, [3] + description + check + list + map)
    }

    func testAViewIsMeasuredWithTheLayoutRustPacks() {
        ModuleGlue.registerView("test:Label", check: 1) { _ in
            preconditionFailure("nothing places it")
        } run: { _, _, _ in
        } measure: { arguments, space in
            XCTAssertEqual(arguments.text(), "é")
            XCTAssertEqual(arguments.color(), WhiskerPlatformColor(
                red: 1, green: 1 / 255, blue: 2 / 255, alpha: 128 / 255))
            XCTAssertEqual(arguments.i32(), 700)
            XCTAssertEqual(arguments.optional { $0.number() as Double }, 1.5)
            return CGSize(width: space.maxWidth ?? -1, height: space.scaleFactor)
        }
        var found = WhiskerMobileModuleClass()
        ModuleGlue.connect({ resolve in
            Array("test:Label".utf8).withUnsafeBufferPointer {
                XCTAssertTrue(resolve($0.baseAddress, $0.count, &found))
            }
        }, finish: { _, _, _, _, _, _ in }, notify: { _, _, _, _ in }, ask: { _, _, _, _, _ in nil },
        askWithSurface: { _, _, _, _, _ in })
        func bytes<T>(_ value: T) -> Data { withUnsafeBytes(of: value) { Data($0) } }
        var payload = bytes(Int32(found.view)) + bytes(2.0) + bytes(UInt32(2)) + Data("é".utf8)
        payload += bytes(Int64(0x80ff_0102)) + bytes(Int32(700)) + [1] + bytes(1.5)
        func width(_ kind: WhiskerAvailableSpace, known: CGFloat? = nil) -> CGFloat? {
            let size = ModuleGlue.measure(WhiskerMeasureRequest(
                availableWidth: kind == .definite ? 30 : nil,
                availableHeight: nil,
                availableWidthKind: kind,
                availableHeightKind: .maxContent,
                knownWidth: known,
                knownHeight: nil,
                payloadVersion: 1,
                payload: .bytes(payload)
            ))
            XCTAssertEqual(size?.height, 2)
            return size?.width
        }
        XCTAssertEqual(width(.definite), 30)
        XCTAssertEqual(width(.minContent), 0)
        XCTAssertEqual(width(.maxContent), -1)
        XCTAssertEqual(width(.definite, known: 7), 7)
    }

    @MainActor func testViewsReceiveEveryPropBeforeTheOperations() async {
        Clip.calls = []
        ModuleGlue.registerView("test:Clip", check: 1) { context in
            Clip.context = context
            let clip = Clip()
            clip.moved()
            return clip
        } run: { view, member, arguments in
            switch member {
            case 1: Clip.calls.append("src \(arguments.text())")
            case 3: Clip.calls.append("seek \(arguments.number() as Double)")
            case 4:
                let sizes = arguments.packed { $0.list { $0.optional { $0.f32() } } }
                let marks = arguments.packed {
                    $0.map { ($0.i32(), $0.integer() as Int64, $0.bool()) }
                }
                Clip.calls.append("\(sizes.map { $0 ?? -1 }) \(marks)")
            case 6:
                let (first, second) = (arguments.bytes(), arguments.bytes())
                Clip.calls.append("bytes \(Array(first)) \(second.count) \(first[0]) \(arguments.text())")
            default:
                ModuleGlue.start(view, arguments.integer()) { _ in
                    Clip.calls.append("started")
                    while !Task.isCancelled { await Task.yield() }
                    await Task.yield()
                    Clip.calls.append("stopped")
                    return .done
                }
            }
        }
        var found = WhiskerMobileModuleClass()
        ModuleGlue.connect({ resolve in
            Array("test:Clip".utf8).withUnsafeBufferPointer {
                XCTAssertTrue(resolve($0.baseAddress, $0.count, &found))
            }
        }, finish: { call, failed, _, _, data, count in
            let bytes = UnsafeRawBufferPointer(start: data, count: count)
            Self.finished.append("\(call) \(failed) \(Array(bytes))")
        }, notify: { id, handler, data, count in
            let bytes = UnsafeRawBufferPointer(start: data, count: count)
            let line = "\(id) \(handler) \(bytes.loadUnaligned(as: Int32.self))"
            Self.lock.withLock { Self.sent.append(line) }
        }, ask: { _, _, _, _, _ in
            XCTFail("a closed View asks nothing")
            return nil
        }, askWithSurface: { _, _, _, _, _ in })

        let frames = Frames()
        var placed: [UInt64: ModuleView & ModuleViewMethods] = [:]
        var frame = Data()
        func bytes<T>(_ value: T) -> Data { withUnsafeBytes(of: value) { Data($0) } }
        func record(_ node: UInt64, _ member: UInt32, _ value: Data) {
            frame += bytes(node) + bytes(member) + bytes(UInt32(value.count)) + value
        }
        func apply() {
            frame.withUnsafeBytes { frame in
                ModuleGlue.applyViews(
                    frame, frames: frames, find: { placed[$0] }, place: { placed[$0] = $1 })
            }
            frame = Data()
        }

        let id = Int64(1) << 32 | 60
        // Another test's thread can still be sending.
        let operation: UInt32 = 1 << 31
        let text = bytes(UInt32(2)) + Data("é".utf8)
        record(9, 0, bytes(id) + bytes(Int64(found.view)))
        record(9, 1, text)
        record(9, 3 | operation, bytes(1.5))
        // Its element is gone.
        record(10, 1, text)
        apply()
        XCTAssertEqual(Clip.calls, ["src é", "applied", "seek 1.5"])
        let sizes = bytes(UInt32(2)) + [1] + bytes(Float(0.5)) + [0]
        let marks = bytes(UInt32(1)) + text + bytes(Int32(-3)) + bytes(Int64(-1)) + [1]
        let pixels = bytes(UInt32(2)) + [255, 7] + bytes(UInt32(0)) + text
        record(9, 6 | operation, pixels)
        apply()
        XCTAssertEqual(Clip.calls.last, "bytes [255, 7] 0 255 é")
        let packed = [sizes, marks].map { bytes(UInt32($0.count)) + $0 }
        record(9, 4 | operation, packed[0] + packed[1])
        record(9, 3 | operation, bytes(2.0))
        apply()
        XCTAssertEqual(Clip.calls.suffix(2), ["[0.5, -1.0] [\"é\": (-3, -1, true)]", "seek 2.0"])
        XCTAssertEqual(heard(id), ["\(id) 1 7", "\(id) 1 7"])

        func waitFor(_ count: Int, _ call: String) async {
            for _ in 0..<10_000 where Clip.calls.filter({ $0 == call }).count < count { await Task.yield() }
            XCTAssertEqual(Clip.calls.filter { $0 == call }.count, count)
        }
        var shown: [String] = []
        Clip.context.requestFrame { time in
            shown.append("first \(time)")
            Clip.context.requestFrame { shown.append("again \($0)") }
        }
        Clip.context.requestFrame { shown.append("second \($0)") }
        XCTAssertEqual(frames.asked.count, 1)
        for time in [1.5, 2, 3] { frames.run(time) }
        XCTAssertEqual(shown, ["first 1.5", "second 1.5", "again 2.0"])
        Clip.context.requestFrame { _ in shown.append("after the end") }

        for call in Int64(1)...3 { record(9, 5 | operation, bytes(call)) }
        record(9, 2 | operation, bytes(Int64(2)))
        apply()
        XCTAssertNotEqual(Clip.calls.last, "started")
        await waitFor(2, "started")
        record(9, 2 | operation, bytes(Int64(1)))
        apply()
        await waitFor(1, "stopped")

        Self.finished = []
        ModuleGlue.closeView(placed[9]!)
        Clip.context.requestFrame { _ in shown.append("after the end") }
        frames.run(4)
        XCTAssertEqual(shown.count, 3)
        XCTAssertEqual(Self.finished, ["3 true [1]"])
        XCTAssertFalse(Clip.calls.contains("close nil"))
        await waitFor(1, "close nil")
        XCTAssertEqual(Clip.calls.suffix(2), ["stopped", "close nil"])
        XCTAssertEqual(heard(id).count, 2, "a closed View is not heard")
    }
}
