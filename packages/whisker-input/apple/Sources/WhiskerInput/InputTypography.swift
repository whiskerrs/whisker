#if canImport(UIKit)
import UIKit
typealias InputFont = UIFont
#else
import AppKit
typealias InputFont = NSFont
#endif
import WhiskerModule

/// The text style of a field.
struct InputTypography {
    var family: String?
    var size: CGFloat = 14
    var weight: Int32 = 400
    var style = FontStyle.normal
    var lineHeight: CGFloat?
    var letterSpacing: CGFloat = 0

    var font: InputFont {
        let base = family.flatMap { InputFont(name: $0, size: size) }
            ?? InputFont.systemFont(ofSize: size, weight: systemWeight)
        if style == .normal { return base }
        #if canImport(UIKit)
        let italic = base.fontDescriptor.withSymbolicTraits(.traitItalic)
        #else
        let italic: NSFontDescriptor? = base.fontDescriptor.withSymbolicTraits(.italic)
        #endif
        return italic.flatMap { InputFont(descriptor: $0, size: size) } ?? base
    }

    func attributes(
        font: InputFont,
        alignment: NSTextAlignment = .natural
    ) -> [NSAttributedString.Key: Any] {
        let paragraph = NSMutableParagraphStyle()
        paragraph.alignment = alignment
        paragraph.lineBreakMode = .byWordWrapping
        if let lineHeight {
            paragraph.minimumLineHeight = lineHeight
            paragraph.maximumLineHeight = lineHeight
        }
        return [.font: font, .kern: letterSpacing, .paragraphStyle: paragraph]
    }

    private var systemWeight: InputFont.Weight {
        switch weight {
        case ...150: .ultraLight
        case ...250: .thin
        case ...350: .light
        case ...450: .regular
        case ...550: .medium
        case ...650: .semibold
        case ...750: .bold
        case ...850: .heavy
        default: .black
        }
    }

    func measure(_ content: InputContent, in space: MeasureSpace) -> CGSize {
        let multiline = content.multiline
        let text = multiline ? content.text : content.text.replacingOccurrences(of: "\n", with: " ")
        let font = self.font
        let attributes = self.attributes(font: font)
        let unbounded = CGSize(
            width: CGFloat.greatestFiniteMagnitude, height: CGFloat.greatestFiniteMagnitude)
        // Text that starts at the right cannot be placed in a container without a width.
        let width = (multiline ? space.maxWidth : nil) ?? (text as NSString).boundingRect(
            with: unbounded,
            options: [.usesLineFragmentOrigin, .usesFontLeading],
            attributes: attributes,
            context: nil
        ).width.rounded(.up)
        let storage = NSTextStorage(string: text, attributes: attributes)
        let layout = NSLayoutManager()
        let container = NSTextContainer(size: CGSize(width: max(1, width), height: unbounded.height))
        container.lineFragmentPadding = 0
        container.maximumNumberOfLines = multiline ? 0 : 1
        layout.addTextContainer(container)
        storage.addLayoutManager(layout)
        layout.ensureLayout(for: container)
        let used = layout.usedRect(for: container)
        #if canImport(UIKit)
        let line = lineHeight ?? font.lineHeight
        #else
        let line = lineHeight ?? layout.defaultLineHeight(for: font)
        #endif
        return CGSize(
            width: used.width,
            height: max(line, used.maxY, layout.extraLineFragmentRect.maxY)
        )
    }
}

extension InputView {
    static func measure(
        _ content: InputContent,
        _ fontFamily: String?,
        _ fontSize: Double,
        _ fontWeight: Int32,
        _ fontStyle: FontStyle,
        _ lineHeight: Double?,
        _ letterSpacing: Double,
        _ space: MeasureSpace
    ) -> CGSize {
        let typography = InputTypography(
            family: fontFamily,
            size: fontSize,
            weight: fontWeight,
            style: fontStyle,
            lineHeight: lineHeight.map { CGFloat($0) },
            letterSpacing: letterSpacing
        )
        return typography.measure(content, in: space)
    }
}

extension NSTextAlignment {
    init(_ align: TextAlign) {
        switch align {
        case .left: self = .left
        case .right: self = .right
        case .center: self = .center
        case .start, .end: self = .natural
        }
    }
}
