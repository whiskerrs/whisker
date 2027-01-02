#if canImport(UIKit)
import UIKit
import WhiskerModule

final class InputView: InputViewSpec {
    private let container = ContainerView()
    var view: UIView { container }

    /// One of the two exists after the first `propsApplied`.
    private var field: UITextField?
    private var area: UITextView?

    private var text = ""
    private var placeholder = ""
    private var placeholderColor = UIColor(white: 0.6, alpha: 1)
    private var caretColor = UIColor.systemBlue
    private var selectionColor: UIColor?
    private var multiline = false
    private var secure = false
    private var editable = true
    private var maxLength = 0
    private var keyboardType = UIKeyboardType.default
    private var returnKey = UIReturnKeyType.default
    private var capitalization = UITextAutocapitalizationType.sentences
    private var autocorrection = UITextAutocorrectionType.default
    private var spellChecking = UITextSpellCheckingType.default
    private var color = UIColor.label
    private var typography = InputTypography()
    private var align = TextAlign.start

    private struct Changes: OptionSet {
        let rawValue: Int
        static let placeholder = Changes(rawValue: 1)
        static let style = Changes(rawValue: 2)
        static let behavior = Changes(rawValue: 4)
        static let focus = Changes(rawValue: 8)
    }
    private var changes: Changes = []

    init(context: ViewContext) {
        super.init()
        container.onLeavingWindow = { [weak self] in self?.blur() }
    }

    func setText(_ text: String) {
        self.text = text
        showText()
    }

    func setPlaceholder(_ placeholder: String) {
        self.placeholder = placeholder
        changes.insert(.placeholder)
    }

    func setPlaceholderColor(_ color: String) {
        placeholderColor = .css(color) ?? UIColor(white: 0.6, alpha: 1)
        changes.insert(.placeholder)
    }

    func setCaretColor(_ color: String) {
        caretColor = .css(color) ?? .systemBlue
        changes.insert(.style)
    }

    func setSelectionColor(_ color: String) {
        selectionColor = .css(color)
        changes.insert(.style)
    }

    func setMultiline(_ multiline: Bool) { self.multiline = multiline }

    func setSecure(_ secure: Bool) {
        self.secure = secure
        changes.insert(.behavior)
    }

    func setEditable(_ editable: Bool) {
        self.editable = editable
        changes.insert(.behavior)
    }

    func setAutoFocus(_ autoFocus: Bool) {
        if autoFocus { changes.insert(.focus) }
    }

    func setMaxLength(_ maxLength: Int32) { self.maxLength = Int(maxLength) }

    func setKeyboardType(_ keyboardType: KeyboardType) {
        self.keyboardType = switch keyboardType {
        case .default: .default
        case .number: .numberPad
        case .decimal: .decimalPad
        case .email: .emailAddress
        case .phone: .phonePad
        case .url: .URL
        }
        changes.insert(.behavior)
    }

    func setReturnKey(_ returnKey: ReturnKey) {
        self.returnKey = switch returnKey {
        case .default: .default
        case .done: .done
        case .go: .go
        case .next: .next
        case .search: .search
        case .send: .send
        }
        changes.insert(.behavior)
    }

    func setAutoCapitalize(_ autoCapitalize: AutoCapitalize) {
        capitalization = switch autoCapitalize {
        case .sentences: .sentences
        case .none: .none
        case .words: .words
        case .characters: .allCharacters
        }
        changes.insert(.behavior)
    }

    // `.default` leaves the choice to UIKit, which turns both off for URLs and e-mail addresses.
    func setAutocorrect(_ autocorrect: Bool) {
        autocorrection = autocorrect ? .default : .no
        changes.insert(.behavior)
    }

    func setSpellCheck(_ spellCheck: Bool) {
        spellChecking = spellCheck ? .default : .no
        changes.insert(.behavior)
    }

    func setColor(_ color: UIColor) {
        self.color = color
        changes.insert(.style)
    }

    func setFontFamily(_ family: String?) {
        typography.family = family
        changes.insert(.style)
    }

    func setFontSize(_ size: Double) {
        typography.size = size
        changes.insert(.style)
    }

    func setFontWeight(_ weight: Int32) {
        typography.weight = weight
        changes.insert(.style)
    }

    func setFontStyle(_ style: FontStyle) {
        typography.style = style
        changes.insert(.style)
    }

    func setLineHeight(_ height: Double?) {
        typography.lineHeight = height.map { CGFloat($0) }
        changes.insert(.style)
    }

    func setLetterSpacing(_ spacing: Double) {
        typography.letterSpacing = spacing
        changes.insert(.style)
    }

    func setTextAlign(_ align: TextAlign) {
        self.align = align
        changes.insert(.style)
    }

    func setDirection(_: Direction) {}

    func propsApplied() {
        if multiline ? area == nil : field == nil { createControl() }
        let changes = self.changes
        self.changes = []
        if changes.contains(.style) { applyStyle() }
        if changes.contains(.placeholder) { applyPlaceholder() }
        if changes.contains(.behavior) { applyBehavior() }
        if changes.contains(.focus) {
            // The view is not in a window yet.
            DispatchQueue.main.async { [weak self] in self?.focus() }
        }
    }

    private var control: UIView? { field ?? area }

    private func createControl() {
        let hadFocus = control?.isFirstResponder ?? false
        field?.delegate = nil
        area?.delegate = nil
        control?.removeFromSuperview()
        field = nil
        area = nil
        if multiline {
            let area = UITextView()
            area.textContainerInset = .zero
            area.textContainer.lineFragmentPadding = 0
            area.contentInsetAdjustmentBehavior = .never
            area.delegate = self
            self.area = area
        } else {
            let field = UITextField()
            field.addTarget(self, action: #selector(fieldChanged), for: .editingChanged)
            field.addTarget(self, action: #selector(fieldSubmitted), for: .editingDidEndOnExit)
            field.delegate = self
            self.field = field
        }
        guard let control else { return }
        control.backgroundColor = .clear
        control.frame = container.bounds
        control.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        container.addSubview(control)
        showText()
        changes.formUnion([.placeholder, .style, .behavior])
        if hadFocus { focus() }
    }

    private var shownText: String { field?.text ?? area?.text ?? "" }

    /// Setting the same text again would move the caret to its end.
    private func showText() {
        guard shownText != text else { return }
        field?.text = text
        if let area {
            area.text = text
            applyStyle()
        }
    }

    private func applyPlaceholder() {
        field?.attributedPlaceholder = NSAttributedString(
            string: placeholder,
            attributes: [.foregroundColor: placeholderColor]
        )
    }

    private func applyStyle() {
        // UIKit draws the caret and the selection in one color.
        control?.tintColor = selectionColor ?? caretColor
        let alignment = NSTextAlignment(align)
        let font = typography.font
        var attributes = typography.attributes(font: font, alignment: alignment)
        attributes[.foregroundColor] = color
        if let field {
            field.textColor = color
            field.font = font
            field.defaultTextAttributes = attributes
            field.textAlignment = alignment
        }
        if let area {
            let selection = area.selectedRange
            area.textColor = color
            area.font = font
            let all = NSRange(location: 0, length: area.textStorage.length)
            area.textStorage.addAttributes(attributes, range: all)
            area.typingAttributes = attributes
            area.selectedRange = selection
            area.textAlignment = alignment
        }
    }

    private func applyBehavior() {
        if let field {
            field.isSecureTextEntry = secure
            field.isEnabled = editable
            field.keyboardType = keyboardType
            field.returnKeyType = returnKey
            field.autocapitalizationType = capitalization
            field.autocorrectionType = autocorrection
            field.spellCheckingType = spellChecking
        }
        if let area {
            area.isEditable = editable
            area.keyboardType = keyboardType
            area.returnKeyType = returnKey
            area.autocapitalizationType = capitalization
            area.autocorrectionType = autocorrection
            area.spellCheckingType = spellChecking
        }
        // A keyboard that is already up keeps the old settings otherwise.
        if let control, control.isFirstResponder { control.reloadInputViews() }
    }

    func focus() { control?.becomeFirstResponder() }

    func blur() { control?.resignFirstResponder() }

    func clear() {
        setText("")
        edited("")
    }

    private func userEdited() {
        text = shownText
        edited(text)
    }

    private func endedEditing() {
        blurred()
        committed(shownText)
    }

    private func allows(_ replacement: String, in range: NSRange) -> Bool {
        if maxLength <= 0 { return true }
        let edited = (shownText as NSString).replacingCharacters(in: range, with: replacement)
        return edited.count <= maxLength
    }

    @objc private func fieldChanged() { userEdited() }

    @objc private func fieldSubmitted() {
        submitted(shownText)
        committed(shownText)
    }
}

extension InputView: UITextFieldDelegate {
    func textFieldDidBeginEditing(_: UITextField) { focused() }

    func textFieldDidEndEditing(_: UITextField) { endedEditing() }

    func textField(
        _: UITextField, shouldChangeCharactersIn range: NSRange, replacementString text: String
    ) -> Bool {
        allows(text, in: range)
    }
}

extension InputView: UITextViewDelegate {
    func textViewDidBeginEditing(_: UITextView) { focused() }

    func textViewDidEndEditing(_: UITextView) { endedEditing() }

    func textViewDidChange(_: UITextView) { userEdited() }

    func textView(
        _: UITextView, shouldChangeTextIn range: NSRange, replacementText text: String
    ) -> Bool {
        allows(text, in: range)
    }
}

private final class ContainerView: UIView {
    var onLeavingWindow: () -> Void = {}

    override func willMove(toWindow window: UIWindow?) {
        super.willMove(toWindow: window)
        if window == nil { onLeavingWindow() }
    }
}
#endif
