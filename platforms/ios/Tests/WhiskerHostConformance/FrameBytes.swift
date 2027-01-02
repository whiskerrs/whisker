import Foundation
import WhiskerModule
@testable import WhiskerRuntime

extension HostScene {
    func present(
        _ operations: [FrameOperation], base: UInt64? = nil, target: UInt64 = 1, views: [UInt8] = []
    ) {
        frameBytes(operations, base: base, target: target, views: views)
            .withUnsafeBytes { applyFrame($0) }
    }
}

extension WhiskerView {
    func present(_ operations: [FrameOperation], target: UInt64 = 1) {
        frameBytes(operations, base: nil, target: target, views: []).withUnsafeBytes { applyFrame($0) }
    }
}

/// An operation of a frame. `tag` decides which of the values it uses.
struct FrameOperation {
    enum Payload {
        case layout(FrameLayout)
        case paint(FrameBoxPaint)
        case layers([FrameBackgroundLayer])
        case shadows([FrameBoxShadow])
        case clip(FrameClipPath)
        case transform([Float])
        case text(FrameText)
    }

    let tag: UInt32
    let node: UInt64
    let parent: UInt64
    let child: UInt64
    let index: UInt32
    let member: UInt32
    let flags: UInt32
    let integer: Int32
    let scalar: Float
    let wide: UInt64
    let payload: Payload?
}

func operation(
    tag: UInt32,
    node: UInt64 = 1,
    parent: UInt64 = 0,
    child: UInt64 = 0,
    index: UInt32 = 0,
    member: UInt32 = 0,
    flags: UInt32 = 0,
    integer: Int32 = 0,
    scalar: Float = 0,
    wide: UInt64 = 0,
    payload: FrameOperation.Payload? = nil
) -> FrameOperation {
    FrameOperation(
        tag: tag, node: node, parent: parent, child: child, index: index, member: member,
        flags: flags, integer: integer, scalar: scalar, wide: wide, payload: payload)
}

/// Packs a frame of a fixture as `frame_bytes.rs` packs one of Rust. Without `base` it is a snapshot.
private func frameBytes(
    _ operations: [FrameOperation], base: UInt64?, target: UInt64, views: [UInt8]
) -> [UInt8] {
    var frame = FrameBytes()
    frame.u32(UInt32(base == nil ? WHISKER_FRAME_SNAPSHOT : WHISKER_FRAME_DELTA))
    frame.u32(1)
    frame.integer(base ?? 0)
    frame.integer(target)
    var packed = FrameBytes()
    operations.forEach { packed.write($0) }
    frame.u32(UInt32(packed.bytes.count))
    return frame.bytes + packed.bytes + views
}

private struct FrameBytes {
    var bytes: [UInt8] = []

    mutating func integer<T: FixedWidthInteger>(_ value: T) {
        withUnsafeBytes(of: value.littleEndian) { bytes.append(contentsOf: $0) }
    }

    mutating func u32(_ value: UInt32) { integer(value) }
    private mutating func bool(_ value: Bool) { bytes.append(value ? 1 : 0) }
    private mutating func f32(_ value: Float) { integer(value.bitPattern) }

    private mutating func text(_ value: String) {
        u32(UInt32(value.utf8.count))
        bytes.append(contentsOf: value.utf8)
    }

    private mutating func list<T>(_ values: [T], _ write: (inout FrameBytes, T) -> Void) {
        u32(UInt32(values.count))
        values.forEach { write(&self, $0) }
    }

    private mutating func optional<T>(_ value: T?, _ write: (inout FrameBytes, T) -> Void) {
        bool(value != nil)
        if let value { write(&self, value) }
    }

    private mutating func rect(_ value: CGRect) {
        [value.minX, value.minY, value.width, value.height].forEach { f32(Float($0)) }
    }

    private mutating func length(_ value: HostLengthPercentage) {
        f32(value.length)
        f32(value.fraction)
    }

    private mutating func lengths(_ values: [HostLengthPercentage]) {
        values.forEach { length($0) }
    }

    private mutating func color(_ value: FrameColor) {
        bool(value.name == nil)
        if let name = value.name { return text(name) }
        u32(UInt32(value.red) << 16 | UInt32(value.green) << 8 | UInt32(value.blue))
        f32(value.alpha)
    }

    private mutating func stops(_ values: [FrameGradientStop]) {
        list(values) {
            $0.color($1.color)
            $0.length($1.position)
        }
    }

    private mutating func layer(_ value: FrameBackgroundLayer) {
        switch value.image {
        case let .resource(id):
            u32(UInt32(WHISKER_BACKGROUND_RESOURCE))
            integer(id)
        case let .linear(degrees, stops):
            u32(UInt32(WHISKER_BACKGROUND_LINEAR))
            f32(degrees)
            self.stops(stops)
        case let .radial(geometry, stops):
            u32(UInt32(WHISKER_BACKGROUND_RADIAL))
            lengths(geometry)
            self.stops(stops)
        case let .conic(degrees, center, stops):
            u32(UInt32(WHISKER_BACKGROUND_CONIC))
            f32(degrees)
            lengths(center)
            self.stops(stops)
        }
        lengths(value.position)
        let (kind, width, height): (Int32, HostLengthPercentage?, HostLengthPercentage?) =
            switch value.size {
            case .auto: (WHISKER_BACKGROUND_SIZE_AUTO, nil, nil)
            case .cover: (WHISKER_BACKGROUND_SIZE_COVER, nil, nil)
            case .contain: (WHISKER_BACKGROUND_SIZE_CONTAIN, nil, nil)
            case let .explicit(width, height): (WHISKER_BACKGROUND_SIZE_EXPLICIT, width, height)
            }
        u32(UInt32(kind))
        optional(width) { $0.length($1) }
        optional(height) { $0.length($1) }
        [value.repeatX, value.repeatY, value.origin, value.clip].forEach { u32($0) }
    }

    private mutating func clip(_ value: FrameClipPath) {
        u32(value.referenceBox)
        u32(value.kind)
        guard value.kind == UInt32(WHISKER_CLIP_SHAPE_PATH) else { return lengths(value.lengths) }
        bool(value.isEvenOdd)
        list(value.commands) {
            $0.u32($1.kind)
            $0.lengths($1.points)
        }
    }

    private mutating func text(_ value: FrameText) {
        text(value.value)
        list(value.fontFamilies) { $0.text($1) }
        f32(value.fontSize)
        u32(value.fontWeight)
        u32(value.fontStyle)
        f32(value.lineHeight)
        f32(value.letterSpacing)
        list(value.fontFeatures) {
            $0.bytes.append(contentsOf: $1.tag.utf8)
            $0.u32($1.value)
        }
        list(value.fontVariations) {
            $0.bytes.append(contentsOf: $1.tag.utf8)
            $0.f32($1.value)
        }
        bool(value.hasOpticalSizing)
        u32(value.direction)
        u32(value.alignment)
        color(value.color)
        u32(value.decorationFlags)
        if value.decorationFlags != 0 {
            u32(value.decorationStyle)
            color(value.decorationColor)
        }
        optional(value.shadow) {
            $0.f32(Float($1.offset.width))
            $0.f32(Float($1.offset.height))
            $0.f32($1.blurRadius)
            $0.color($1.color)
        }
        bool(value.wraps)
        u32(value.wordBreak)
        bool(value.hasEllipsis)
        u32(value.maxLines)
        f32(value.indentLogicalPixels)
        f32(value.indentPercentage)
        // No measured layout and no runs.
        integer(UInt64(0))
        bool(false)
    }

    mutating func write(_ operation: FrameOperation) {
        u32(operation.tag)
        switch operation.tag {
        case UInt32(WHISKER_OP_INSERT), UInt32(WHISKER_OP_MOVE):
            integer(operation.child)
            integer(operation.parent)
            return u32(operation.index)
        case UInt32(WHISKER_OP_REMOVE):
            integer(operation.child)
            return integer(operation.parent)
        default: integer(operation.node)
        }
        switch operation.payload {
        case let .layout(layout):
            rect(layout.border)
            return rect(layout.content)
        case let .paint(paint):
            color(paint.background)
            lengths(paint.widths)
            paint.colors.forEach { color($0) }
            paint.styles.forEach { u32($0) }
            return lengths(paint.radiiHorizontal + paint.radiiVertical)
        case let .layers(layers): return list(layers) { $0.layer($1) }
        case let .shadows(shadows):
            return list(shadows) {
                $0.f32(Float($1.offset.width))
                $0.f32(Float($1.offset.height))
                $0.f32($1.blurRadius)
                $0.f32($1.spreadRadius)
                $0.color($1.color)
                $0.bool($1.inset)
            }
        case let .clip(path): return optional(path) { $0.clip($1) }
        case let .transform(values): return values.forEach { f32($0) }
        case let .text(content): return text(content)
        case nil: break
        }
        switch operation.tag {
        case UInt32(WHISKER_OP_DELETE): break
        case UInt32(WHISKER_OP_CREATE), UInt32(WHISKER_OP_CLEAR_PROPERTY): u32(operation.member)
        case UInt32(WHISKER_OP_BACKDROP_BLUR), UInt32(WHISKER_OP_OPACITY): f32(operation.scalar)
        case UInt32(WHISKER_OP_CLIP):
            bool(operation.flags & 1 != 0)
            bool(operation.flags & 2 != 0)
        case UInt32(WHISKER_OP_VISIBILITY): bool(operation.integer != 0)
        case UInt32(WHISKER_OP_IMAGE_RENDERING), UInt32(WHISKER_OP_Z_ORDER),
             UInt32(WHISKER_OP_HIT_TEST), UInt32(WHISKER_OP_CURSOR):
            integer(operation.integer)
        case UInt32(WHISKER_OP_EVENT_MASK), UInt32(WHISKER_OP_CAPTURE),
             UInt32(WHISKER_OP_RELEASE_CAPTURE):
            integer(operation.wide)
        case let tag: preconditionFailure("operation \(tag) needs a payload")
        }
    }
}
