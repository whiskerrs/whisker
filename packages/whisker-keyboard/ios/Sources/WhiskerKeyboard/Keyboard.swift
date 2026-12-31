import UIKit
import WhiskerModule

final class Keyboard: KeyboardSpec {
    private let context: ModuleContext
    private var observers: [NSObjectProtocol] = []

    init(context: ModuleContext) {
        self.context = context
        super.init()
        observe(UIResponder.keyboardWillChangeFrameNotification) { keyboard, note in
            guard let frame = note.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect
            else { return }
            // The frame is in the coordinates of the screen.
            let screen = keyboard.context.window?.screen ?? .main
            keyboard.onChange(max(0, Double(screen.bounds.height - frame.origin.y)))
        }
        observe(UIResponder.keyboardWillHideNotification) { keyboard, _ in keyboard.onChange(0) }
    }

    func dismiss() {
        context.window?.endEditing(true)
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
