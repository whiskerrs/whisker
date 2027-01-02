#if canImport(UIKit)
import UIKit
import UserNotifications

/// Where the app passes the events that modules receive in `AppEvents`. Generated apps do this.
///
/// An app that embeds a `WhiskerView` calls the methods its modules need, after
/// `WhiskerModuleBehaviors.registerAll()`. They have the names and arguments of UIKit, and run on
/// the main thread.
public final class WhiskerApp: NSObject, UNUserNotificationCenterDelegate {
    public static let shared = WhiskerApp()

    private override init() { super.init() }

    /// Asks every module that receives notifications. Completes with `[]` when there is none.
    public func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        willPresent notification: UNNotification,
        withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void
    ) {
        AppEventReceivers.everyone(
            AppEventReceivers.all.compactMap { receiver in
                receiver.userNotificationCenter(_:willPresent:withCompletionHandler:).map { method in
                    (receiver, { method(center, notification, $0) })
                }
            },
            join: { $0.reduce([]) { $0.union($1) } },
            completionHandler)
    }

    /// Tells every module that receives notifications, and completes when all of them have.
    public func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        didReceive response: UNNotificationResponse,
        withCompletionHandler completionHandler: @escaping () -> Void
    ) {
        AppEventReceivers.everyone(
            AppEventReceivers.all.compactMap { receiver in
                receiver.userNotificationCenter(_:didReceive:withCompletionHandler:).map { method in
                    (receiver, { answer in method(center, response) { answer(()) } })
                }
            },
            join: { _ in },
            completionHandler)
    }

    /// Tells every module that receives remote notifications, and completes when all of them have:
    /// with new data if any has some, otherwise as failed if any failed.
    public func application(
        _ application: UIApplication,
        didReceiveRemoteNotification userInfo: [AnyHashable: Any],
        fetchCompletionHandler completionHandler: @escaping (UIBackgroundFetchResult) -> Void
    ) {
        AppEventReceivers.everyone(
            AppEventReceivers.all.compactMap { receiver in
                receiver.application(_:didReceiveRemoteNotification:fetchCompletionHandler:).map { method in
                    (receiver, { method(application, userInfo, $0) })
                }
            },
            join: { results in [.newData, .failed].first(where: results.contains) ?? .noData },
            within: 30,
            completionHandler)
    }

    /// `nil` when no module answers.
    public func prefersStatusBarHidden(_ controller: UIViewController) -> Bool? {
        AppEventReceivers.newest { $0.prefersStatusBarHidden?(controller) }
    }

    /// `nil` when no module answers.
    public func preferredStatusBarStyle(_ controller: UIViewController) -> UIStatusBarStyle? {
        AppEventReceivers.newest { $0.preferredStatusBarStyle?(controller) }
    }
}

extension AppEventReceivers {
    /// The answer to a question that only one class answers.
    static func newest<Answer>(_ ask: (any AppEvents) -> Answer?) -> Answer? {
        for receiver in all.reversed() {
            if let answer = ask(receiver) { return answer }
        }
        return nil
    }

    /// Asks all of `receivers` and completes once on the main thread, when each has answered on
    /// any thread. A debug build logs the ones that have not answered `within` some seconds.
    static func everyone<Answer>(
        _ receivers: [(receiver: any AppEvents, ask: (@escaping (Answer) -> Void) -> Void)],
        join: @escaping ([Answer]) -> Answer,
        within seconds: Double = 5,
        _ completion: @escaping (Answer) -> Void
    ) {
        let lock = NSLock()
        var answers = [Answer?](repeating: nil, count: receivers.count)
        let finish = { (index: Int, answer: Answer) in
            lock.lock()
            let isFirst = answers[index] == nil
            if isFirst { answers[index] = answer }
            let all = answers.compactMap { $0 }
            lock.unlock()
            if !isFirst || all.count < receivers.count { return }
            if Thread.isMainThread { completion(join(all)) } else { DispatchQueue.main.async { completion(join(all)) } }
        }
        if receivers.isEmpty { return completion(join([])) }
        for (index, entry) in receivers.enumerated() { entry.ask { finish(index, $0) } }
        #if DEBUG
        let names = receivers.map { String(reflecting: type(of: $0.receiver)) }
        DispatchQueue.main.asyncAfter(deadline: .now() + seconds) {
            lock.lock()
            defer { lock.unlock() }
            for (name, answer) in zip(names, answers) where answer == nil {
                NSLog("[whisker] %@ has not called the completion handler of a notification", name)
            }
        }
        #endif
    }
}
#endif
