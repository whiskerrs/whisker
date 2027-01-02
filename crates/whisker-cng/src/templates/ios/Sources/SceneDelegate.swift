import UIKit
import WhiskerModules

final class SceneDelegate: UIResponder, UIWindowSceneDelegate {
    var window: UIWindow?

    func scene(
        _ scene: UIScene,
        willConnectTo session: UISceneSession,
        options connectionOptions: UIScene.ConnectionOptions
    ) {
        guard let windowScene = scene as? UIWindowScene else { return }
        let background = UIColor(named: "WhiskerBackground") ?? .white
        let root = RootViewController()
        root.view.backgroundColor = background
        let whiskerView = WhiskerView(frame: root.view.bounds)
        whiskerView.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        root.view.addSubview(whiskerView)

        let window = UIWindow(windowScene: windowScene)
        window.backgroundColor = background
        window.rootViewController = root
        window.makeKeyAndVisible()
        self.window = window
    }
}

private final class RootViewController: UIViewController {
    override var prefersStatusBarHidden: Bool {
        WhiskerApp.shared.prefersStatusBarHidden(self) ?? super.prefersStatusBarHidden
    }

    override var preferredStatusBarStyle: UIStatusBarStyle {
        WhiskerApp.shared.preferredStatusBarStyle(self) ?? super.preferredStatusBarStyle
    }
}
