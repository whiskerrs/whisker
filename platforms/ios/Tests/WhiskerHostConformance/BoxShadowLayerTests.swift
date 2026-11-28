#if canImport(UIKit)
import CoreGraphics
import UIKit
import WhiskerCBridge
@testable import WhiskerModule
@testable import WhiskerRuntime
import XCTest

final class BoxShadowLayerTests: XCTestCase {
    func testOffsetBlurredShadowHasNoHardEdgedCopyOfTheShape() throws {
        let container = UIView(frame: CGRect(x: 0, y: 0, width: 200, height: 200))
        let node = WhiskerNodeView(element: WhiskerBuiltInElements.viewName)
        container.addSubview(node)
        node.setLayoutFrame(CGRect(x: 50, y: 80, width: 100, height: 60))
        let paint = HostBoxPaint(WhiskerMobileBoxPaint())
        node.paint = paint
        node.boxPainter.update(paint, bounds: node.bounds)
        node.boxPaintDidChange()
        node.setBoxShadows([
            HostBoxShadow(
                offset: CGSize(width: 0, height: -20),
                blurRadius: 20,
                spreadRadius: 0,
                color: .black,
                inset: false
            ),
        ])
        container.layoutIfNeeded()

        let alpha = render(container.layer)
        // The offset shape spans y 60..<120; the box covers y 80..<140.
        let justInsideTopEdge = alpha(100, 61)
        let deeperInside = alpha(100, 72)
        XCTAssertLessThan(justInsideTopEdge, 200, "the shape's top edge must be blurred, not solid")
        XCTAssertGreaterThan(deeperInside, justInsideTopEdge + 30, "the shadow must darken towards the shape's middle")
        XCTAssertGreaterThan(alpha(100, 55), 0, "the blur must reach past the shape's edge")
    }

    /// Alpha at a point measured from the top-left of the layer.
    private func render(_ layer: CALayer) -> (Int, Int) -> UInt8 {
        let width = Int(layer.bounds.width)
        let height = Int(layer.bounds.height)
        var pixels = [UInt8](repeating: 0, count: width * height * 4)
        pixels.withUnsafeMutableBytes { buffer in
            guard let context = CGContext(
                data: buffer.baseAddress,
                width: width,
                height: height,
                bitsPerComponent: 8,
                bytesPerRow: width * 4,
                space: CGColorSpace(name: CGColorSpace.sRGB)!,
                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
            ) else { return }
            context.translateBy(x: 0, y: CGFloat(height))
            context.scaleBy(x: 1, y: -1)
            layer.render(in: context)
        }
        return { x, y in pixels[(y * width + x) * 4 + 3] }
    }
}
#endif
