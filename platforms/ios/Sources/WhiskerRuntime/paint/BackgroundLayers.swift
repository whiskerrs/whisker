import CoreGraphics
#if canImport(UIKit)
import UIKit
#else
import AppKit
#endif
import WhiskerModule

struct HostLinearGradientStop {
    let color: WhiskerPlatformColor
    let position: WhiskerMobileLengthPercentage
}

extension HostLinearGradientStop {
    init(_ raw: WhiskerMobileGradientStop) {
        color = parsePaintColor(raw.color)
        position = raw.position
    }
}

struct HostLinearGradient {
    let angleDegrees: CGFloat
    let stops: [HostLinearGradientStop]
}

/// A linear gradient's CSS gradient line over a box, with its stops normalized onto that line.
struct HostLinearGradientAxis: Equatable {
    let colors: [WhiskerPlatformColor]
    let locations: [CGFloat]
    let start: CGPoint
    let end: CGPoint

    init?(_ linearGradient: HostLinearGradient, in bounds: CGRect) {
        let radians = linearGradient.angleDegrees * .pi / 180
        let direction = CGVector(dx: sin(radians), dy: -cos(radians))
        let lineLength = abs(bounds.width * direction.dx) + abs(bounds.height * direction.dy)
        guard lineLength > 0 else { return nil }

        var resolved = linearGradient.stops.map { stop in
            (
                color: stop.color,
                position: CGFloat(stop.position.length) / lineLength +
                    CGFloat(stop.position.fraction)
            )
        }
        guard resolved.count >= 2 else { return nil }
        let domainStart = min(0, resolved[0].position)
        let domainEnd = max(1, resolved[resolved.count - 1].position)
        let domainLength = domainEnd - domainStart
        guard domainLength > 0 else { return nil }
        if resolved[0].position > domainStart {
            resolved.insert((resolved[0].color, domainStart), at: 0)
        }
        if resolved[resolved.count - 1].position < domainEnd {
            resolved.append((resolved[resolved.count - 1].color, domainEnd))
        }

        colors = resolved.map(\.color)
        locations = resolved.map { ($0.position - domainStart) / domainLength }
        let center = CGPoint(x: bounds.midX, y: bounds.midY)
        start = CGPoint(
            x: center.x + direction.dx * lineLength * (domainStart - 0.5),
            y: center.y + direction.dy * lineLength * (domainStart - 0.5)
        )
        end = CGPoint(
            x: center.x + direction.dx * lineLength * (domainEnd - 0.5),
            y: center.y + direction.dy * lineLength * (domainEnd - 0.5)
        )
    }

    init(colors: [WhiskerPlatformColor], locations: [CGFloat], start: CGPoint, end: CGPoint) {
        self.colors = colors
        self.locations = locations
        self.start = start
        self.end = end
    }

    var length: CGFloat { hypot(end.x - start.x, end.y - start.y) }

    func offsetBy(dx: CGFloat, dy: CGFloat) -> HostLinearGradientAxis {
        HostLinearGradientAxis(
            colors: colors,
            locations: locations,
            start: CGPoint(x: start.x + dx, y: start.y + dy),
            end: CGPoint(x: end.x + dx, y: end.y + dy)
        )
    }

    /// The gradient line as a one-pixel-high strip; colors are constant across the line,
    /// so stretching the strip perpendicular to it reproduces the full gradient.
    func makeStripImage(texels: Int) -> CGImage? {
        guard texels > 0, let context = CGContext(
            data: nil,
            width: texels,
            height: 1,
            bitsPerComponent: 8,
            bytesPerRow: 0,
            space: CGColorSpace(name: CGColorSpace.sRGB) ?? CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        ) else { return nil }
        HostLinearGradientAxis(
            colors: colors,
            locations: locations,
            start: CGPoint(x: 0, y: 0.5),
            end: CGPoint(x: CGFloat(texels), y: 0.5)
        ).draw(in: context)
        return context.makeImage()
    }

    func draw(in context: CGContext) {
        let colorSpace = CGColorSpace(name: CGColorSpace.sRGB) ?? CGColorSpaceCreateDeviceRGB()
        guard let gradient = CGGradient(
            colorSpace: colorSpace,
            colorComponents: colors.flatMap(rgbaComponents),
            locations: locations,
            count: colors.count
        ) else { return }
        context.drawLinearGradient(
            gradient,
            start: start,
            end: end,
            options: [.drawsBeforeStartLocation, .drawsAfterEndLocation]
        )
    }
}

struct HostRadialGradient {
    let centerX: WhiskerMobileLengthPercentage
    let centerY: WhiskerMobileLengthPercentage
    let radiusX: WhiskerMobileLengthPercentage
    let radiusY: WhiskerMobileLengthPercentage
    let stops: [HostLinearGradientStop]
}

struct HostConicGradient {
    let fromDegrees: CGFloat
    let centerX: WhiskerMobileLengthPercentage
    let centerY: WhiskerMobileLengthPercentage
    let stops: [HostLinearGradientStop]
}

enum HostBackgroundRepeat {
    case `repeat`
    case noRepeat
    case space
    case round
}

enum HostBackgroundBox {
    case border
    case padding
    case content
    case borderArea
}

enum HostBackgroundSize: Equatable {
    case auto
    case explicit
    case cover
    case contain
}

struct HostBackgroundGeometry {
    let positionX: WhiskerMobileLengthPercentage
    let positionY: WhiskerMobileLengthPercentage
    let sizeWidth: WhiskerMobileLengthPercentage?
    let sizeHeight: WhiskerMobileLengthPercentage?
    let repeatX: HostBackgroundRepeat
    let repeatY: HostBackgroundRepeat
    let origin: HostBackgroundBox
    let clip: HostBackgroundBox
    let sizeKind: HostBackgroundSize
    let intrinsicSize: CGSize?

    init(
        positionX: WhiskerMobileLengthPercentage,
        positionY: WhiskerMobileLengthPercentage,
        sizeWidth: WhiskerMobileLengthPercentage?,
        sizeHeight: WhiskerMobileLengthPercentage?,
        repeatX: HostBackgroundRepeat,
        repeatY: HostBackgroundRepeat,
        origin: HostBackgroundBox,
        clip: HostBackgroundBox,
        sizeKind: HostBackgroundSize? = nil,
        intrinsicSize: CGSize? = nil
    ) {
        self.positionX = positionX
        self.positionY = positionY
        self.sizeWidth = sizeWidth
        self.sizeHeight = sizeHeight
        self.repeatX = repeatX
        self.repeatY = repeatY
        self.origin = origin
        self.clip = clip
        self.sizeKind = sizeKind ?? (sizeWidth == nil && sizeHeight == nil ? .auto : .explicit)
        self.intrinsicSize = intrinsicSize
    }

    static let initial = HostBackgroundGeometry(
        positionX: WhiskerMobileLengthPercentage(),
        positionY: WhiskerMobileLengthPercentage(),
        sizeWidth: nil,
        sizeHeight: nil,
        repeatX: .repeat,
        repeatY: .repeat,
        origin: .padding,
        clip: .border
    )

    func imageBounds(in positioningBox: CGRect) -> CGRect {
        let originalSize = resolvedImageSize(in: positioningBox)
        var width = backgroundRoundTileSize(
            originalTileSize: originalSize.width,
            positioningSize: positioningBox.width,
            repeatMode: repeatX
        )
        var height = backgroundRoundTileSize(
            originalTileSize: originalSize.height,
            positioningSize: positioningBox.height,
            repeatMode: repeatY
        )
        if sizeKind == .explicit, sizeWidth != nil, sizeHeight == nil,
           repeatX == .round, repeatY != .round, originalSize.width > 0 {
            height = originalSize.height * width / originalSize.width
        } else if sizeKind == .explicit, sizeWidth == nil, sizeHeight != nil,
                  repeatY == .round, repeatX != .round, originalSize.height > 0 {
            width = originalSize.width * height / originalSize.height
        }
        return CGRect(
            x: positioningBox.minX + CGFloat(positionX.length) +
                CGFloat(positionX.fraction) * (positioningBox.width - width),
            y: positioningBox.minY + CGFloat(positionY.length) +
                CGFloat(positionY.fraction) * (positioningBox.height - height),
            width: width,
            height: height
        )
    }

    private func resolvedImageSize(in positioningBox: CGRect) -> CGSize {
        let natural = intrinsicSize.flatMap { size -> CGSize? in
            guard size.width > 0, size.height > 0,
                  size.width.isFinite, size.height.isFinite else { return nil }
            return size
        }
        switch sizeKind {
        case .auto:
            return natural ?? positioningBox.size
        case .explicit:
            switch (sizeWidth, sizeHeight) {
            case let (width?, height?):
                return CGSize(
                    width: resolve(width, extent: positioningBox.width),
                    height: resolve(height, extent: positioningBox.height)
                )
            case let (width?, nil):
                let resolvedWidth = resolve(width, extent: positioningBox.width)
                return CGSize(
                    width: resolvedWidth,
                    height: natural.map { resolvedWidth * $0.height / $0.width }
                        ?? positioningBox.height
                )
            case let (nil, height?):
                let resolvedHeight = resolve(height, extent: positioningBox.height)
                return CGSize(
                    width: natural.map { resolvedHeight * $0.width / $0.height }
                        ?? positioningBox.width,
                    height: resolvedHeight
                )
            case (nil, nil):
                return natural ?? positioningBox.size
            }
        case .cover, .contain:
            guard let natural else { return positioningBox.size }
            let widthScale = positioningBox.width / natural.width
            let heightScale = positioningBox.height / natural.height
            let scale = sizeKind == .cover
                ? max(widthScale, heightScale)
                : min(widthScale, heightScale)
            return CGSize(width: natural.width * scale, height: natural.height * scale)
        }
    }

    func tileRects(in positioningBox: CGRect, covering paintBounds: CGRect) -> [CGRect] {
        let image = imageBounds(in: positioningBox)
        let xOrigins = backgroundTileOrigins(
            base: image.minX,
            tileSize: image.width,
            positioning: positioningBox.minX..<positioningBox.maxX,
            coverage: paintBounds.minX..<paintBounds.maxX,
            repeatMode: repeatX
        )
        let yOrigins = backgroundTileOrigins(
            base: image.minY,
            tileSize: image.height,
            positioning: positioningBox.minY..<positioningBox.maxY,
            coverage: paintBounds.minY..<paintBounds.maxY,
            repeatMode: repeatY
        )
        guard !yOrigins.isEmpty,
              xOrigins.count <= 65_536 / yOrigins.count else { return [] }
        return xOrigins.flatMap { x in
            yOrigins.map { y in
                CGRect(x: x, y: y, width: image.width, height: image.height)
            }
        }
    }
}

enum HostBackgroundImage {
    case raster(CGImage)
    case linear(HostLinearGradient)
    case radial(HostRadialGradient)
    case conic(HostConicGradient)
}

final class HostBackgroundLayer {
    let image: HostBackgroundImage
    let geometry: HostBackgroundGeometry
    var conicCache: (size: CGSize, scale: CGFloat, image: CGImage)?

    init(image: HostBackgroundImage, geometry: HostBackgroundGeometry) {
        self.image = image
        self.geometry = geometry
    }
}

enum HostImageRendering: Int32, Equatable {
    case auto = 0
    case pixelated = 1
    case crispEdges = 2

    var interpolationQuality: CGInterpolationQuality {
        switch self {
        case .auto: .default
        case .pixelated, .crispEdges: .none
        }
    }
}

final class HostBackgroundPainter {
    private var layers = [HostBackgroundLayer]()
    private var imageRendering: HostImageRendering = .auto

    func update(_ layers: [HostBackgroundLayer]) {
        self.layers = layers
    }

    func setImageRendering(_ value: HostImageRendering) {
        imageRendering = value
    }

    func draw(
        borderBox: CGRect,
        paddingBox: CGRect,
        contentBox: CGRect,
        borderClip: CGPath,
        paddingClip: CGPath,
        contentClip: CGPath
    ) {
        guard let context = whiskerCurrentGraphicsContext() else { return }
        for layer in layers.reversed() {
            draw(
                layer,
                borderBox: borderBox,
                paddingBox: paddingBox,
                contentBox: contentBox,
                borderClip: borderClip,
                paddingClip: paddingClip,
                contentClip: contentClip,
                context: context
            )
        }
    }

    private func draw(
        _ layer: HostBackgroundLayer,
        borderBox: CGRect,
        paddingBox: CGRect,
        contentBox: CGRect,
        borderClip: CGPath,
        paddingClip: CGPath,
        contentClip: CGPath,
        context: CGContext
    ) {
        let geometry = layer.geometry
        let positioningBox = switch geometry.origin {
        case .border: borderBox
        case .padding: paddingBox
        case .content: contentBox
        case .borderArea: borderBox
        }
        let clipPath = switch geometry.clip {
        case .border: borderClip
        case .padding: paddingClip
        case .content: contentClip
        case .borderArea: borderClip
        }
        let imageBounds = geometry.imageBounds(in: positioningBox)
        guard imageBounds.width > 0, imageBounds.height > 0 else { return }
        context.saveGState()
        if geometry.clip == .borderArea {
            context.addPath(borderClip)
            context.addPath(paddingClip)
            context.clip(using: .evenOdd)
        } else {
            context.addPath(clipPath)
            context.clip()
        }
        defer { context.restoreGState() }
        let deviceScale = max(
            hypot(context.ctm.a, context.ctm.c),
            hypot(context.ctm.b, context.ctm.d),
            1
        )
        let leadingEdgeInset = backgroundLeadingEdgeInset(deviceScale: deviceScale)
        let needsLeadingEdgeInset = switch layer.image {
        case .raster: false
        case .linear, .radial, .conic: true
        }
        for tile in geometry.tileRects(
            in: positioningBox,
            covering: clipPath.boundingBoxOfPath
        ) {
            var tileClip = tile
            if needsLeadingEdgeInset && geometry.repeatX == .noRepeat &&
                tileClip.minX > positioningBox.minX {
                tileClip.origin.x += leadingEdgeInset
                tileClip.size.width = max(0, tileClip.width - leadingEdgeInset)
            }
            if needsLeadingEdgeInset && geometry.repeatY == .noRepeat &&
                tileClip.minY > positioningBox.minY {
                tileClip.origin.y += leadingEdgeInset
                tileClip.size.height = max(0, tileClip.height - leadingEdgeInset)
            }
            context.saveGState()
            context.clip(to: tileClip)
            switch layer.image {
            case let .raster(image):
                drawRaster(image, in: tile, context: context)
            case let .linear(gradient):
                drawLinear(gradient, in: tile, context: context)
            case let .radial(gradient):
                drawRadial(gradient, in: tile, context: context)
            case let .conic(gradient):
                drawConic(gradient, in: tile, context: context, layer: layer)
            }
            context.restoreGState()
        }
    }

    private func drawRaster(_ image: CGImage, in bounds: CGRect, context: CGContext) {
        context.saveGState()
        context.interpolationQuality = imageRendering.interpolationQuality
        drawPlatformImage(image, scale: 1, in: bounds)
        context.restoreGState()
    }

    /// The only layer when it is a linear gradient filling exactly the border box,
    /// which a gradient layer presents without rasterizing.
    func borderBoxLinearGradient(borderBox: CGRect, paddingBox: CGRect) -> HostLinearGradientAxis? {
        guard layers.count == 1, case let .linear(gradient) = layers[0].image,
              paddingBox == borderBox else { return nil }
        let geometry = layers[0].geometry
        guard geometry.origin != .content, geometry.clip != .content,
              geometry.clip != .borderArea,
              geometry.imageBounds(in: borderBox) == borderBox else { return nil }
        return HostLinearGradientAxis(gradient, in: borderBox)
    }

    private func drawLinear(
        _ linearGradient: HostLinearGradient,
        in bounds: CGRect,
        context: CGContext
    ) {
        HostLinearGradientAxis(linearGradient, in: bounds)?.draw(in: context)
    }

    private func drawRadial(
        _ radialGradient: HostRadialGradient,
        in bounds: CGRect,
        context: CGContext
    ) {
        let center = CGPoint(
            x: resolve(radialGradient.centerX, extent: bounds.width) + bounds.minX,
            y: resolve(radialGradient.centerY, extent: bounds.height) + bounds.minY
        )
        let radiusX = resolve(radialGradient.radiusX, extent: bounds.width)
        let radiusY = resolve(radialGradient.radiusY, extent: bounds.height)
        guard radiusX > 0, radiusY > 0 else { return }
        let resolved = resolveStops(radialGradient.stops, lineLength: radiusX)
        guard let gradient = makeGradient(resolved) else { return }

        context.saveGState()
        context.translateBy(x: center.x, y: center.y)
        context.scaleBy(x: 1, y: radiusY / radiusX)
        context.translateBy(x: -center.x, y: -center.y)
        context.drawRadialGradient(
            gradient.value,
            startCenter: center,
            startRadius: radiusX * gradient.domainStart,
            endCenter: center,
            endRadius: radiusX * gradient.domainEnd,
            options: [.drawsBeforeStartLocation, .drawsAfterEndLocation]
        )
        context.restoreGState()
    }

    private func drawConic(
        _ conicGradient: HostConicGradient,
        in bounds: CGRect,
        context: CGContext,
        layer: HostBackgroundLayer
    ) {
        let stops = normalizedConicStops(conicGradient.stops)
        guard stops.count >= 2 else { return }
        let scale = max(hypot(context.ctm.a, context.ctm.c), 1)
        let image: CGImage
        if let cache = layer.conicCache, cache.size == bounds.size, cache.scale == scale {
            image = cache.image
        } else {
            guard let rendered = rasterizeConic(
                conicGradient,
                stops: stops,
                size: bounds.size,
                scale: scale
            ) else { return }
            layer.conicCache = (bounds.size, scale, rendered)
            image = rendered
        }

        drawPlatformImage(image, scale: scale, in: bounds)
    }
}

func backgroundLeadingEdgeInset(deviceScale: CGFloat) -> CGFloat {
    0.5 / max(deviceScale, 1)
}

func backgroundTileOrigins(
    base: CGFloat,
    tileSize: CGFloat,
    positioning: Range<CGFloat>,
    coverage: Range<CGFloat>,
    repeatMode: HostBackgroundRepeat
) -> [CGFloat] {
    guard tileSize > 0, positioning.lowerBound < positioning.upperBound,
          coverage.lowerBound < coverage.upperBound else { return [] }
    switch repeatMode {
    case .noRepeat:
        return [base]
    case .repeat, .round:
        let first = base + floor((coverage.lowerBound - base) / tileSize) * tileSize
        let rawCount = ceil((coverage.upperBound - first) / tileSize)
        guard rawCount.isFinite, rawCount > 0, rawCount <= 65_536 else { return [] }
        let count = Int(rawCount)
        return (0..<count).map { first + CGFloat($0) * tileSize }
    case .space:
        let extent = positioning.upperBound - positioning.lowerBound
        let rawCount = floor(extent / tileSize)
        guard rawCount.isFinite, rawCount <= 65_536 else { return [] }
        let count = Int(rawCount)
        guard count >= 2 else { return [base] }
        let gap = (extent - CGFloat(count) * tileSize) / CGFloat(count - 1)
        return (0..<count).map {
            positioning.lowerBound + CGFloat($0) * (tileSize + gap)
        }
    }
}

func backgroundRoundTileSize(
    originalTileSize: CGFloat,
    positioningSize: CGFloat,
    repeatMode: HostBackgroundRepeat
) -> CGFloat {
    guard repeatMode == .round, originalTileSize.isFinite, positioningSize.isFinite,
          originalTileSize > 0, positioningSize > 0 else {
        return originalTileSize
    }
    let rawCount = (positioningSize / originalTileSize).rounded()
    guard rawCount.isFinite, rawCount <= 65_536 else { return 0 }
    return positioningSize / max(1, rawCount)
}

private struct ResolvedGradient {
    let value: CGGradient
    let domainStart: CGFloat
    let domainEnd: CGFloat
}

private func resolve(
    _ value: WhiskerMobileLengthPercentage,
    extent: CGFloat
) -> CGFloat {
    CGFloat(value.length) + CGFloat(value.fraction) * extent
}

private func resolveStops(
    _ stops: [HostLinearGradientStop],
    lineLength: CGFloat
) -> [(color: WhiskerPlatformColor, position: CGFloat)] {
    stops.map { stop in
        (
            color: stop.color,
            position: CGFloat(stop.position.length) / lineLength +
                CGFloat(stop.position.fraction)
        )
    }
}

private func makeGradient(
    _ input: [(color: WhiskerPlatformColor, position: CGFloat)]
) -> ResolvedGradient? {
    guard input.count >= 2 else { return nil }
    var resolved = input
    let domainStart = min(0, resolved[0].position)
    let domainEnd = max(1, resolved[resolved.count - 1].position)
    let domainLength = domainEnd - domainStart
    guard domainLength > 0 else { return nil }
    if resolved[0].position > domainStart {
        resolved.insert((resolved[0].color, domainStart), at: 0)
    }
    if resolved[resolved.count - 1].position < domainEnd {
        resolved.append((resolved[resolved.count - 1].color, domainEnd))
    }
    let colorSpace = CGColorSpace(name: CGColorSpace.sRGB) ?? CGColorSpaceCreateDeviceRGB()
    let components = resolved.flatMap { rgbaComponents($0.color) }
    let locations = resolved.map { ($0.position - domainStart) / domainLength }
    guard let value = CGGradient(
        colorSpace: colorSpace,
        colorComponents: components,
        locations: locations,
        count: resolved.count
    ) else { return nil }
    return ResolvedGradient(value: value, domainStart: domainStart, domainEnd: domainEnd)
}

private func normalizedConicStops(
    _ input: [HostLinearGradientStop]
) -> [(color: WhiskerPlatformColor, position: CGFloat)] {
    guard input.count >= 2 else { return [] }
    var previous = -CGFloat.infinity
    let ordered = input.map { stop -> (color: WhiskerPlatformColor, position: CGFloat) in
        let position = max(previous, CGFloat(stop.position.fraction))
        previous = position
        return (stop.color, position)
    }
    var result = [(color: color(at: 0, in: ordered), position: CGFloat(0))]
    result.append(contentsOf: ordered.filter { (0...1).contains($0.position) })
    result.append((color: color(at: 1, in: ordered), position: 1))
    return result
}

/// Evaluates the resolved, non-repeating stop list at one turn fraction.
private func color(
    at position: CGFloat,
    in stops: [(color: WhiskerPlatformColor, position: CGFloat)]
) -> WhiskerPlatformColor {
    guard let first = stops.first, position > first.position else {
        return stops.first?.color ?? .clear
    }
    for (left, right) in zip(stops, stops.dropFirst()) where position <= right.position {
        let distance = right.position - left.position
        guard distance > 0 else { return right.color }
        return interpolate(left.color, right.color, amount: (position - left.position) / distance)
    }
    return stops.last?.color ?? .clear
}

private func rasterizeConic(
    _ gradient: HostConicGradient,
    stops: [(color: WhiskerPlatformColor, position: CGFloat)],
    size: CGSize,
    scale: CGFloat
) -> CGImage? {
    let width = max(Int(ceil(size.width * scale)), 1)
    let height = max(Int(ceil(size.height * scale)), 1)
    let centerX = resolve(gradient.centerX, extent: size.width) * scale
    let centerY = resolve(gradient.centerY, extent: size.height) * scale
    let startTurn = gradient.fromDegrees / 360
    let rasterStops = stops.map { (color: rgba($0.color), position: $0.position) }
    var pixels = [UInt8](repeating: 0, count: width * height * 4)
    for y in 0..<height {
        for x in 0..<width {
            let dx = CGFloat(x) + 0.5 - centerX
            let dy = CGFloat(y) + 0.5 - centerY
            let turn = (atan2(dx, -dy) / (2 * .pi) - startTurn).truncatingRemainder(
                dividingBy: 1
            )
            let components = conicColor(
                at: turn < 0 ? turn + 1 : turn,
                in: rasterStops
            )
            let alpha = max(0, min(1, components.alpha))
            let offset = (y * width + x) * 4
            pixels[offset] = byte(components.red * alpha)
            pixels[offset + 1] = byte(components.green * alpha)
            pixels[offset + 2] = byte(components.blue * alpha)
            pixels[offset + 3] = byte(alpha)
        }
    }
    guard let bitmap = CGContext(
        data: &pixels,
        width: width,
        height: height,
        bitsPerComponent: 8,
        bytesPerRow: width * 4,
        space: CGColorSpace(name: CGColorSpace.sRGB) ?? CGColorSpaceCreateDeviceRGB(),
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
    ) else { return nil }
    return bitmap.makeImage()
}

private struct RGBA {
    let red: CGFloat
    let green: CGFloat
    let blue: CGFloat
    let alpha: CGFloat
}

private func rgba(_ color: WhiskerPlatformColor) -> RGBA {
    let components = rgbaComponents(color)
    return RGBA(
        red: components[0],
        green: components[1],
        blue: components[2],
        alpha: components[3]
    )
}

private func conicColor(
    at position: CGFloat,
    in stops: [(color: RGBA, position: CGFloat)]
) -> RGBA {
    guard let first = stops.first, position > first.position else {
        return stops.first?.color ?? RGBA(red: 0, green: 0, blue: 0, alpha: 0)
    }
    for (left, right) in zip(stops, stops.dropFirst()) where position <= right.position {
        let distance = right.position - left.position
        guard distance > 0 else { return right.color }
        let amount = (position - left.position) / distance
        return RGBA(
            red: left.color.red + (right.color.red - left.color.red) * amount,
            green: left.color.green + (right.color.green - left.color.green) * amount,
            blue: left.color.blue + (right.color.blue - left.color.blue) * amount,
            alpha: left.color.alpha + (right.color.alpha - left.color.alpha) * amount
        )
    }
    return stops.last?.color ?? RGBA(red: 0, green: 0, blue: 0, alpha: 0)
}

private func byte(_ value: CGFloat) -> UInt8 {
    UInt8((max(0, min(1, value)) * 255).rounded())
}

private func interpolate(_ left: WhiskerPlatformColor, _ right: WhiskerPlatformColor, amount: CGFloat) -> WhiskerPlatformColor {
    let lhs = rgbaComponents(left)
    let rhs = rgbaComponents(right)
    return WhiskerPlatformColor(
        red: lhs[0] + (rhs[0] - lhs[0]) * amount,
        green: lhs[1] + (rhs[1] - lhs[1]) * amount,
        blue: lhs[2] + (rhs[2] - lhs[2]) * amount,
        alpha: lhs[3] + (rhs[3] - lhs[3]) * amount
    )
}

private func rgbaComponents(_ color: WhiskerPlatformColor) -> [CGFloat] {
    guard let rgba = whiskerRGBAComponents(color) else { return [0, 0, 0, 0] }
    return [rgba.red, rgba.green, rgba.blue, rgba.alpha]
}
