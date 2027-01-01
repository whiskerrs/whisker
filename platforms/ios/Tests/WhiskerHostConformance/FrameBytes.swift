import Foundation
import WhiskerModule
@testable import WhiskerRuntime

extension HostScene {
    func present(
        _ frame: WhiskerMobileFrame, response: inout WhiskerMobileApplyResponse
    ) -> Bool {
        guard usesFrameBytes else { return applyFrame(frame, response: &response) }
        FrameBytes(frame).bytes.withUnsafeBytes { applyFrame($0) }
        response.status = UInt8(WHISKER_APPLY_ACCEPTED)
        response.revision = frame.target_revision
        return true
    }
}

extension WhiskerView {
    func present(
        _ frame: WhiskerMobileFrame, response: inout WhiskerMobileApplyResponse
    ) -> Bool {
        guard usesFrameBytes else { return applyFrame(frame, response: &response) }
        FrameBytes(frame).bytes.withUnsafeBytes { applyFrame($0) }
        response.status = UInt8(WHISKER_APPLY_ACCEPTED)
        response.revision = frame.target_revision
        return true
    }
}

private let usesFrameBytes = ProcessInfo.processInfo.environment["WHISKER_OLD_FRAMES"] == nil

/// Packs the operations of a fixture as `frame_bytes.rs` packs those of Rust.
private struct FrameBytes {
    var bytes: [UInt8] = []

    init(_ frame: WhiskerMobileFrame) {
        u32(UInt32(frame.mode))
        u32(frame.scene_epoch)
        integer(frame.base_revision)
        integer(frame.target_revision)
        u32(0)
        let start = bytes.count
        var views: UnsafeRawBufferPointer?
        for operation in UnsafeBufferPointer(start: frame.operations, count: frame.operation_count) {
            if operation.tag == UInt32(WHISKER_OP_VIEWS) {
                views = UnsafeRawBufferPointer(
                    start: operation.payload, count: operation.payload_count)
            } else {
                write(operation)
            }
        }
        setLength(at: start - 4)
        if let views { bytes.append(contentsOf: views) }
    }

    private mutating func integer<T: FixedWidthInteger>(_ value: T) {
        withUnsafeBytes(of: value.littleEndian) { bytes.append(contentsOf: $0) }
    }

    private mutating func bool(_ value: Bool) { bytes.append(value ? 1 : 0) }
    private mutating func u32(_ value: UInt32) { integer(value) }
    private mutating func f32(_ value: Float) { integer(value.bitPattern) }

    private mutating func text(_ value: WhiskerStringRef) {
        u32(UInt32(value.len))
        if let pointer = value.ptr {
            bytes.append(contentsOf: UnsafeRawBufferPointer(start: pointer, count: value.len))
        }
    }

    private mutating func text(_ value: String) {
        u32(UInt32(value.utf8.count))
        bytes.append(contentsOf: value.utf8)
    }

    private mutating func optional<T>(_ value: T?, _ write: (inout FrameBytes, T) -> Void) {
        bool(value != nil)
        if let value { write(&self, value) }
    }

    private mutating func rect(_ value: WhiskerMobileRect) {
        [value.x, value.y, value.width, value.height].forEach { f32($0) }
    }

    private mutating func length(_ value: WhiskerMobileLengthPercentage) {
        f32(value.length)
        f32(value.fraction)
    }

    private mutating func lengths(_ values: [WhiskerMobileLengthPercentage]) {
        values.forEach { length($0) }
    }

    private mutating func color(_ value: WhiskerMobileColor) {
        bool(value.kind == 1)
        guard value.kind == 1 else { return text(value.name) }
        u32(UInt32(value.red) << 16 | UInt32(value.green) << 8 | UInt32(value.blue))
        f32(value.alpha)
    }

    private mutating func stops(_ pointer: UnsafePointer<WhiskerMobileGradientStop>?, _ count: Int) {
        u32(UInt32(count))
        for stop in UnsafeBufferPointer(start: pointer, count: count) {
            color(stop.color)
            length(stop.position)
        }
    }

    private mutating func layer(_ value: WhiskerMobileBackgroundLayer) {
        let image = value.image
        u32(image.kind)
        switch image.kind {
        case UInt32(WHISKER_BACKGROUND_RESOURCE):
            integer(image.payload!.load(as: UInt64.self))
        case UInt32(WHISKER_BACKGROUND_LINEAR):
            f32(image.scalar)
            stops(
                image.payload?.assumingMemoryBound(to: WhiskerMobileGradientStop.self),
                image.payload_count)
        case UInt32(WHISKER_BACKGROUND_RADIAL):
            let radial = image.payload!.load(as: WhiskerMobileRadialGradient.self)
            lengths([radial.center_x, radial.center_y, radial.radius_x, radial.radius_y])
            stops(radial.stops, radial.stop_count)
        default:
            let conic = image.payload!.load(as: WhiskerMobileConicGradient.self)
            f32(image.scalar)
            lengths([conic.center_x, conic.center_y])
            stops(conic.stops, conic.stop_count)
        }
        lengths([value.position_x, value.position_y])
        let hasWidth = [WHISKER_BACKGROUND_SIZE_EXPLICIT, WHISKER_BACKGROUND_SIZE_WIDTH]
            .map { UInt32($0) }.contains(value.size_kind)
        let hasHeight = [WHISKER_BACKGROUND_SIZE_EXPLICIT, WHISKER_BACKGROUND_SIZE_HEIGHT]
            .map { UInt32($0) }.contains(value.size_kind)
        u32(hasWidth || hasHeight ? UInt32(WHISKER_BACKGROUND_SIZE_EXPLICIT) : value.size_kind)
        optional(hasWidth ? value.size_width : nil) { $0.length($1) }
        optional(hasHeight ? value.size_height : nil) { $0.length($1) }
        [value.repeat_x, value.repeat_y, value.origin, value.clip].forEach { u32($0) }
    }

    private mutating func clip(_ value: WhiskerMobileClipPath) {
        u32(value.reference_box)
        u32(value.shape_kind)
        let payload = value.payload!
        switch value.shape_kind {
        case UInt32(WHISKER_CLIP_SHAPE_INSET):
            let inset = payload.load(as: WhiskerMobileClipInset.self)
            lengths(tupleArray(inset.edges))
            lengths(tupleArray(inset.radii_horizontal))
            lengths(tupleArray(inset.radii_vertical))
        case UInt32(WHISKER_CLIP_SHAPE_CIRCLE):
            let circle = payload.load(as: WhiskerMobileClipCircle.self)
            lengths([circle.radius, circle.center_x, circle.center_y])
        case UInt32(WHISKER_CLIP_SHAPE_ELLIPSE):
            let ellipse = payload.load(as: WhiskerMobileClipEllipse.self)
            lengths([ellipse.radius_x, ellipse.radius_y, ellipse.center_x, ellipse.center_y])
        default:
            let path = payload.load(as: WhiskerMobileClipPathCommands.self)
            bool(path.fill_rule == UInt32(WHISKER_FILL_RULE_EVEN_ODD))
            u32(UInt32(path.command_count))
            for command in UnsafeBufferPointer(start: path.commands, count: path.command_count) {
                u32(command.kind)
                let count = switch command.kind {
                case UInt32(WHISKER_PATH_MOVE_TO), UInt32(WHISKER_PATH_LINE_TO): 2
                case UInt32(WHISKER_PATH_QUADRATIC_TO): 4
                case UInt32(WHISKER_PATH_CUBIC_TO): 6
                default: 0
                }
                lengths(Array(tupleArray(command.points).prefix(count)))
            }
        }
    }

    private mutating func style(_ value: WhiskerMobileText) {
        let families = UnsafeBufferPointer(start: value.font_families, count: value.font_family_count)
        u32(UInt32(families.count))
        families.forEach { text($0) }
        f32(value.font_size)
        u32(UInt32(value.font_weight))
        u32(UInt32(value.font_style))
        f32(value.line_height)
        f32(value.letter_spacing)
        let features = UnsafeBufferPointer(start: value.font_features, count: value.font_feature_count)
        u32(UInt32(features.count))
        for feature in features {
            withUnsafeBytes(of: feature.tag) { bytes.append(contentsOf: $0) }
            u32(feature.value)
        }
        let variations = UnsafeBufferPointer(
            start: value.font_variations, count: value.font_variation_count)
        u32(UInt32(variations.count))
        for variation in variations {
            withUnsafeBytes(of: variation.tag) { bytes.append(contentsOf: $0) }
            f32(variation.value)
        }
        bool(value.font_optical_sizing == 0)
        u32(UInt32(value.direction))
        u32(UInt32(value.alignment))
        color(value.color)
        u32(UInt32(value.decoration_flags))
        if value.decoration_flags != 0 {
            u32(UInt32(value.decoration_style))
            color(value.decoration_color)
        }
        bool(value.shadow_flags != 0)
        if value.shadow_flags != 0 {
            f32(value.shadow_offset_x)
            f32(value.shadow_offset_y)
            f32(value.shadow_blur_radius)
            color(value.shadow_color)
        }
    }

    private mutating func value(_ raw: UnsafeRawPointer?) {
        let length = bytes.count
        u32(0)
        tagged(WhiskerValue.from(raw: raw!.load(as: WhiskerValueRaw.self)))
        setLength(at: length)
    }

    private mutating func setLength(at offset: Int) {
        withUnsafeBytes(of: UInt32(bytes.count - offset - 4).littleEndian) {
            bytes.replaceSubrange(offset..<offset + 4, with: $0)
        }
    }

    private mutating func tagged(_ value: WhiskerValue) {
        switch value {
        case .null: bytes.append(0)
        case .bool(let value):
            bytes.append(1)
            bool(value)
        case .int(let value):
            bytes.append(2)
            integer(value)
        case .float(let value):
            bytes.append(3)
            integer(value.bitPattern)
        case .string(let value):
            bytes.append(4)
            text(value)
        case .bytes(let value):
            bytes.append(5)
            u32(UInt32(value.count))
            bytes.append(contentsOf: value)
        case .array(let values):
            bytes.append(6)
            u32(UInt32(values.count))
            values.forEach { tagged($0) }
        case .map(let values):
            bytes.append(7)
            u32(UInt32(values.count))
            for (key, value) in values {
                text(key)
                tagged(value)
            }
        case .error(let value):
            bytes.append(8)
            text(value)
        }
    }

    private mutating func accessibility(_ value: HostAccessibility) {
        for text in [value.label, value.hint, value.role, value.identifier] {
            optional(text) { $0.text($1) }
        }
        bool(value.hidden)
        bool(value.modal)
        optional(value.disabled) { $0.bool($1) }
        optional(value.selected) { $0.bool($1) }
        optional(value.checked) { $0.text($1) }
        optional(value.expanded) { $0.bool($1) }
    }

    private mutating func write(_ operation: WhiskerMobileOperation) {
        let payload = operation.payload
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
        switch operation.tag {
        case UInt32(WHISKER_OP_DELETE): break
        case UInt32(WHISKER_OP_CREATE), UInt32(WHISKER_OP_CLEAR_PROPERTY): u32(operation.member)
        case UInt32(WHISKER_OP_LAYOUT):
            let geometry = payload!.load(as: WhiskerMobileLayoutGeometry.self)
            rect(geometry.border)
            rect(geometry.content)
        case UInt32(WHISKER_OP_PAINT):
            let paint = payload!.load(as: WhiskerMobileBoxPaint.self)
            color(paint.background)
            lengths(tupleArray(paint.widths))
            tupleArray(paint.colors).forEach { color($0) }
            tupleArray(paint.styles).forEach { u32($0) }
            lengths(tupleArray(paint.radii_horizontal))
            lengths(tupleArray(paint.radii_vertical))
        case UInt32(WHISKER_OP_BACKGROUND_LAYERS):
            u32(UInt32(operation.payload_count))
            UnsafeBufferPointer(
                start: payload?.assumingMemoryBound(to: WhiskerMobileBackgroundLayer.self),
                count: operation.payload_count
            ).forEach { layer($0) }
        case UInt32(WHISKER_OP_BOX_SHADOWS):
            u32(UInt32(operation.payload_count))
            for shadow in UnsafeBufferPointer(
                start: payload?.assumingMemoryBound(to: WhiskerMobileBoxShadow.self),
                count: operation.payload_count
            ) {
                [shadow.offset_x, shadow.offset_y, shadow.blur_radius, shadow.spread_radius]
                    .forEach { f32($0) }
                color(shadow.color)
                bool(shadow.inset != 0)
            }
        case UInt32(WHISKER_OP_CLIP_PATH):
            optional(operation.payload_count == 0 ? nil : payload) {
                $0.clip($1.load(as: WhiskerMobileClipPath.self))
            }
        case UInt32(WHISKER_OP_BACKDROP_BLUR), UInt32(WHISKER_OP_OPACITY): f32(operation.scalar)
        case UInt32(WHISKER_OP_CLIP):
            bool(operation.flags & 1 != 0)
            bool(operation.flags & 2 != 0)
        case UInt32(WHISKER_OP_TRANSFORM):
            UnsafeBufferPointer(start: payload!.assumingMemoryBound(to: Float.self), count: 16)
                .forEach { f32($0) }
        case UInt32(WHISKER_OP_VISIBILITY): bool(operation.integer != 0)
        case UInt32(WHISKER_OP_IMAGE_RENDERING), UInt32(WHISKER_OP_Z_ORDER),
             UInt32(WHISKER_OP_HIT_TEST), UInt32(WHISKER_OP_CURSOR):
            integer(operation.integer)
        case UInt32(WHISKER_OP_TEXT):
            let content = payload!.load(as: WhiskerMobileText.self)
            text(content.text)
            style(content)
            bool(content.wrap != 0)
            u32(UInt32(content.word_break))
            bool(content.overflow != 0)
            u32(UInt32(content.max_lines))
            f32(content.indent_logical_pixels)
            f32(content.indent_percentage)
            integer(content.prepared_content)
            optional(content.paragraph) { $0.value(UnsafeRawPointer($1)) }
        case UInt32(WHISKER_OP_TEXT_STYLE): style(payload!.load(as: WhiskerMobileText.self))
        case UInt32(WHISKER_OP_ACCESSIBILITY):
            accessibility(HostAccessibility(
                WhiskerValue.from(raw: payload!.load(as: WhiskerValueRaw.self)))!)
        case UInt32(WHISKER_OP_PROPERTY), UInt32(WHISKER_OP_COMMAND):
            u32(operation.member)
            value(payload)
        default: integer(operation.wide)
        }
    }
}
