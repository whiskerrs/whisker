import UIKit
import UserNotifications
import WhiskerModules

@main
final class AppDelegate: UIResponder, UIApplicationDelegate {
    func application(
        _ application: UIApplication,
        didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]?
    ) -> Bool {
        WhiskerModuleBehaviors.registerAll()
        UNUserNotificationCenter.current().delegate = WhiskerApp.shared
        return true
    }

    func application(
        _ application: UIApplication,
        didReceiveRemoteNotification userInfo: [AnyHashable: Any],
        fetchCompletionHandler completionHandler: @escaping (UIBackgroundFetchResult) -> Void
    ) {
        WhiskerApp.shared.application(
            application, didReceiveRemoteNotification: userInfo,
            fetchCompletionHandler: completionHandler)
    }

    /// UIKit warns about the method above in an app without this background mode.
    override func responds(to selector: Selector!) -> Bool {
        if selector == #selector(application(_:didReceiveRemoteNotification:fetchCompletionHandler:)) {
            let modes = Bundle.main.object(forInfoDictionaryKey: "UIBackgroundModes") as? [String]
            return modes?.contains("remote-notification") == true
        }
        return super.responds(to: selector)
    }
}
