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
}
