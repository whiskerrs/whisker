import Foundation
import QuartzCore
import WhiskerModuleGuard

/// Used by generated code and by the runtime. Not an API for module authors.
public enum ModuleGlue {
    /// Runs one method by number. An error reaches Rust as `ModuleError`.
    public typealias Call = (UInt32, ModuleCall) throws -> Void

    public typealias CreateView = (ViewContext) -> ModuleView & ModuleViewMethods

    /// Sets a prop or runs an operation by its number.
    public typealias RunMember = (ModuleView, UInt32, inout ModuleReader) -> Void

    /// The size of a View's content.
    public typealias MeasureView = (inout ModuleReader, MeasureSpace) -> CGSize

    fileprivate final class Class {
        let check: UInt64
        let call: Call
        /// The number of a View's class, or 0.
        let view: UInt32

        init(check: UInt64, view: UInt32 = 0, call: @escaping Call) {
            self.check = check
            self.view = view
            self.call = call
        }
    }

    private static var views: [(create: CreateView, run: RunMember, measure: MeasureView?)] = []

    fileprivate static var classes: [String: Class] = [:]

    // Slots of the ids Rust hands out, which carry a generation in the upper half.
    fileprivate static var objects: [(id: Int64, object: ModuleObject?)] = []

    fileprivate static var calls: [Int64: (target: ModuleInstance, task: Task<Void, Never>)] = [:]
    fileprivate static var finish: Finish = { _, _, _, _, _, _ in }
    fileprivate static var send: Notify = { _, _, _, _ in }
    private static var askRust: Ask = { _, _, _, _, _ in nil }
    private static var askRustWithSurface: AskWithSurface = { _, _, _, _, _ in }
    // Keeps its memory between the calls with an answer, which only happen on the main thread.
    private static var asking = ModuleWriter()

    /// `whisker_module_finish`
    public typealias Finish = (Int64, Bool, Int64, UInt32, UnsafeRawPointer?, Int) -> Void

    /// `whisker_module_notify`
    public typealias Notify = (Int64, UInt32, UnsafePointer<UInt8>?, Int) -> Void

    /// `whisker_module_ask`
    public typealias Ask = (Int64, UInt32, UnsafePointer<UInt8>?, Int, UnsafeMutablePointer<Int>?) ->
        UnsafePointer<UInt8>?

    /// `whisker_module_ask_with_surface`
    public typealias AskWithSurface = (
        Int64, UInt32, UnsafePointer<UInt8>?, Int, UnsafeMutableRawPointer?
    ) -> Void

    /// The number that ends the object instead of calling a handler.
    static let end = UInt32.max

    /// Calls a handler of the Rust object by its number, from any thread.
    public static func notify(
        _ object: ModuleInstance, _ handler: UInt32, _ write: (inout ModuleWriter) -> Void
    ) {
        var arguments = ModuleWriter()
        write(&arguments)
        object.lock.lock()
        let id = object.ended ? -1 : object.id
        if id == 0 { object.waiting.append((handler, arguments)) }
        object.lock.unlock()
        if id > 0 { arguments.send(to: id, handler) }
    }

    /// Calls a handler with an answer by its number. `nil` when the Rust object is gone.
    @discardableResult
    public static func ask<T>(
        _ object: ModuleInstance,
        _ handler: UInt32,
        _ write: (inout ModuleWriter) -> Void,
        read: (inout ModuleReader) -> T
    ) -> T? {
        var count = 0
        var answer: UnsafePointer<UInt8>?
        withArguments(of: object, write) {
            answer = askRust(object.id, handler, $0.baseAddress, $0.count, &count)
        }
        guard let answer else { return nil }
        var reader = ModuleReader(bytes: UnsafeRawBufferPointer(start: answer, count: count))
        return read(&reader)
    }

    /// Calls a handler that takes a surface and returns `Done`.
    public static func ask(
        _ object: ModuleInstance,
        _ handler: UInt32,
        surface: CAMetalLayer,
        _ write: (inout ModuleWriter) -> Void
    ) {
        withArguments(of: object, write) {
            askRustWithSurface(
                object.id, handler, $0.baseAddress, $0.count,
                Unmanaged.passUnretained(surface).toOpaque())
        }
    }

    /// Runs `ask` unless the Rust object is gone.
    private static func withArguments(
        of object: ModuleInstance,
        _ write: (inout ModuleWriter) -> Void,
        _ ask: (UnsafeBufferPointer<UInt8>) -> Void
    ) {
        if object.ended { return }
        precondition(object.id > 0, "a constructor cannot call a handler with an answer")
        // Rust can call the Host, which can ask again.
        var arguments = asking
        asking = ModuleWriter()
        arguments.bytes.removeAll(keepingCapacity: true)
        write(&arguments)
        arguments.bytes.withUnsafeBufferPointer(ask)
        asking = arguments
    }

    public static func register(_ name: String, check: UInt64, call: @escaping Call) {
        classes[name] = Class(check: check, call: call)
    }

    public static func registerView(
        _ name: String,
        check: UInt64,
        create: @escaping CreateView,
        run: @escaping RunMember,
        measure: MeasureView? = nil
    ) {
        views.append((create, run, measure))
        classes[name] = Class(check: check, view: UInt32(views.count)) { _, _ in
            preconditionFailure("a frame carries the members of a View")
        }
    }

    /// Applies the `WHISKER_OP_VIEWS` of a frame, whose format `whisker_mobile.h` describes.
    /// `find` returns the View of a node, `container` the place for its children when it can have
    /// them, and `place` puts a new one there.
    public static func applyViews(
        _ frame: UnsafeRawBufferPointer,
        frames: WhiskerFrameHost? = nil,
        whiskerView: WhiskerPlatformView? = nil,
        find: (UInt64) -> (ModuleView & ModuleViewMethods)?,
        container: (UInt64) -> WhiskerPlatformView? = { _ in nil },
        place: (UInt64, ModuleView & ModuleViewMethods) -> Void
    ) {
        var reader = ModuleReader(bytes: frame)
        var changed: [ModuleView & ModuleViewMethods] = []
        while reader.offset < frame.count {
            let node: UInt64 = reader.integer()
            let kind: UInt32 = reader.read()
            let length: UInt32 = reader.read()
            let end = reader.offset + Int(length)
            let isOperation = kind >> 31 != 0
            if isOperation {
                finishProps(&changed)
            }
            if kind == 0 {
                let id: Int64 = reader.integer()
                let glue = views[reader.integer() - 1]
                let container = container(node)
                let context = ViewContext(
                    frames: frames.map(ViewFrames.init),
                    whiskerView: whiskerView,
                    container: container
                )
                let created = glue.create(context)
                if let container, !container.isDescendant(of: created.view) {
                    preconditionFailure(
                        "`\(type(of: created))` did not add `context.container` to its view in `init`")
                }
                created.run = glue.run
                created.frames = context.frames
                created.connect(id)
                place(node, created)
                #if canImport(UIKit)
                AppEventReceivers.add(created)
                #endif
                created.hasNewProps = true
                changed.append(created)
            } else if kind == cancel | 1 << 31 {
                calls[reader.integer()]?.task.cancel()
            } else if let target = find(node) {
                target.run?(target, kind & ~(1 << 31), &reader)
                if !isOperation && !target.hasNewProps {
                    target.hasNewProps = true
                    changed.append(target)
                }
            }
            reader.offset = end
        }
        finishProps(&changed)
    }

    /// The size of a View that may not exist yet.
    public static func measure(_ request: WhiskerMeasureRequest) -> WhiskerMeasuredSize? {
        guard case .bytes(let payload) = request.payload else { return nil }
        let available: CGFloat? =
            switch request.availableWidthKind {
            case .definite: max(0, request.availableWidth ?? 0)
            case .minContent: 0
            case .maxContent: nil
            }
        let size: CGSize? = payload.withUnsafeBytes {
            var reader = ModuleReader(bytes: $0)
            let measure = views[Int(reader.i32()) - 1].measure
            let scaleFactor: CGFloat = reader.number()
            let space = MeasureSpace(
                maxWidth: request.knownWidth ?? available, scaleFactor: scaleFactor)
            return measure?(&reader, space)
        }
        return size.map { WhiskerMeasuredSize(width: $0.width, height: $0.height) }
    }

    private static func finishProps(_ changed: inout [ModuleView & ModuleViewMethods]) {
        for view in changed {
            view.hasNewProps = false
            view.propsApplied()
        }
        changed.removeAll()
    }

    /// The number of the operation that cancels an `async` one.
    private static let cancel: UInt32 = 2

    /// Ends a View whose node is gone.
    public static func closeView(_ view: ModuleView & ModuleViewMethods) {
        view.lock.lock()
        view.ended = true
        view.lock.unlock()
        view.frames?.end()
        #if canImport(UIKit)
        AppEventReceivers.remove(view)
        #endif
        if view.running == 0 { return view.close() }
        view.closeWhenIdle = { [unowned view] in view.close() }
        for (number, call) in calls where call.target === view {
            call.task.cancel()
            fail(number, ModuleError.detached)
        }
    }

    /// Runs the body of an `async` operation of a View after the current Rust work.
    public static func start(
        _ target: ModuleInstance,
        _ number: Int64,
        _ body: @escaping @MainActor (ModuleInstance) async throws -> ModuleResult
    ) {
        target.running += 1
        let task = Task { @MainActor in
            do {
                try Task.checkCancellation()
                try await body(target).send(to: number)
            } catch {
                fail(number, error)
            }
            calls[number] = nil
            target.running -= 1
            if target.running == 0 { target.closeWhenIdle?() }
        }
        calls[number] = (target, task)
    }

    private static func fail(_ call: Int64, _ error: Error) {
        encode(error).withUnsafeBytes {
            finish(call, true, 0, UInt32(WHISKER_MODULE_ANSWER_BYTES), $0.baseAddress, $0.count)
        }
    }

    /// Lets Rust find the registered classes. Runs before the first runtime is created.
    public static func connect(
        _ install: (WhiskerMobileResolveModuleCallback) -> Void,
        finish: @escaping Finish,
        notify: @escaping Notify,
        ask: @escaping Ask,
        askWithSurface: @escaping AskWithSurface
    ) {
        self.finish = finish
        self.send = notify
        self.askRust = ask
        self.askRustWithSurface = askWithSurface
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
            into.pointee.view = found.view
            into.pointee.call = { data, method, arguments, count, answer in
                whisker_module_guard(data, method, arguments, count, answer)
            }
            return true
        }
    }
}

/// What Rust knows a window by. It does not keep the view, because the window closes when nothing
/// else keeps it. Used by the runtime. Not an API for module authors.
public final class ModuleWindow {
    public private(set) weak var view: WhiskerPlatformView?

    public init(_ view: WhiskerPlatformView) { self.view = view }

    public static func from(_ data: UnsafeMutableRawPointer) -> ModuleWindow {
        Unmanaged<ModuleWindow>.fromOpaque(data).takeUnretainedValue()
    }
}

/// The arguments and the answer of one call from Rust. Argument 0 is the object.
public struct ModuleCall {
    fileprivate let arguments: UnsafePointer<WhiskerMobileModuleArgument>
    fileprivate let answer: UnsafeMutablePointer<WhiskerMobileModuleAnswer>

    private var id: Int64 { arguments[0].integer }
    private var slot: Int { Int(UInt32(truncatingIfNeeded: id)) }

    public func bool(_ index: Int) -> Bool { arguments[index].integer != 0 }

    public func integer<T: FixedWidthInteger>(_ index: Int) -> T {
        T(truncatingIfNeeded: arguments[index].integer)
    }

    public func number<T: BinaryFloatingPoint>(_ index: Int) -> T {
        T(Double(bitPattern: UInt64(bitPattern: arguments[index].integer)))
    }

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

    /// Rust's own memory, which is only valid during the call.
    public func bytes(_ index: Int) -> UnsafeRawBufferPointer {
        let bytes = arguments[index].text
        return UnsafeRawBufferPointer(start: bytes.ptr, count: bytes.len)
    }

    /// A copy that is valid after the call.
    public func data(_ index: Int) -> Data { Data(bytes(index)) }

    public func packed<T>(_ index: Int, _ read: (inout ModuleReader) -> T) -> T {
        var reader = ModuleReader(bytes: bytes(index))
        return read(&reader)
    }

    /// What a constructor receives. `index` is the argument with the window.
    public func context(_ index: Int) -> ModuleContext {
        let window: UnsafeMutableRawPointer? = .init(bitPattern: Int(arguments[index].integer))
        return ModuleContext(window: window.map(ModuleWindow.from))
    }

    public func attach(_ created: ModuleObject) {
        while ModuleGlue.objects.count <= slot { ModuleGlue.objects.append((0, nil)) }
        ModuleGlue.objects[slot] = (id, created)
        created.connect(id)
        #if canImport(UIKit)
        AppEventReceivers.add(created)
        #endif
    }

    public func object<T: ModuleObject>(_: T.Type) -> T {
        let entry = ModuleGlue.objects[slot]
        precondition(entry.id == id, "no module object has the id \(id)")
        return unsafeDowncast(entry.object!, to: T.self)
    }

    /// Ends the object. `close` runs once its `async` methods have finished.
    public func end<T: ModuleObject>(_ type: T.Type, _ close: @escaping (T) -> Void) {
        let ended = object(type)
        ModuleGlue.objects[slot] = (0, nil)
        #if canImport(UIKit)
        AppEventReceivers.remove(ended)
        #endif
        if ended.running == 0 { close(ended) } else { ended.closeWhenIdle = { [unowned ended] in close(ended) } }
    }

    /// Runs an `async` method after the current Rust work. `index` is the argument with its number.
    public func start<T: ModuleObject>(
        _ type: T.Type,
        _ index: Int,
        _ body: @escaping @MainActor (T) async throws -> ModuleResult
    ) {
        let target = object(type)
        ModuleGlue.start(target, arguments[index].integer) { _ in try await body(target) }
    }

    /// Cancels the `async` call whose number is argument 1.
    public func cancel() { ModuleGlue.calls[arguments[1].integer]?.task.cancel() }

    public func answer(_ value: Bool) { answer.pointee.integer = value ? 1 : 0 }

    public func answer<T: FixedWidthInteger>(_ value: T) { answer.pointee.integer = Int64(value) }

    public func answer<T: BinaryFloatingPoint>(_ value: T) { answer.pointee.integer = bits(value) }

    public func answer(_ value: String?) {
        guard var value else { return }
        value.withUTF8 { fill(WHISKER_MODULE_ANSWER_UTF8, UnsafeRawBufferPointer($0)) }
    }

    public func answer(_ value: Data) {
        value.withUnsafeBytes { fill(WHISKER_MODULE_ANSWER_BYTES, $0) }
    }

    public func answer(_ writer: ModuleWriter) {
        writer.bytes.withUnsafeBytes { fill(WHISKER_MODULE_ANSWER_BYTES, $0) }
    }

    fileprivate func fail(_ error: Error) {
        answer.pointee.failed = true
        encode(error).withUnsafeBytes { fill(WHISKER_MODULE_ANSWER_BYTES, $0) }
    }

    private func fill(_ kind: Int32, _ bytes: UnsafeRawBufferPointer) {
        let into = answer.pointee.reserve(answer.pointee.data, UInt32(kind), bytes.count)
        if let start = bytes.baseAddress, bytes.count > 0 {
            into?.copyMemory(from: start, byteCount: bytes.count)
        }
    }
}

private func bits<T: BinaryFloatingPoint>(_ value: T) -> Int64 {
    Int64(bitPattern: Double(value).bitPattern)
}

/// One byte for the case of `ModuleError`, then the message.
private func encode(_ error: Error) -> [UInt8] {
    if let failure = error as? any ModuleFailure {
        var writer = ModuleWriter()
        writer.text(String(describing: failure))
        failure.whiskerWrite(to: &writer)
        return [3] + writer.bytes
    }
    switch error as? ModuleError {
    case .unavailable: return [0]
    case .detached: return [1]
    case .host(let message): return [2] + message.utf8
    case nil: return [2] + String(describing: error).utf8
    }
}

/// An error that a contract declares. Generated code conforms to it.
public protocol ModuleFailure: Error {
    /// Packs the check value and the error.
    func whiskerWrite(to writer: inout ModuleWriter)
}

/// What an `async` method returned. Used by generated code.
public enum ModuleResult {
    case done
    case bool(Bool)
    case integer(Int64)
    case number(Double)
    case text(String?)
    case bytes(Data)
    case data(ModuleWriter)

    fileprivate func send(to call: Int64) {
        let finish = { (bytes: UnsafeRawBufferPointer) in
            ModuleGlue.finish(
                call, false, 0, UInt32(WHISKER_MODULE_ANSWER_BYTES), bytes.baseAddress, bytes.count)
        }
        switch self {
        case .done, .text(nil):
            ModuleGlue.finish(call, false, 0, UInt32(WHISKER_MODULE_ANSWER_NONE), nil, 0)
        case .bool(let value):
            ModuleGlue.finish(call, false, value ? 1 : 0, UInt32(WHISKER_MODULE_ANSWER_NONE), nil, 0)
        case .integer(let value):
            ModuleGlue.finish(call, false, value, UInt32(WHISKER_MODULE_ANSWER_NONE), nil, 0)
        case .number(let value):
            ModuleGlue.finish(call, false, bits(value), UInt32(WHISKER_MODULE_ANSWER_NONE), nil, 0)
        case .text(.some(var value)):
            value.withUTF8 {
                ModuleGlue.finish(
                    call, false, 0, UInt32(WHISKER_MODULE_ANSWER_UTF8), $0.baseAddress, $0.count)
            }
        case .bytes(let value): value.withUnsafeBytes(finish)
        case .data(let writer): writer.bytes.withUnsafeBytes(finish)
        }
    }
}

/// Reads what Rust packed. Used by generated code.
public struct ModuleReader {
    fileprivate let packed: UnsafeRawBufferPointer
    fileprivate var offset = 0

    init(bytes: UnsafeRawBufferPointer) { packed = bytes }

    fileprivate mutating func read<T: FixedWidthInteger>() -> T {
        defer { offset += MemoryLayout<T>.size }
        return T(littleEndian: packed.loadUnaligned(fromByteOffset: offset, as: T.self))
    }

    public mutating func bool() -> Bool { (read() as UInt8) != 0 }

    public mutating func integer<T: FixedWidthInteger>() -> T {
        T(truncatingIfNeeded: read() as Int64)
    }

    public mutating func number<T: BinaryFloatingPoint>() -> T {
        T(Double(bitPattern: read()))
    }

    /// An enum by the position of its case.
    public mutating func position<T: RawRepresentable>() -> T where T.RawValue == UInt32 {
        T(rawValue: integer())!
    }

    /// `0xAARRGGBB`
    public mutating func color() -> WhiskerPlatformColor {
        let value = UInt32(truncatingIfNeeded: read() as Int64)
        let channel = { (shift: UInt32) in CGFloat(value >> shift & 0xff) / 255 }
        return WhiskerPlatformColor(
            red: channel(16), green: channel(8), blue: channel(0), alpha: channel(24))
    }

    public mutating func text() -> String {
        let length = Int(read() as UInt32)
        defer { offset += length }
        return String(decoding: packed[offset..<offset + length], as: UTF8.self)
    }

    /// The memory of the frame itself, which is only valid during the call.
    public mutating func bytes() -> UnsafeRawBufferPointer {
        let length = Int(read() as UInt32)
        defer { offset += length }
        return UnsafeRawBufferPointer(rebasing: packed[offset..<offset + length])
    }

    public mutating func data() -> Data { Data(bytes()) }

    public mutating func i32() -> Int32 { read() }

    public mutating func f32() -> Float { Float(bitPattern: read()) }

    /// An enum inside packed data, where its position takes four bytes.
    public mutating func packedCase<T: RawRepresentable>() -> T where T.RawValue == UInt32 {
        T(rawValue: read())!
    }

    public mutating func optional<T>(_ read: (inout ModuleReader) -> T) -> T? {
        bool() ? read(&self) : nil
    }

    public mutating func list<T>(_ item: (inout ModuleReader) -> T) -> [T] {
        let count = Int(read() as UInt32)
        var items: [T] = []
        items.reserveCapacity(count)
        for _ in 0..<count { items.append(item(&self)) }
        return items
    }

    public mutating func map<T>(_ value: (inout ModuleReader) -> T) -> [String: T] {
        let count = Int(read() as UInt32)
        var items: [String: T] = [:]
        items.reserveCapacity(count)
        for _ in 0..<count {
            let key = text()
            items.updateValue(value(&self), forKey: key)
        }
        return items
    }

    /// A collection in a frame, where the length in bytes comes first.
    public mutating func packed<T>(_ read: (inout ModuleReader) -> T) -> T {
        offset += 4
        return read(&self)
    }
}

/// Packs values for Rust. Used by generated code.
public struct ModuleWriter {
    var bytes: [UInt8] = []

    public init() {}

    public mutating func bool(_ value: Bool) { bytes.append(value ? 1 : 0) }

    public mutating func position(_ value: UInt32) { integer(value) }

    public mutating func i32(_ value: Int32) { integer(value) }

    public mutating func i64(_ value: Int64) { integer(value) }

    public mutating func f32(_ value: Float) { integer(value.bitPattern) }

    public mutating func f64(_ value: Double) { integer(value.bitPattern) }

    private mutating func integer<T: FixedWidthInteger>(_ value: T) {
        withUnsafeBytes(of: value.littleEndian) { bytes.append(contentsOf: $0) }
    }

    func send(to id: Int64, _ handler: UInt32) {
        bytes.withUnsafeBufferPointer { ModuleGlue.send(id, handler, $0.baseAddress, $0.count) }
    }

    public mutating func text(_ value: String) {
        let utf8 = value.utf8
        position(UInt32(utf8.count))
        bytes.append(contentsOf: utf8)
    }

    public mutating func data(_ value: Data) {
        position(UInt32(value.count))
        bytes.append(contentsOf: value)
    }

    public mutating func optional<T>(_ value: T?, _ write: (inout ModuleWriter, T) -> Void) {
        bool(value != nil)
        if let value { write(&self, value) }
    }

    public mutating func list<T>(_ items: [T], _ write: (inout ModuleWriter, T) -> Void) {
        position(UInt32(items.count))
        for item in items { write(&self, item) }
    }

    public mutating func map<T>(
        _ entries: [String: T], _ write: (inout ModuleWriter, T) -> Void
    ) {
        position(UInt32(entries.count))
        for (key, value) in entries {
            text(key)
            write(&self, value)
        }
    }
}
