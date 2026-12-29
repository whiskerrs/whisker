import FirebaseMessaging
import UIKit
import UserNotifications
import WhiskerModule

final class MessagingClient: MessagingClientSpec {
    init(context: ModuleContext) {}

    func requestPermission(_ options: PermissionOptions) async throws -> AuthorizationStatus {
        var asked: UNAuthorizationOptions = []
        if options.alert { asked.insert(.alert) }
        if options.badge { asked.insert(.badge) }
        if options.sound { asked.insert(.sound) }
        if options.provisional { asked.insert(.provisional) }
        let allowed = try await attempt {
            try await UNUserNotificationCenter.current().requestAuthorization(options: asked)
        }
        var status = await authorizationStatus()
        // iOS can still report the status from before the user answered.
        if status == .notDetermined {
            status = !allowed ? .denied : options.provisional ? .provisional : .authorized
        }
        if status != .denied { UIApplication.shared.registerForRemoteNotifications() }
        return status
    }

    func authorizationStatus() async -> AuthorizationStatus {
        switch await UNUserNotificationCenter.current().notificationSettings().authorizationStatus {
        case .notDetermined: .notDetermined
        case .denied: .denied
        case .authorized: .authorized
        case .provisional: .provisional
        case .ephemeral: .ephemeral
        @unknown default: .denied
        }
    }

    func token() async throws -> String {
        try await attempt { try await MessagingEvents.shared.messaging.token() }
    }

    func deleteToken() async throws {
        try await attempt { try await MessagingEvents.shared.messaging.deleteToken() }
    }

    func apnsToken() -> String? {
        Messaging.messaging().apnsToken?.map { String(format: "%02x", $0) }.joined()
    }

    func subscribe(_ topic: String) async throws {
        try await attempt { try await MessagingEvents.shared.messaging.subscribe(toTopic: topic) }
    }

    func unsubscribe(_ topic: String) async throws {
        try await attempt { try await MessagingEvents.shared.messaging.unsubscribe(fromTopic: topic) }
    }

    func isAutoInitEnabled() -> Bool { Messaging.messaging().isAutoInitEnabled }

    func setAutoInitEnabled(_ enabled: Bool) { Messaging.messaging().isAutoInitEnabled = enabled }

    func setForegroundPresentation(_ options: ForegroundPresentation) {
        var presentation: UNNotificationPresentationOptions = []
        if options.banner { presentation.insert(.banner) }
        if options.list { presentation.insert(.list) }
        if options.sound { presentation.insert(.sound) }
        if options.badge { presentation.insert(.badge) }
        MessagingEvents.shared.presentation = presentation
    }

    func takeInitialMessage() async -> MessageData? { await MessagingEvents.shared.takeInitialMessage() }

    func close() {}

    private func attempt<T>(_ body: () async throws -> T) async throws -> T {
        do {
            return try await body()
        } catch {
            let error = error as NSError
            let codes = [
                1: "authentication", 2: "no-access", 3: "timeout", 4: "network",
                5: "operation-in-progress", 7: "invalid-request", 8: "invalid-topic-name",
            ]
            let code = error.domain == MessagingErrorDomain ? codes[error.code] : nil
            throw NativeError(code: code ?? "unknown", message: error.localizedDescription)
        }
    }
}

final class MessageListener: MessageListenerSpec {
    init(context: ModuleContext) {
        super.init()
        MessagingEvents.shared.messages.append(self)
    }

    func close() { MessagingEvents.shared.messages.removeAll { $0 === self } }
}

final class TokenListener: TokenListenerSpec {
    init(context: ModuleContext) {
        super.init()
        _ = MessagingEvents.shared.messaging
        MessagingEvents.shared.tokens.append(self)
    }

    func close() { MessagingEvents.shared.tokens.removeAll { $0 === self } }
}

final class TapListener: TapListenerSpec {
    private var untaken: [MessageData] = []

    init(context: ModuleContext) {
        super.init()
        MessagingEvents.shared.taps.append(self)
    }

    func receive(_ message: MessageData) {
        untaken.append(message)
        onTap()
    }

    func take() -> MessageData? { untaken.isEmpty ? nil : untaken.removeFirst() }

    func close() {
        MessagingEvents.shared.taps.removeAll { $0 === self }
        if let message = untaken.last { MessagingEvents.shared.keep(message) }
    }
}
