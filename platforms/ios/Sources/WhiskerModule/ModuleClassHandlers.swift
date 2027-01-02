import Foundation

/// Names the handlers without `&self` of one module. Used by generated code.
public struct ModuleClassHandlers {
    let name: String
    let check: UInt64

    public init(_ name: String, check: UInt64) {
        self.name = name
        self.check = check
    }
}

/// Calls of handlers without `&self`, which need no object, no window and no Rust runtime yet.
extension ModuleGlue {
    /// The C functions of the app's Rust library. Used by the runtime.
    public struct ClassCalls {
        /// `whisker_module_start_runtime`
        public typealias Start = () -> Void
        /// `whisker_module_notify_class`
        public typealias Notify = (
            UnsafePointer<UInt8>?, Int, UInt64, UInt32, UnsafePointer<UInt8>?, Int
        ) -> Void
        /// `whisker_module_ask_class`
        public typealias Ask = (
            UnsafePointer<UInt8>?, Int, UInt64, UInt32, UnsafePointer<UInt8>?, Int,
            UnsafeMutablePointer<Int>?
        ) -> UnsafePointer<UInt8>?
        /// Gets the number of a call and its packed answer.
        public typealias Reply = @convention(c) (Int64, UnsafePointer<UInt8>?, Int) -> Void
        /// `whisker_module_request`
        public typealias Request = (
            UnsafePointer<UInt8>?, Int, UInt64, UInt32, UnsafePointer<UInt8>?, Int, Int64, Reply
        ) -> Void
        /// `whisker_module_cancel_request`
        public typealias Cancel = (Int64) -> Void

        let start: Start
        let notify: Notify
        let ask: Ask
        let request: Request
        let cancel: Cancel

        public init(
            start: @escaping Start,
            notify: @escaping Notify,
            ask: @escaping Ask,
            request: @escaping Request,
            cancel: @escaping Cancel
        ) {
            self.start = start
            self.notify = notify
            self.ask = ask
            self.request = request
            self.cancel = cancel
        }
    }

    /// Runs before any handler without `&self` is called.
    public static func connect(_ calls: ClassCalls) { RustStart.calls = calls }

    /// Calls a handler that gives nothing back, from any thread.
    public static func notify(
        _ handlers: ModuleClassHandlers, _ handler: UInt32, _ write: (inout ModuleWriter) -> Void
    ) {
        var arguments = ModuleWriter()
        write(&arguments)
        RustStart.whenStarted { calls in
            send(handlers, arguments) { calls.notify($0, $1, handlers.check, handler, $2, $3) }
        }
    }

    /// Calls a handler that the Host waits for.
    public static func ask<T>(
        _ handlers: ModuleClassHandlers,
        _ handler: UInt32,
        _ write: (inout ModuleWriter) -> Void,
        read: (inout ModuleReader) -> T
    ) -> T {
        let calls = RustStart.start()
        var arguments = ModuleWriter()
        write(&arguments)
        var count = 0
        var answer: UnsafePointer<UInt8>?
        send(handlers, arguments) {
            answer = calls.ask($0, $1, handlers.check, handler, $2, $3, &count)
        }
        guard let answer else {
            preconditionFailure(
                "a handler without `&self` cannot give an answer while Rust is running")
        }
        var reader = ModuleReader(bytes: UnsafeRawBufferPointer(start: answer, count: count))
        return read(&reader)
    }

    /// Calls an `async` handler and waits for its answer, from any thread.
    public static func request<T>(
        _ handlers: ModuleClassHandlers,
        _ handler: UInt32,
        _ write: (inout ModuleWriter) -> Void,
        read: (inout ModuleReader) throws -> T
    ) async throws -> T {
        var writer = ModuleWriter()
        write(&writer)
        let arguments = writer
        let call = Requests.next()
        let answer: [UInt8] = try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                Requests.add(call, continuation)
                RustStart.whenStarted { calls in
                    send(handlers, arguments) {
                        calls.request($0, $1, handlers.check, handler, $2, $3, call) {
                            Requests.answer($0, UnsafeBufferPointer(start: $1, count: $2))
                        }
                    }
                }
                // The other call of `cancel` can come before the request.
                if Task.isCancelled { Requests.cancel(call) }
            }
        } onCancel: {
            Requests.cancel(call)
        }
        return try answer.withUnsafeBytes {
            var reader = ModuleReader(bytes: $0)
            return try read(&reader)
        }
    }

    private static func send(
        _ handlers: ModuleClassHandlers,
        _ arguments: ModuleWriter,
        _ call: (UnsafePointer<UInt8>?, Int, UnsafePointer<UInt8>?, Int) -> Void
    ) {
        var name = handlers.name
        name.withUTF8 { name in
            arguments.bytes.withUnsafeBufferPointer {
                call(name.baseAddress, name.count, $0.baseAddress, $0.count)
            }
        }
    }
}

/// The `async` handlers that the Host waits for.
private enum Requests {
    private static let lock = NSLock()
    private static var last: Int64 = 0
    private static var waiting: [Int64: CheckedContinuation<[UInt8], Error>] = [:]

    static func next() -> Int64 {
        lock.withLock {
            last += 1
            return last
        }
    }

    static func add(_ call: Int64, _ continuation: CheckedContinuation<[UInt8], Error>) {
        lock.withLock { waiting[call] = continuation }
    }

    static func answer(_ call: Int64, _ answer: UnsafeBufferPointer<UInt8>) {
        let continuation = lock.withLock { waiting.removeValue(forKey: call) }
        if answer.baseAddress == nil {
            continuation?.resume(throwing: ModuleError.detached)
        } else {
            continuation?.resume(returning: Array(answer))
        }
    }

    static func cancel(_ call: Int64) {
        let continuation = lock.withLock { waiting.removeValue(forKey: call) }
        continuation?.resume(throwing: CancellationError())
        RustStart.whenStarted { $0.cancel(call) }
    }
}

/// Starts the Rust runtime for a handler without `&self`, which can come before any window.
enum RustStart {
    typealias Call = (ModuleGlue.ClassCalls) -> Void

    static var calls: ModuleGlue.ClassCalls? {
        didSet { lock.withLock { isStarted = false } }
    }

    private static let lock = NSLock()
    private static var waiting: [Call] = []
    private static var isStarted = false

    private static var connected: ModuleGlue.ClassCalls {
        guard let calls else {
            preconditionFailure("call `WhiskerModuleBehaviors.registerAll()` first")
        }
        return calls
    }

    /// Runs `call` now, or after the earlier ones once Rust has started. Works from any thread.
    static func whenStarted(_ call: @escaping Call) {
        lock.lock()
        if isStarted {
            lock.unlock()
            return call(connected)
        }
        waiting.append(call)
        let isFirst = waiting.count == 1
        lock.unlock()
        guard isFirst else { return }
        // Unlike `DispatchQueue.main`, this also runs in a nested loop.
        CFRunLoopPerformBlock(CFRunLoopGetMain(), CFRunLoopMode.commonModes.rawValue) {
            _ = start()
        }
        CFRunLoopWakeUp(CFRunLoopGetMain())
    }

    /// Returns once Rust has started, on the main thread.
    static func start() -> ModuleGlue.ClassCalls {
        precondition(
            Thread.isMainThread,
            "a handler that the Host waits for is only called on the main thread")
        let calls = connected
        if lock.withLock({ isStarted }) { return calls }
        calls.start()
        while true {
            lock.lock()
            if waiting.isEmpty {
                isStarted = true
                lock.unlock()
                return calls
            }
            let next = waiting.removeFirst()
            lock.unlock()
            next(calls)
        }
    }
}
