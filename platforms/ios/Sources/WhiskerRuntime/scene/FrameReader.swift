#if canImport(UIKit)
import UIKit
#else
import AppKit
#endif
import WhiskerModule

/// Reads the buffer that `frame_bytes.rs` writes.
struct FrameReader {
    private let bytes: UnsafeRawBufferPointer
    private var offset = 0

    init(_ bytes: UnsafeRawBufferPointer) { self.bytes = bytes }

    var isAtEnd: Bool { offset == bytes.count }

    private mutating func read<T: FixedWidthInteger>() -> T {
        defer { offset += MemoryLayout<T>.size }
        return T(littleEndian: bytes.loadUnaligned(fromByteOffset: offset, as: T.self))
    }

    mutating func bool() -> Bool { (read() as UInt8) != 0 }
    mutating func u32() -> UInt32 { read() }
    mutating func i32() -> Int32 { read() }
    mutating func u64() -> UInt64 { read() }
    mutating func f32() -> Float { Float(bitPattern: read()) }
    mutating func points() -> CGFloat { CGFloat(f32()) }

    /// Everything that was not read yet.
    mutating func rest() -> UnsafeRawBufferPointer {
        defer { offset = bytes.count }
        return UnsafeRawBufferPointer(rebasing: bytes[offset...])
    }

    private mutating func slice(_ length: Int) -> UnsafeRawBufferPointer {
        defer { offset += length }
        return UnsafeRawBufferPointer(rebasing: bytes[offset..<offset + length])
    }

    mutating func text() -> String {
        let length = Int(u32())
        return String(decoding: slice(length), as: UTF8.self)
    }

    mutating func list<T>(_ item: (inout FrameReader) -> T) -> [T] {
        let count = Int(u32())
        var items: [T] = []
        items.reserveCapacity(count)
        for _ in 0..<count { items.append(item(&self)) }
        return items
    }

    mutating func optional<T>(_ value: (inout FrameReader) -> T) -> T? {
        bool() ? value(&self) : nil
    }

    private mutating func four<T>(_ item: (inout FrameReader) -> T) -> [T] {
        [item(&self), item(&self), item(&self), item(&self)]
    }

    mutating func rect() -> CGRect {
        CGRect(x: points(), y: points(), width: points(), height: points())
    }

    mutating func length() -> WhiskerMobileLengthPercentage {
        WhiskerMobileLengthPercentage(length: f32(), fraction: f32())
    }

    mutating func color() -> WhiskerPlatformColor {
        guard bool() else { return namedPaintColor(text()) }
        let value = u32()
        let channel = { (shift: UInt32) in CGFloat(value >> shift & 0xff) / 255 }
        return WhiskerPlatformColor(
            red: channel(16), green: channel(8), blue: channel(0), alpha: points())
    }

    mutating func boxPaint() -> HostBoxPaint {
        HostBoxPaint(
            background: color(),
            widths: four { $0.length() },
            colors: four { $0.color() },
            styles: four { $0.u32() },
            radiiHorizontal: four { $0.length() },
            radiiVertical: four { $0.length() }
        )
    }

    mutating func boxShadow() -> HostBoxShadow {
        HostBoxShadow(
            offset: CGSize(width: points(), height: points()),
            blurRadius: points(),
            spreadRadius: points(),
            color: color(),
            inset: bool()
        )
    }

    private mutating func stops() -> [HostLinearGradientStop] {
        list { HostLinearGradientStop(color: $0.color(), position: $0.length()) }
    }

    /// Returns `nil` when the store no longer has the image of the layer.
    mutating func backgroundLayer(_ resources: HostResourceStore) -> HostBackgroundLayer? {
        let image: HostBackgroundImage?
        var intrinsicSize: CGSize?
        switch u32() {
        case UInt32(WHISKER_BACKGROUND_RESOURCE):
            let raster = resources.rasterResource(id: u64())
            image = raster.map { .raster($0.image) }
            intrinsicSize = raster?.intrinsicSize
        case UInt32(WHISKER_BACKGROUND_LINEAR):
            image = .linear(HostLinearGradient(angleDegrees: points(), stops: stops()))
        case UInt32(WHISKER_BACKGROUND_RADIAL):
            image = .radial(HostRadialGradient(
                centerX: length(), centerY: length(), radiusX: length(), radiusY: length(),
                stops: stops()
            ))
        case UInt32(WHISKER_BACKGROUND_CONIC):
            image = .conic(HostConicGradient(
                fromDegrees: points(), centerX: length(), centerY: length(), stops: stops()))
        case let kind: preconditionFailure("unknown background image \(kind)")
        }
        let positionX = length()
        let positionY = length()
        let sizeKind: HostBackgroundSize = switch u32() {
        case UInt32(WHISKER_BACKGROUND_SIZE_COVER): .cover
        case UInt32(WHISKER_BACKGROUND_SIZE_CONTAIN): .contain
        case UInt32(WHISKER_BACKGROUND_SIZE_EXPLICIT): .explicit
        default: .auto
        }
        let geometry = HostBackgroundGeometry(
            positionX: positionX,
            positionY: positionY,
            sizeWidth: optional { $0.length() },
            sizeHeight: optional { $0.length() },
            repeatX: hostBackgroundRepeat(u32()),
            repeatY: hostBackgroundRepeat(u32()),
            origin: hostBackgroundBox(u32()),
            clip: hostBackgroundBox(u32()),
            sizeKind: sizeKind,
            intrinsicSize: intrinsicSize
        )
        return image.map { HostBackgroundLayer(image: $0, geometry: geometry) }
    }

    mutating func clipPath() -> HostClipPath {
        let box: HostClipReferenceBox = switch u32() {
        case UInt32(WHISKER_BACKGROUND_BOX_PADDING): .padding
        case UInt32(WHISKER_BACKGROUND_BOX_CONTENT): .content
        default: .border
        }
        switch u32() {
        case UInt32(WHISKER_CLIP_SHAPE_INSET):
            return .inset(HostInsetClipPath(
                referenceBox: box,
                edges: four { $0.length() },
                radiiHorizontal: four { $0.length() },
                radiiVertical: four { $0.length() }
            ))
        case UInt32(WHISKER_CLIP_SHAPE_CIRCLE):
            return .circle(HostCircleClipPath(
                referenceBox: box, radius: length(), centerX: length(), centerY: length()))
        case UInt32(WHISKER_CLIP_SHAPE_ELLIPSE):
            return .ellipse(HostEllipseClipPath(
                referenceBox: box, radiusX: length(), radiusY: length(),
                centerX: length(), centerY: length()
            ))
        case UInt32(WHISKER_CLIP_SHAPE_PATH):
            return .path(HostPathClipPath(
                referenceBox: box,
                evenOdd: bool(),
                commands: list { reader in
                    let kind = reader.u32()
                    let lengths = switch kind {
                    case UInt32(WHISKER_PATH_MOVE_TO), UInt32(WHISKER_PATH_LINE_TO): 2
                    case UInt32(WHISKER_PATH_QUADRATIC_TO): 4
                    case UInt32(WHISKER_PATH_CUBIC_TO): 6
                    default: 0
                    }
                    return HostPathCommand(
                        kind: kind, points: (0..<lengths).map { _ in reader.length() })
                }
            ))
        case let shape: preconditionFailure("unknown clip shape \(shape)")
        }
    }

    private mutating func fontTag() -> String { String(decoding: slice(4), as: UTF8.self) }

    /// What `OP_TEXT` and `OP_TEXT_STYLE` both hold.
    private struct Style {
        let fontFamilies: [String]
        let fontSize: CGFloat
        let fontWeight: Int
        let fontStyle: WhiskerTextFontStyle
        let lineHeight: CGFloat?
        let letterSpacing: CGFloat
        let fontFeatures: [WhiskerFontFeature]
        let fontVariations: [WhiskerFontVariation]
        let fontOpticalSizing: WhiskerFontOpticalSizing
        let direction: WhiskerTextDirection
        let alignment: WhiskerTextAlignment
        let color: WhiskerPlatformColor
        let decoration: WhiskerTextDecoration?
        let shadow: WhiskerTextShadow?

        init(_ reader: inout FrameReader) {
            fontFamilies = reader.list { $0.text() }
            fontSize = reader.points()
            fontWeight = Int(reader.u32())
            fontStyle = switch reader.u32() {
            case 0: .normal
            case 1: .italic
            default: .oblique
            }
            let lineHeight = reader.points()
            self.lineHeight = lineHeight > 0 ? lineHeight : nil
            letterSpacing = reader.points()
            fontFeatures = reader.list { WhiskerFontFeature(tag: $0.fontTag(), value: $0.u32()) }
            fontVariations = reader.list {
                WhiskerFontVariation(tag: $0.fontTag(), value: $0.points())
            }
            fontOpticalSizing = reader.bool() ? .auto : .none
            direction = switch reader.u32() {
            case 0: .auto
            case 1: .leftToRight
            default: .rightToLeft
            }
            alignment = switch reader.u32() {
            case 0: .start
            case 1: .end
            case 2: .left
            case 3: .right
            default: .center
            }
            color = reader.color()
            let lines = reader.u32()
            decoration = lines == 0 ? nil : WhiskerTextDecoration(
                line: lines & 1 != 0 ? .underline : .lineThrough,
                style: {
                    switch reader.u32() {
                    case 0: .solid
                    case 1: .double
                    case 2: .dotted
                    case 3: .dashed
                    default: .wavy
                    }
                }(),
                color: reader.color()
            )
            shadow = reader.optional {
                WhiskerTextShadow(
                    offset: CGSize(width: $0.points(), height: $0.points()),
                    blurRadius: $0.points(),
                    color: $0.color()
                )
            }
        }
    }

    mutating func textContent() -> WhiskerTextContent {
        let value = text()
        let style = Style(&self)
        let wrap = bool()
        let wordBreak: WhiskerTextWordBreak = switch u32() {
        case 0: .normal
        case 1: .breakAll
        default: .keepAll
        }
        let overflow: WhiskerTextOverflow = bool() ? .ellipsis : .clip
        let maxLines = Int(u32())
        let indent = WhiskerTextIndent(logicalPixels: points(), percentage: points())
        let prepared = u64()
        let paragraph = optional { reader in
            do {
                return try WhiskerParagraph(value: reader.value(), text: value)
            } catch {
                preconditionFailure("invalid paragraph: \(error)")
            }
        }
        return content(
            value, style, paragraph: paragraph, prepared: prepared, indent: indent, wrap: wrap,
            wordBreak: wordBreak, maxLines: maxLines, overflow: overflow
        )
    }

    mutating func textStyle() -> WhiskerTextStyle {
        WhiskerTextStyle(content: content("", Style(&self)))
    }

    private func content(
        _ value: String,
        _ style: Style,
        paragraph: WhiskerParagraph? = nil,
        prepared: UInt64 = 0,
        indent: WhiskerTextIndent = WhiskerTextIndent(),
        wrap: Bool = true,
        wordBreak: WhiskerTextWordBreak = .normal,
        maxLines: Int = 0,
        overflow: WhiskerTextOverflow = .clip
    ) -> WhiskerTextContent {
        WhiskerTextContent(
            value: value,
            paragraph: paragraph,
            preparedContent: prepared,
            fontFamilies: style.fontFamilies,
            fontSize: style.fontSize,
            fontWeight: style.fontWeight,
            fontStyle: style.fontStyle,
            lineHeight: style.lineHeight,
            letterSpacing: style.letterSpacing,
            fontFeatures: style.fontFeatures,
            fontVariations: style.fontVariations,
            fontOpticalSizing: style.fontOpticalSizing,
            color: style.color,
            direction: style.direction,
            alignment: style.alignment,
            indent: indent,
            wrap: wrap,
            wordBreak: wordBreak,
            maxLines: maxLines,
            overflow: overflow,
            decoration: style.decoration,
            shadow: style.shadow
        )
    }

    mutating func accessibility() -> HostAccessibility {
        HostAccessibility(
            label: optional { $0.text() },
            hint: optional { $0.text() },
            role: optional { $0.text() },
            identifier: optional { $0.text() },
            hidden: bool(),
            modal: bool(),
            disabled: optional { $0.bool() },
            selected: optional { $0.bool() },
            checked: optional { $0.text() },
            expanded: optional { $0.bool() }
        )
    }

    mutating func value() -> WhiskerValue {
        offset += 4
        return tagged()
    }

    private mutating func tagged() -> WhiskerValue {
        switch read() as UInt8 {
        case 0: return .null
        case 1: return .bool(bool())
        case 2: return .int(read())
        case 3: return .float(Double(bitPattern: read()))
        case 4: return .string(text())
        case 5:
            let length = Int(u32())
            return .bytes(Data(slice(length)))
        case 6: return .array(list { $0.tagged() })
        case 7:
            let count = Int(u32())
            var fields: [String: WhiskerValue] = [:]
            fields.reserveCapacity(count)
            for _ in 0..<count {
                let key = text()
                fields[key] = tagged()
            }
            return .map(fields)
        case 8: return .error(text())
        case let tag: preconditionFailure("unknown value \(tag)")
        }
    }
}

/// How assistive technology sees a node.
struct HostAccessibility {
    var label: String?
    var hint: String?
    var role: String?
    var identifier: String?
    var hidden = false
    var modal = false
    var disabled: Bool?
    var selected: Bool?
    var checked: String?
    var expanded: Bool?

    var hasSemantics: Bool {
        label != nil || hint != nil || role != nil || disabled != nil || selected != nil
            || checked != nil || expanded != nil
    }
}

extension HostAccessibility {
    init?(_ raw: WhiskerValue) {
        guard case .map(let value) = raw else { return nil }
        let state: [String: WhiskerValue]
        if case .map(let map) = value["state"] { state = map } else { state = [:] }
        self.init(
            label: value["label"]?.asString,
            hint: value["hint"]?.asString,
            role: value["role"]?.asString,
            identifier: value["identifier"]?.asString,
            hidden: value["hidden"]?.asBool ?? false,
            modal: value["modal"]?.asBool ?? false,
            disabled: state["disabled"]?.asBool,
            selected: state["selected"]?.asBool,
            checked: state["checked"]?.asString,
            expanded: state["expanded"]?.asBool
        )
    }
}
