import UIKit
import WhiskerModule

final class StatusBar: StatusBarSpec, AppEvents {
    private let context: ModuleContext
    private var hidden: Bool?
    private var style = UIStatusBarStyle.default

    init(context: ModuleContext) {
        self.context = context
        super.init()
    }

    func setHidden(_ hidden: Bool) {
        self.hidden = hidden
        update()
    }

    func setStyle(_ style: StatusBarStyle) {
        self.style = style == .light ? .lightContent : .darkContent
        update()
    }

    func prefersStatusBarHidden(_ controller: UIViewController) -> Bool {
        // UIKit hides the status bar on an iPhone in landscape unless the app decides otherwise.
        hidden ?? (controller.traitCollection.verticalSizeClass == .compact)
    }

    func preferredStatusBarStyle(_ controller: UIViewController) -> UIStatusBarStyle { style }

    func close() { update() }

    private func update() {
        context.window?.rootViewController?.setNeedsStatusBarAppearanceUpdate()
    }
}
