import Foundation
#if canImport(UIKit)
import UIKit
typealias SvgColor = UIColor
private let defaultTint = UIColor.label
#else
import AppKit
typealias SvgColor = NSColor
private let defaultTint = NSColor.labelColor
#endif
import WhiskerModule

final class SvgView: SvgViewSpec {
    private let drawing = DrawingView()

    #if canImport(UIKit)
    var view: UIView { drawing }
    #else
    var view: NSView { drawing }
    #endif

    init(context: ViewContext) {
        super.init()
        #if canImport(UIKit)
        drawing.backgroundColor = .clear
        // The default scales what was drawn at the first size, which is zero in a hidden branch (#306).
        drawing.contentMode = .redraw
        #endif
    }

    func setDisplayList(_ displayList: UnsafeRawBufferPointer) {
        drawing.displayList = Data(displayList)
    }

    func setColor(_ color: String) {
        drawing.tint = parseCssColor(color)
    }
}

#if canImport(UIKit)
private final class DrawingView: UIView {

    var displayList = Data() {
        didSet { if displayList != oldValue { setNeedsDisplay() } }
    }

    /// `.label` puts an unstyled `<Svg>` on the system's primary text colour.
    var tint: SvgColor = defaultTint {
        didSet { if !tint.isEqual(oldValue) { setNeedsDisplay() } }
    }

    /// The size the current raster was laid out at.
    private var rasterSize: CGSize?

    override func layoutSubviews() {
        super.layoutSubviews()
        // A display:none branch is first laid out at zero size, so the raster must redraw at real bounds (#306).
        // Layout passes that keep the size (an ancestor moving or re-laying out) reuse the raster.
        guard rasterSize != bounds.size else { return }
        rasterSize = bounds.size
        setNeedsDisplay()
    }

    override func draw(_ rect: CGRect) {
        guard let ctx = UIGraphicsGetCurrentContext() else { return }
        drawDisplayList(displayList, into: ctx, tint: tint, size: bounds.size)
    }
}
#else
private final class DrawingView: NSView {

    var displayList = Data() {
        didSet { needsDisplay = true }
    }

    var tint: SvgColor = defaultTint {
        didSet { needsDisplay = true }
    }

    // The display list is authored top-down like UIKit.
    override var isFlipped: Bool { true }

    override func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        needsDisplay = true
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let ctx = NSGraphicsContext.current?.cgContext else { return }
        drawDisplayList(displayList, into: ctx, tint: tint, size: bounds.size)
    }
}
#endif

private func drawDisplayList(_ bytes: Data, into ctx: CGContext, tint: SvgColor, size: CGSize) {
    if bytes.isEmpty { return }
    var visitor = CGContextVisitor(context: ctx, tintColor: tint.cgColor, viewSize: size)
    do {
        try dlReplay(bytes, into: &visitor)
    } catch {
        // Draw nothing: the Rust producer guarantees well-formed bytes, so a failure is a Whisker bug, not a reason to crash.
        #if DEBUG
        NSLog("[WhiskerSvg] replay failed: \(error)")
        #endif
    }
}

/// Best-effort CSS colour parser. Supports `#RGB`, `#RRGGBB`,
/// `#RRGGBBAA`, `rgb(…)`, `rgba(…)`, and the small set of named colours
/// the Rust compiler accepts. An unparseable value falls back to `.label`.
private func parseCssColor(_ raw: String) -> SvgColor {
    let s = raw.trimmingCharacters(in: .whitespacesAndNewlines)
    if s.hasPrefix("#") {
        let hex = String(s.dropFirst())
        if hex.count == 3 || hex.count == 6 || hex.count == 8 {
            if let n = UInt32(hex, radix: 16) {
                switch hex.count {
                case 3:
                    let r = (n >> 8) & 0xF
                    let g = (n >> 4) & 0xF
                    let b = n & 0xF
                    return SvgColor(
                        red: CGFloat(r * 16 + r) / 255.0,
                        green: CGFloat(g * 16 + g) / 255.0,
                        blue: CGFloat(b * 16 + b) / 255.0,
                        alpha: 1.0
                    )
                case 6:
                    let r = (n >> 16) & 0xFF
                    let g = (n >> 8) & 0xFF
                    let b = n & 0xFF
                    return SvgColor(
                        red: CGFloat(r) / 255.0,
                        green: CGFloat(g) / 255.0,
                        blue: CGFloat(b) / 255.0,
                        alpha: 1.0
                    )
                case 8:
                    let r = (n >> 24) & 0xFF
                    let g = (n >> 16) & 0xFF
                    let b = (n >> 8) & 0xFF
                    let a = n & 0xFF
                    return SvgColor(
                        red: CGFloat(r) / 255.0,
                        green: CGFloat(g) / 255.0,
                        blue: CGFloat(b) / 255.0,
                        alpha: CGFloat(a) / 255.0
                    )
                default: break
                }
            }
        }
    }
    if let c = parseRgbFunction(s) {
        return c
    }
    switch s.lowercased() {
    case "black": return .black
    case "white": return .white
    case "red": return .red
    case "green": return SvgColor(red: 0, green: 128.0 / 255, blue: 0, alpha: 1)
    case "blue": return .blue
    case "transparent": return .clear
    default: return defaultTint
    }
}

/// Parses `rgb(r, g, b)` / `rgba(r, g, b, a)`, which is what
/// `whisker-css`'s `Color::to_css_string()` emits for every
/// non-hex-literal, non-named colour. Without this branch they fall
/// through to `.label` and the app's colour is silently replaced by the
/// OS semantic one.
private func parseRgbFunction(_ s: String) -> SvgColor? {
    let isRgba = s.hasPrefix("rgba(")
    guard isRgba || s.hasPrefix("rgb(") else { return nil }
    guard s.hasSuffix(")") else { return nil }
    let inner = s.dropFirst(isRgba ? 5 : 4).dropLast()
    let parts = inner.split(separator: ",").map {
        $0.trimmingCharacters(in: .whitespaces)
    }
    guard parts.count == (isRgba ? 4 : 3),
        let r = Double(parts[0]), let g = Double(parts[1]), let b = Double(parts[2])
    else { return nil }
    let a = isRgba ? (Double(parts[3]) ?? 1.0) : 1.0
    return SvgColor(
        red: CGFloat(r) / 255.0,
        green: CGFloat(g) / 255.0,
        blue: CGFloat(b) / 255.0,
        alpha: CGFloat(a)
    )
}
