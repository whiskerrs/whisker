import FirebaseCore
import FirebaseCrashlytics
import Foundation
import WhiskerModule

final class CrashlyticsClient: CrashlyticsClientSpec {
    init(context: ModuleContext) {}

    func log(_ message: String) throws { try crashlytics().log(message) }

    func setUserId(_ id: String) throws { try crashlytics().setUserID(id) }

    func setCustomKey(_ key: String, _ value: CustomValue) throws {
        let converted: Any
        switch value {
        case .string(let value): converted = value
        case .integer(let value): converted = NSNumber(value: value)
        case .double(let value): converted = NSNumber(value: value)
        case .bool(let value): converted = NSNumber(value: value)
        }
        try crashlytics().setCustomValue(converted, forKey: key)
    }

    func recordError(_ report: Report) throws {
        let model = ExceptionModel(name: report.name, reason: report.reason)
        model.stackTrace = report.frames.map {
            StackFrame(symbol: $0.symbol, file: $0.file ?? "", line: Int($0.line ?? 0))
        }
        try crashlytics().record(exceptionModel: model)
    }

    func recordPanic(_ report: Report) throws {
        var text = report.reason
        for frame in report.frames {
            text += "\n  at \(frame.symbol)"
            if let file = frame.file { text += " (\(file):\(frame.line ?? 0))" }
        }
        // Crashlytics records through the main queue, which a panicking main thread never
        // reaches, but its terminate handler writes an uncaught NSException synchronously.
        // The exception is raised on a thread without Rust frames, which cannot unwind it.
        let exception = NSException(name: NSExceptionName("RustPanic"), reason: text)
        Thread.detachNewThread { exception.raise() }
        Thread.sleep(forTimeInterval: 5)
    }

    func isCollectionEnabled() throws -> Bool {
        try crashlytics().isCrashlyticsCollectionEnabled()
    }

    func setCollectionEnabled(_ enabled: Bool) throws {
        try crashlytics().setCrashlyticsCollectionEnabled(enabled)
    }

    func checkForUnsentReports() async throws -> Bool {
        let crashlytics = try crashlytics()
        return await withCheckedContinuation { waiting in
            crashlytics.checkForUnsentReports { waiting.resume(returning: $0) }
        }
    }

    func sendUnsentReports() throws { try crashlytics().sendUnsentReports() }

    func deleteUnsentReports() throws { try crashlytics().deleteUnsentReports() }

    func didCrashOnPreviousExecution() throws -> Bool {
        try crashlytics().didCrashDuringPreviousExecution()
    }

    func crash() throws { fatalError("Whisker Firebase Crashlytics test crash") }

    func close() {}

    /// The SDK raises an Objective-C exception without a configured app.
    private func crashlytics() throws -> Crashlytics {
        guard FirebaseApp.app() != nil else {
            throw NativeError(
                code: "app-not-configured",
                message: "Call Crashlytics::instance() before using Crashlytics")
        }
        return Crashlytics.crashlytics()
    }
}
