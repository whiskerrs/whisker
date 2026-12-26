import UIKit
import WhiskerModule

/// Makes a generator for each call. Keeping one prepared would keep the Taptic Engine awake.
final class Haptics: HapticsSpec {
    init(context: ModuleContext) {}

    func impact(_ style: ImpactStyle) {
        let generator = UIImpactFeedbackGenerator(style: feedback(style))
        generator.prepare()
        generator.impactOccurred()
    }

    func selection() {
        let generator = UISelectionFeedbackGenerator()
        generator.prepare()
        generator.selectionChanged()
    }

    func notification(_ kind: NotificationType) {
        let generator = UINotificationFeedbackGenerator()
        generator.prepare()
        generator.notificationOccurred(feedback(kind))
    }

    func close() {}

    private func feedback(_ style: ImpactStyle) -> UIImpactFeedbackGenerator.FeedbackStyle {
        switch style {
        case .light: return .light
        case .medium: return .medium
        case .heavy: return .heavy
        }
    }

    private func feedback(_ kind: NotificationType) -> UINotificationFeedbackGenerator.FeedbackType {
        switch kind {
        case .success: return .success
        case .warning: return .warning
        case .error: return .error
        }
    }
}
