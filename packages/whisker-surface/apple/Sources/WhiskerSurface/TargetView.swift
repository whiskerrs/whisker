import QuartzCore
#if canImport(UIKit)
import UIKit
#else
import AppKit
#endif
import WhiskerModule

/// Only a frame calls Rust, except for `destroyed`, which cannot wait.
final class TargetView: TargetViewSpec {
    private let content = MetalView(frame: .zero)

    #if canImport(UIKit)
    var view: UIView { content }
    #else
    var view: NSView { content }
    #endif

    private let context: ViewContext
    private lazy var onFrame: (CFTimeInterval) -> Void = { [weak self] time in self?.draw(time) }
    private var frameRequested = false
    /// `nil` while Rust has no target.
    private var size: Size?

    private struct Size: Equatable {
        var width: Int32
        var height: Int32
        var scale: Float
    }

    init(context: ViewContext) {
        self.context = context
        super.init()
        content.onChange = { [weak self] in self?.changed() }
    }

    func setTextureView(_ textureView: Bool) {}

    func requestFrame() {
        if frameRequested { return }
        frameRequested = true
        context.requestFrame(onFrame)
    }

    private func changed() {
        if content.window == nil { destroy() } else { requestFrame() }
    }

    private func draw(_ time: CFTimeInterval) {
        frameRequested = false
        guard content.window != nil else { return }
        let scale = content.screenScale
        let width = (content.bounds.width * scale).rounded()
        let height = (content.bounds.height * scale).rounded()
        guard width > 0, height > 0 else { return }
        let size = Size(width: Int32(width), height: Int32(height), scale: Float(scale))
        if size != self.size {
            let isNew = self.size == nil
            self.size = size
            let layer = content.metalLayer
            layer.contentsScale = scale
            layer.drawableSize = CGSize(width: width, height: height)
            if isNew {
                created(layer, size.width, size.height, size.scale)
            } else {
                resized(size.width, size.height, size.scale)
            }
        }
        if frame(time) == true { requestFrame() }
    }

    private func destroy() {
        if size == nil { return }
        size = nil
        destroyed()
    }
}

private final class MetalView: WhiskerPlatformView {
    /// The window, the size or the scale may have changed.
    var onChange: () -> Void = {}

    var metalLayer: CAMetalLayer { layer as! CAMetalLayer }

    #if canImport(UIKit)
    override class var layerClass: AnyClass { CAMetalLayer.self }

    override init(frame: CGRect) {
        super.init(frame: frame)
        // Presenting inside the Core Animation transaction keeps the drawable in step with Whisker's View updates.
        metalLayer.presentsWithTransaction = true
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        onChange()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        onChange()
    }

    var screenScale: CGFloat { window?.screen.scale ?? contentScaleFactor }
    #else
    override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
    }

    override func makeBackingLayer() -> CALayer {
        let layer = CAMetalLayer()
        // Presenting inside the Core Animation transaction keeps the drawable in step with Whisker's View updates.
        layer.presentsWithTransaction = true
        return layer
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        onChange()
    }

    override func layout() {
        super.layout()
        onChange()
    }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        onChange()
    }

    var screenScale: CGFloat { window?.backingScaleFactor ?? 1 }
    #endif

    required init?(coder: NSCoder) { nil }
}
