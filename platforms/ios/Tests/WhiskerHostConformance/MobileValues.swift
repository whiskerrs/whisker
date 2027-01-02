#if canImport(UIKit)
import UIKit
#else
import AppKit
#endif
import WhiskerModule
@testable import WhiskerRuntime

/// A color of a fixture. A frame has its name instead of the channels if there is one.
struct FrameColor {
    var red: UInt8 = 0
    var green: UInt8 = 0
    var blue: UInt8 = 0
    var alpha: Float = 0
    var name: String?

    static let black = FrameColor(alpha: 1)
    static let transparent = FrameColor(name: "transparent")

    var host: WhiskerPlatformColor {
        if let name { return namedPaintColor(name) }
        return WhiskerPlatformColor(
            red: CGFloat(red) / 255,
            green: CGFloat(green) / 255,
            blue: CGFloat(blue) / 255,
            alpha: CGFloat(alpha)
        )
    }
}

/// The sides are in top, right, bottom, left order and the corners start at the top left.
struct FrameBoxPaint {
    var background = FrameColor.transparent
    var widths = four(HostLengthPercentage())
    var colors = four(FrameColor.transparent)
    var styles = four(UInt32(0))
    var radiiHorizontal = four(HostLengthPercentage())
    var radiiVertical = four(HostLengthPercentage())

    var host: HostBoxPaint {
        HostBoxPaint(
            background: background.host,
            widths: widths,
            colors: colors.map(\.host),
            styles: styles,
            radiiHorizontal: radiiHorizontal,
            radiiVertical: radiiVertical
        )
    }

    /// Circular corners.
    mutating func setRadius(_ radius: Float, topLeft: Float? = nil) {
        radiiHorizontal = four(HostLengthPercentage(length: radius))
        radiiHorizontal[0].length = topLeft ?? radius
        radiiVertical = radiiHorizontal
    }
}

func four<T>(_ value: T) -> [T] { [T](repeating: value, count: 4) }

struct FrameLayout {
    let border: CGRect
    let content: CGRect
}

struct FrameBoxShadow {
    let offset: CGSize
    let blurRadius: Float
    let spreadRadius: Float
    let color: FrameColor
    let inset: Bool
}

struct FrameText {
    let value: String
    let fontFamilies: [String]
    let fontSize: Float
    let fontWeight: UInt32
    let fontStyle: UInt32
    let lineHeight: Float
    let letterSpacing: Float
    let color: FrameColor
    let direction: UInt32
    let alignment: UInt32
    let indentLogicalPixels: Float
    let indentPercentage: Float
    let wraps: Bool
    let wordBreak: UInt32
    let maxLines: UInt32
    let hasEllipsis: Bool
    let fontFeatures: [(tag: String, value: UInt32)]
    let fontVariations: [(tag: String, value: Float)]
    let hasOpticalSizing: Bool
    let decorationFlags: UInt32
    let decorationStyle: UInt32
    let decorationColor: FrameColor
    let shadow: (offset: CGSize, blurRadius: Float, color: FrameColor)?
}

struct FrameClipPath {
    let referenceBox: UInt32
    let kind: UInt32
    /// The edges and radii of an inset, or the radii and the center.
    var lengths: [HostLengthPercentage] = []
    var isEvenOdd = false
    var commands: [(kind: UInt32, points: [HostLengthPercentage])] = []
}

struct FrameGradientStop {
    let color: FrameColor
    let position: HostLengthPercentage
}

struct FrameBackgroundLayer {
    enum Image {
        case resource(UInt64)
        case linear(degrees: Float, stops: [FrameGradientStop])
        /// The center and then the radii.
        case radial([HostLengthPercentage], stops: [FrameGradientStop])
        case conic(degrees: Float, center: [HostLengthPercentage], stops: [FrameGradientStop])
    }

    enum Size {
        case auto
        case cover
        case contain
        case explicit(width: HostLengthPercentage?, height: HostLengthPercentage?)
    }

    var image: Image = .resource(0)
    var position = [HostLengthPercentage(), HostLengthPercentage()]
    var size = Size.auto
    var repeatX = UInt32(WHISKER_BACKGROUND_REPEAT)
    var repeatY = UInt32(WHISKER_BACKGROUND_REPEAT)
    var origin = UInt32(WHISKER_BACKGROUND_BOX_PADDING)
    var clip = UInt32(WHISKER_BACKGROUND_BOX_BORDER)
}
