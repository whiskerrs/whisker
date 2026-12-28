#if !canImport(UIKit) && canImport(AppKit)
import AppKit
import WhiskerModule

final class InputView: InputViewSpec {
    private let container = InputContainerView()
    var view: NSView { container }

    /// One of the two exists after the first `propsApplied`.
    private var field: NSTextField?
    private var area: NSTextView?

    private var text = ""
    private var placeholder = ""
    private var placeholderColor = NSColor.placeholderTextColor
    private var caretColor: NSColor?
    private var selectionColor: NSColor?
    private var multiline = false
    private var secure = false
    private var editable = true
    private var maxLength = 0
    private var autocorrect = true
    private var spellCheck = true
    private var color = NSColor.labelColor
    private var typography = InputTypography()
    private var align = TextAlign.start
    /// Set while the text changes from here, which AppKit reports like typing.
    private var writing = false

    private struct Changes: OptionSet {
        let rawValue: Int
        static let control = Changes(rawValue: 1)
        static let style = Changes(rawValue: 2)
        static let behavior = Changes(rawValue: 4)
        static let focus = Changes(rawValue: 8)
    }
    private var changes: Changes = .control

    init(context: ViewContext) {
        super.init()
        container.onLayout = { [weak self] in self?.layoutField() }
    }

    func setText(_ text: String) {
        self.text = text
        showText()
    }

    func setPlaceholder(_ placeholder: String) {
        self.placeholder = placeholder
        changes.insert(.style)
    }

    func setPlaceholderColor(_ color: String) {
        placeholderColor = .css(color) ?? .placeholderTextColor
        changes.insert(.style)
    }

    func setCaretColor(_ color: String) {
        caretColor = .css(color)
        changes.insert(.style)
    }

    func setSelectionColor(_ color: String) {
        selectionColor = .css(color)
        changes.insert(.style)
    }

    func setMultiline(_ multiline: Bool) {
        if multiline != self.multiline { changes.insert(.control) }
        self.multiline = multiline
    }

    func setSecure(_ secure: Bool) {
        if secure != self.secure, !multiline { changes.insert(.control) }
        self.secure = secure
    }

    func setEditable(_ editable: Bool) {
        self.editable = editable
        changes.insert(.behavior)
    }

    func setAutoFocus(_ autoFocus: Bool) {
        if autoFocus { changes.insert(.focus) }
    }

    func setMaxLength(_ maxLength: Int32) { self.maxLength = Int(maxLength) }

    // A Mac has no on-screen keyboard.
    func setKeyboardType(_: KeyboardType) {}
    func setReturnKey(_: ReturnKey) {}
    func setAutoCapitalize(_: AutoCapitalize) {}

    func setAutocorrect(_ autocorrect: Bool) {
        self.autocorrect = autocorrect
        changes.insert(.behavior)
    }

    func setSpellCheck(_ spellCheck: Bool) {
        self.spellCheck = spellCheck
        changes.insert(.behavior)
    }

    func setColor(_ color: NSColor) {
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
        if changes.contains(.control) { createControl() }
        let changes = self.changes
        self.changes = []
        if changes.contains(.style) { applyStyle() }
        if changes.contains(.behavior) { applyBehavior() }
        if changes.contains(.focus) {
            // The view is not in a window yet.
            DispatchQueue.main.async { [weak self] in self?.focus() }
        }
    }

    private func createControl() {
        let hadFocus = hasFocus
        field?.delegate = nil
        area?.delegate = nil
        container.subviews.forEach { $0.removeFromSuperview() }
        field = nil
        area = nil
        if multiline {
            let area = InputTextView()
            area.autoresizingMask = [.width]
            area.isVerticallyResizable = true
            area.maxSize = NSSize(
                width: CGFloat.greatestFiniteMagnitude, height: .greatestFiniteMagnitude)
            area.textContainer?.widthTracksTextView = true
            area.textContainer?.lineFragmentPadding = 0
            area.textContainerInset = .zero
            area.drawsBackground = false
            area.isRichText = false
            area.allowsUndo = true
            area.onFocus = { [weak self] in self?.focused() }
            area.onBlur = { [weak self] in self?.endedEditing() }
            area.onSubmit = { [weak self] in self?.submit() }
            area.delegate = self
            let scroll = NSScrollView()
            scroll.drawsBackground = false
            scroll.hasVerticalScroller = false
            scroll.autohidesScrollers = true
            scroll.borderType = .noBorder
            scroll.frame = container.bounds
            scroll.autoresizingMask = [.width, .height]
            scroll.documentView = area
            container.addSubview(scroll)
            self.area = area
        } else {
            let field: NSTextField & InputFieldEvents = secure ? InputSecureField() : InputField()
            field.onFocus = { [weak self] in self?.focused() }
            field.onBlur = { [weak self] in self?.endedEditing() }
            field.isBordered = false
            field.isBezeled = false
            field.drawsBackground = false
            field.focusRingType = .none
            field.usesSingleLineMode = true
            field.cell?.wraps = false
            field.cell?.isScrollable = true
            field.delegate = self
            container.addSubview(field)
            self.field = field
        }
        showText()
        container.needsLayout = true
        changes.formUnion([.style, .behavior])
        if hadFocus { focus() }
    }

    private func layoutField() {
        guard let field else { return }
        let bounds = container.bounds
        let height = min(bounds.height, field.intrinsicContentSize.height)
        field.frame = NSRect(
            x: 0, y: ((bounds.height - height) / 2).rounded(), width: bounds.width, height: height)
    }

    private var shownText: String { field?.stringValue ?? area?.string ?? "" }

    /// Setting the same text again would move the caret to its end.
    private func showText() {
        guard shownText != text else { return }
        writing = true
        field?.stringValue = text
        if let area {
            area.string = text
            applyStyle()
        }
        writing = false
    }

    private func applyStyle() {
        let font = typography.font
        let alignment = NSTextAlignment(align)
        if let field {
            container.needsLayout = true
            field.font = font
            field.textColor = color
            field.alignment = alignment
            field.placeholderAttributedString = NSAttributedString(
                string: placeholder,
                attributes: [.foregroundColor: placeholderColor, .font: font])
            if let editor = field.currentEditor() as? NSTextView { applyCaret(to: editor) }
        }
        if let area {
            var attributes = typography.attributes(font: font, alignment: alignment)
            attributes[.foregroundColor] = color
            area.font = font
            area.textColor = color
            area.alignment = alignment
            let selection = area.selectedRanges
            area.textStorage?.setAttributes(
                attributes, range: NSRange(location: 0, length: area.textStorage?.length ?? 0))
            area.typingAttributes = attributes
            area.selectedRanges = selection
            applyCaret(to: area)
        }
    }

    private func applyCaret(to view: NSTextView) {
        view.insertionPointColor = caretColor ?? color
        if let selectionColor {
            view.selectedTextAttributes = [.backgroundColor: selectionColor]
        }
    }

    private func applyBehavior() {
        field?.isEditable = editable
        field?.isSelectable = true
        if let area {
            area.isEditable = editable
            area.isSelectable = true
            area.isAutomaticSpellingCorrectionEnabled = autocorrect
            area.isContinuousSpellCheckingEnabled = spellCheck
        }
    }

    func focus() {
        guard !hasFocus, let control: NSView = field ?? area,
              container.window?.makeFirstResponder(control) == true
        else { return }
        if let editor = field?.currentEditor() {
            editor.selectedRange = NSRange(location: (editor.string as NSString).length, length: 0)
        }
    }

    func blur() {
        if hasFocus { container.window?.makeFirstResponder(nil) }
    }

    func clear() {
        setText("")
        edited("")
    }

    private var hasFocus: Bool {
        field?.currentEditor() != nil
            || (area.map { container.window?.firstResponder === $0 } ?? false)
    }

    private func endedEditing() {
        blurred()
        committed(shownText)
    }

    private func submit() {
        submitted(shownText)
        committed(shownText)
    }

    private func userEdited() {
        if writing { return }
        var text = shownText
        if maxLength > 0 && text.count > maxLength {
            text = String(text.prefix(maxLength))
            writing = true
            field?.stringValue = text
            area?.string = text
            writing = false
        }
        self.text = text
        edited(text)
    }
}

extension InputView: NSTextFieldDelegate, NSTextViewDelegate {
    func controlTextDidBeginEditing(_ notification: Notification) {
        if let editor = notification.userInfo?["NSFieldEditor"] as? NSTextView {
            applyCaret(to: editor)
        }
    }

    func controlTextDidChange(_ notification: Notification) {
        userEdited()
    }

    func control(
        _ control: NSControl, textView: NSTextView, doCommandBy selector: Selector
    ) -> Bool {
        guard selector == #selector(NSResponder.insertNewline(_:)) else { return false }
        submit()
        return true
    }

    func textDidChange(_ notification: Notification) {
        userEdited()
    }
}

private protocol InputFieldEvents: AnyObject {
    var onFocus: (() -> Void)? { get set }
    var onBlur: (() -> Void)? { get set }
}

// The delegate hears of the focus only at the first key.
private final class InputField: NSTextField, InputFieldEvents {
    var onFocus: (() -> Void)?
    var onBlur: (() -> Void)?

    override func becomeFirstResponder() -> Bool {
        let accepted = super.becomeFirstResponder()
        if accepted { onFocus?() }
        return accepted
    }

    override func textDidEndEditing(_ notification: Notification) {
        super.textDidEndEditing(notification)
        onBlur?()
    }
}

private final class InputSecureField: NSSecureTextField, InputFieldEvents {
    var onFocus: (() -> Void)?
    var onBlur: (() -> Void)?

    override func becomeFirstResponder() -> Bool {
        let accepted = super.becomeFirstResponder()
        if accepted { onFocus?() }
        return accepted
    }

    override func textDidEndEditing(_ notification: Notification) {
        super.textDidEndEditing(notification)
        onBlur?()
    }
}

private final class InputTextView: NSTextView {
    var onFocus: (() -> Void)?
    var onBlur: (() -> Void)?
    var onSubmit: (() -> Void)?

    override func becomeFirstResponder() -> Bool {
        let accepted = super.becomeFirstResponder()
        if accepted { onFocus?() }
        return accepted
    }

    override func resignFirstResponder() -> Bool {
        let accepted = super.resignFirstResponder()
        if accepted { onBlur?() }
        return accepted
    }

    override func keyDown(with event: NSEvent) {
        let isReturn = event.keyCode == 36 || event.keyCode == 76
        if isReturn && event.modifierFlags.contains(.command) {
            onSubmit?()
        } else {
            super.keyDown(with: event)
        }
    }
}

private final class InputContainerView: NSView {
    var onLayout: (() -> Void)?

    override func layout() {
        super.layout()
        onLayout?()
    }
}
#endif
