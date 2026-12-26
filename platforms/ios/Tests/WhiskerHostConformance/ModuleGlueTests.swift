import WhiskerCBridge
import WhiskerModule
import XCTest

private struct Unexpected: Error {}

private final class Counted: ModuleObject {
    static var closes = 0
    func close() { Self.closes += 1 }
}

final class ModuleGlueTests: XCTestCase {
    private static var reserved: UnsafeMutableRawBufferPointer?
    private static var finished: [String] = []
    private var found = WhiskerMobileModuleClass()

    override func setUp() {
        Counted.closes = 0
        ModuleGlue.register("test:Counted", check: 7) { method, call in
            switch method {
            case 0: call.attach(Counted())
            case 1: call.end(Counted.self) { $0.close() }
            case 2: call.answer(call.object(Counted.self) === call.object(Counted.self) && call.bool(2))
            case 3: call.answer(call.text(1))
            case 4: call.answer(nil as String?)
            case 5: throw ModuleError.detached
            case 6: throw ModuleError.host(message: "é")
            case 7: throw Unexpected()
            case 9: call.start(Counted.self, 1) { _ in .bool(true) }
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
        })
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

    func testErrorsKeepTheirCase() {
        XCTAssertTrue(call(5, 0).answer.failed)
        XCTAssertEqual(call(5, 0).bytes, [1])
        XCTAssertEqual(call(6, 0).bytes, [2, 0xC3, 0xA9])
        XCTAssertEqual(call(7, 0).bytes, [2] + "Unexpected()".utf8)
    }
}
