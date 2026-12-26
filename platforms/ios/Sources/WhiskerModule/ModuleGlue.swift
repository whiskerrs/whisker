import Foundation
import WhiskerModuleGuard

/// Used by generated code and by the runtime. Not an API for module authors.
public enum ModuleGlue {
    /// Runs one method by number. An error reaches Rust as `ModuleError`.
    public typealias Call = (UInt32, ModuleCall) throws -> Void

    fileprivate final class Class {
        let check: UInt64
        let call: Call

        init(check: UInt64, call: @escaping Call) {
            self.check = check
            self.call = call
        }
    }

    fileprivate static var classes: [String: Class] = [:]

    // Slots of the ids Rust hands out, which carry a generation in the upper half.
    fileprivate static var objects: [(id: Int64, object: ModuleObject?)] = []

    public static let context = ModuleContext()

    public static func register(_ name: String, check: UInt64, call: @escaping Call) {
        classes[name] = Class(check: check, call: call)
    }

    /// Lets Rust find the registered classes. Runs before the first runtime is created.
    public static func connect(_ install: (WhiskerMobileResolveModuleCallback) -> Void) {
        whisker_module_guard_set_body { data, method, arguments, _, answer in
            let glue = Unmanaged<Class>.fromOpaque(data!).takeUnretainedValue()
            let call = ModuleCall(
                arguments: arguments!.assumingMemoryBound(to: WhiskerMobileModuleArgument.self),
                answer: answer!.assumingMemoryBound(to: WhiskerMobileModuleAnswer.self)
            )
            do { try glue.call(method, call) } catch { call.fail(error) }
        }
        install { name, length, into in
            let name = String(decoding: UnsafeBufferPointer(start: name, count: length), as: UTF8.self)
            guard let found = ModuleGlue.classes[name], let into else { return false }
            // `classes` keeps the object for the life of the process.
            into.pointee.data = Unmanaged.passUnretained(found).toOpaque()
            into.pointee.check = found.check
            into.pointee.call = { data, method, arguments, count, answer in
                whisker_module_guard(data, method, arguments, count, answer)
            }
            return true
        }
    }
}

/// The arguments and the answer of one call from Rust. Argument 0 is the object.
public struct ModuleCall {
    fileprivate let arguments: UnsafePointer<WhiskerMobileModuleArgument>
    fileprivate let answer: UnsafeMutablePointer<WhiskerMobileModuleAnswer>

    private var id: Int64 { arguments[0].integer }
    private var slot: Int { Int(UInt32(truncatingIfNeeded: id)) }

    public func bool(_ index: Int) -> Bool { arguments[index].integer != 0 }

    /// An enum by the position of its case.
    public func position<T: RawRepresentable>(_ index: Int) -> T where T.RawValue == UInt32 {
        T(rawValue: UInt32(arguments[index].integer))!
    }

    public func text(_ index: Int) -> String {
        let text = arguments[index].text
        guard let start = text.ptr else { return "" }
        return start.withMemoryRebound(to: UInt8.self, capacity: text.len) {
            String(decoding: UnsafeBufferPointer(start: $0, count: text.len), as: UTF8.self)
        }
    }

    public func attach(_ created: ModuleObject) {
        while ModuleGlue.objects.count <= slot { ModuleGlue.objects.append((0, nil)) }
        ModuleGlue.objects[slot] = (id, created)
    }

    public func object<T: ModuleObject>(_: T.Type) -> T {
        let entry = ModuleGlue.objects[slot]
        precondition(entry.id == id, "no module object has the id \(id)")
        return unsafeDowncast(entry.object!, to: T.self)
    }

    public func detach<T: ModuleObject>(_ type: T.Type) -> T {
        let ended = object(type)
        ModuleGlue.objects[slot] = (0, nil)
        return ended
    }

    public func answer(_ value: Bool) { answer.pointee.integer = value ? 1 : 0 }

    public func answer(_ value: String?) {
        guard var value else { return }
        value.withUTF8 { fill(WHISKER_MODULE_ANSWER_UTF8, UnsafeRawBufferPointer($0)) }
    }

    public func answer(_ writer: ModuleWriter) {
        writer.bytes.withUnsafeBytes { fill(WHISKER_MODULE_ANSWER_BYTES, $0) }
    }

    /// One byte for the case of `ModuleError`, then the message.
    fileprivate func fail(_ error: Error) {
        var bytes: [UInt8]
        switch error as? ModuleError {
        case .unavailable: bytes = [0]
        case .detached: bytes = [1]
        case .host(let message): bytes = [2] + message.utf8
        case nil: bytes = [2] + String(describing: error).utf8
        }
        answer.pointee.failed = true
        bytes.withUnsafeBytes { fill(WHISKER_MODULE_ANSWER_BYTES, $0) }
    }

    private func fill(_ kind: Int32, _ bytes: UnsafeRawBufferPointer) {
        let into = answer.pointee.reserve(answer.pointee.data, UInt32(kind), bytes.count)
        if let start = bytes.baseAddress, bytes.count > 0 {
            into?.copyMemory(from: start, byteCount: bytes.count)
        }
    }
}

/// Packs a `#[whisker::data]` value. Used by generated code.
public struct ModuleWriter {
    fileprivate var bytes: [UInt8] = []

    public init() {}

    public mutating func bool(_ value: Bool) { bytes.append(value ? 1 : 0) }

    public mutating func position(_ value: UInt32) {
        withUnsafeBytes(of: value.littleEndian) { bytes.append(contentsOf: $0) }
    }

    public mutating func text(_ value: String) {
        let utf8 = value.utf8
        position(UInt32(utf8.count))
        bytes.append(contentsOf: utf8)
    }

    public mutating func optional<T>(_ value: T?, _ write: (inout ModuleWriter, T) -> Void) {
        bool(value != nil)
        if let value { write(&self, value) }
    }
}
