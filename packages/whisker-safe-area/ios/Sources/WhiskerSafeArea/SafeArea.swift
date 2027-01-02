import UIKit
import WhiskerModule

final class SafeArea: SafeAreaSpec {
    private var registration: WhiskerInsetsDispatcher.Registration?

    init(context: ModuleContext) {
        super.init()
        registration = WhiskerInsetsDispatcher.addListener(context) { [weak self] insets in
            self?.onChange(
                SafeAreaInsets(
                    top: Double(insets.top),
                    leading: Double(insets.left),
                    trailing: Double(insets.right),
                    bottom: Double(insets.bottom)))
        }
    }

    func close() {
        if let registration { WhiskerInsetsDispatcher.removeListener(registration) }
    }
}
