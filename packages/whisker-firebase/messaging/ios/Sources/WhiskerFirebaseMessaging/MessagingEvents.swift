import FirebaseCore
import FirebaseMessaging
import UIKit
import UserNotifications
import WhiskerModule

/// Receives notifications for the life of the process, also before Rust runs. Used on the main
/// thread only.
final class MessagingEvents: NSObject, AppEvents, MessagingDelegate, @unchecked Sendable {
    var messages: [MessageListener] = []
    var taps: [TapListener] = []
    var tokens: [TokenListener] = []
    var presentation: UNNotificationPresentationOptions = [.banner, .list, .sound, .badge]

    /// A tap that no listener has received.
    private var initialMessage: MessageData?
    /// iOS delivers the tap that launched the app before the app becomes active.
    private var isLaunching = UIApplication.shared.applicationState != .active
    private var waiting: [CheckedContinuation<Void, Never>] = []

    override init() {
        super.init()
        NotificationCenter.default.addObserver(
            self, selector: #selector(finishLaunch), name: UIApplication.didBecomeActiveNotification, object: nil)
    }

    /// Firebase Messaging of the default app, which reports new tokens here.
    var messaging: Messaging {
        let messaging = Messaging.messaging()
        if messaging.delegate == nil { messaging.delegate = self }
        return messaging
    }

    /// Rust can ask before that tap arrives. An app that was launched in the background does not
    /// become active.
    @MainActor
    func takeInitialMessage() async -> MessageData? {
        if isLaunching {
            DispatchQueue.main.asyncAfter(deadline: .now() + 2) { self.finishLaunch() }
            await withCheckedContinuation { waiting.append($0) }
        }
        // A cancelled caller would lose the message.
        if Task.isCancelled { return nil }
        defer { initialMessage = nil }
        return initialMessage
    }

    func keep(_ message: MessageData) {
        if taps.isEmpty { initialMessage = message }
    }

    @objc private func finishLaunch() {
        isLaunching = false
        waiting.forEach { $0.resume() }
        waiting = []
    }

    func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        willPresent notification: UNNotification,
        withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void
    ) {
        guard let message = message(notification.request.content) else { return completionHandler([]) }
        if FirebaseApp.app() != nil {
            Messaging.messaging().appDidReceiveMessage(notification.request.content.userInfo)
        }
        messages.forEach { $0.onMessage(message) }
        completionHandler(presentation)
    }

    func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        didReceive response: UNNotificationResponse,
        withCompletionHandler completionHandler: @escaping () -> Void
    ) {
        defer { completionHandler() }
        guard let message = message(response.notification.request.content) else { return }
        if isLaunching || taps.isEmpty {
            initialMessage = message
        } else {
            taps.forEach { $0.receive(message) }
        }
    }

    func application(
        _ application: UIApplication,
        didReceiveRemoteNotification userInfo: [AnyHashable: Any],
        fetchCompletionHandler completionHandler: @escaping (UIBackgroundFetchResult) -> Void
    ) {
        let aps = userInfo["aps"] as? [String: Any]
        let alert = aps?["alert"] as? [String: Any]
        let title = alert?["title"] as? String
        let body = alert?["body"] as? String ?? aps?["alert"] as? String
        guard let message = message(userInfo, title: title ?? "", body: body ?? "") else {
            return completionHandler(.noData)
        }
        if application.applicationState == .background {
            Task { @MainActor in completionHandler(await handleInBackground(message)) }
            return
        }
        // iOS also reports one that it can present to `willPresent`.
        if !["alert", "sound", "badge"].contains(where: { aps?[$0] != nil }) {
            messages.forEach { $0.onMessage(message) }
        }
        completionHandler(.newData)
    }

    /// iOS gives the app 30 seconds.
    @MainActor
    private func handleInBackground(_ message: MessageData) async -> UIBackgroundFetchResult {
        let handling = Task { try await MessagingClient.onBackgroundMessage(message) }
        let limit = Task {
            try await Task.sleep(nanoseconds: 25_000_000_000)
            handling.cancel()
        }
        defer { limit.cancel() }
        do {
            if try await handling.value { return .newData }
            NSLog("[whisker] a background message was not handled: the app has no background_handler!")
            return .noData
        } catch {
            let problem =
                error is CancellationError
                ? "background_handler! did not finish within 25 seconds" : String(describing: error)
            NSLog("[whisker] a background message was not handled: %@", problem)
            return .failed
        }
    }

    func messaging(_ messaging: Messaging, didReceiveRegistrationToken token: String?) {
        guard let token else { return }
        DispatchQueue.main.async { self.tokens.forEach { $0.onRefresh(token) } }
    }
}

private func message(_ content: UNNotificationContent) -> MessageData? {
    message(content.userInfo, title: content.title, body: content.body)
}

/// `nil` for a notification that is not from Firebase.
private func message(_ userInfo: [AnyHashable: Any], title: String, body: String) -> MessageData? {
    guard let id = userInfo["gcm.message_id"] as? String else { return nil }
    var data: [String: String] = [:]
    for (key, value) in userInfo {
        guard let key = key as? String, key != "aps", key != "fcm_options",
            !key.hasPrefix("gcm."), !key.hasPrefix("google.")
        else { continue }
        data[key] = value as? String ?? (value as? NSNumber)?.stringValue
    }
    let image = (userInfo["fcm_options"] as? [String: Any])?["image"] as? String
    let hasContent = !title.isEmpty || !body.isEmpty || image != nil
    return MessageData(
        messageId: id, from: userInfo["google.c.sender.id"] as? String, collapseKey: nil,
        sentMillis: nil, data: data,
        notification: hasContent
            ? NotificationData(title: title, body: body, imageUrl: image) : nil)
}
