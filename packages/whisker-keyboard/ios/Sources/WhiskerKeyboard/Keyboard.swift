import UIKit
import WhiskerModule

final class Keyboard: KeyboardSpec {
    private var observers: [NSObjectProtocol] = []

    init(context: ModuleContext) {
        super.init()
        observe(UIResponder.keyboardWillChangeFrameNotification) { keyboard, note in
            guard let frame = note.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect
            else { return }
            // The frame is in the coordinates of the screen.
            let screen = keyWindow()?.screen ?? .main
            keyboard.onChange(max(0, Double(screen.bounds.height - frame.origin.y)))
        }
        observe(UIResponder.keyboardWillHideNotification) { keyboard, _ in keyboard.onChange(0) }
    }

    func dismiss() {
        keyWindow()?.endEditing(true)
    }

    func close() {
        observers.forEach(NotificationCenter.default.removeObserver)
    }

    private func observe(
        _ name: Notification.Name, _ run: @escaping (Keyboard, Notification) -> Void
    ) {
        observers.append(
            NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) {
                [weak self] note in
                if let self { run(self, note) }
            })
    }
}

/// The key window of the active scene, or of any scene while none is active yet.
private func keyWindow() -> UIWindow? {
    let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
    let active = scenes.filter { $0.activationState == .foregroundActive }
    return (active + scenes).flatMap(\.windows).first(where: \.isKeyWindow)
}
