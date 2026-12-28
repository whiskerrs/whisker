import Foundation
import Kingfisher
#if canImport(UIKit)
import UIKit
#else
import AppKit
#endif
import WhiskerModule

final class Image: ImageSpec {
    private let content = ContentView()

    #if canImport(UIKit)
    var view: UIView { content }
    #else
    var view: NSView { content }
    #endif

    private var src = ""
    private var headers: [String: String] = [:]
    private var changed = false
    private var loadScheduled = false

    init(context: ViewContext) {
        super.init()
        content.clipsToBounds = true
        #if canImport(UIKit)
        content.onLayout = { [weak self] in self?.reloadIfOutgrown() }
        #endif
    }

    func setSrc(_ src: String) {
        if src == self.src { return }
        self.src = src
        changed = true
    }

    func setHeaders(_ headers: [String: String]) {
        if headers == self.headers { return }
        self.headers = headers
        changed = true
    }

    func setMode(_ mode: ImageMode) {
        switch mode {
        case .aspectFill: content.contentMode = .scaleAspectFill
        case .aspectFit: content.contentMode = .scaleAspectFit
        case .scaleToFill: content.contentMode = .scaleToFill
        case .center: content.contentMode = .center
        }
        #if canImport(UIKit)
        // `center` shows the source at its own size, so it is the one mode decoded in full.
        let atViewSize = mode != .center
        if atViewSize != decodesAtViewSize {
            decodesAtViewSize = atViewSize
            changed = true
        }
        #endif
    }

    func propsApplied() {
        guard changed else { return }
        changed = false
        scheduleLoad()
    }

    /// The layout of a frame arrives after its props, and the size decides how much is decoded.
    private func scheduleLoad() {
        if loadScheduled { return }
        loadScheduled = true
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.loadScheduled = false
            self.load()
        }
    }

    /// `whisker-asset` gives a file as a path on macOS.
    private var url: URL? {
        src.hasPrefix("/") ? URL(fileURLWithPath: src) : URL(string: src)
    }

    #if canImport(UIKit)
    private var request: ImageRequest?
    private var task: ImageTask?
    private var shown: LoadedImage?
    private var decodesAtViewSize = true
    private var awaitedLayout = false

    private func reloadIfOutgrown() {
        guard let request, request.targetPixelSize != .zero else { return }
        let needed = targetPixelSize()
        // A view that grew past what was decoded reloads only while the source has more pixels to give.
        let outgrown = needed.width > request.targetPixelSize.width + 1 ||
            needed.height > request.targetPixelSize.height + 1
        let exhausted = shown.map {
            $0.pixelSize.width >= $0.naturalSize.width && $0.pixelSize.height >= $0.naturalSize.height
        } ?? false
        if outgrown, !exhausted { scheduleLoad() }
    }

    private func targetPixelSize() -> CGSize {
        guard decodesAtViewSize else { return .zero }
        let scale = UIScreen.main.scale
        return CGSize(
            width: (content.bounds.width * scale).rounded(.up),
            height: (content.bounds.height * scale).rounded(.up)
        )
    }

    private func load() {
        guard let url else {
            task?.cancel()
            task = nil
            request = nil
            shown = nil
            content.image = nil
            return
        }
        let target = targetPixelSize()
        if decodesAtViewSize, target.width <= 0 || target.height <= 0, !awaitedLayout {
            // One more turn lets the first layout land.
            awaitedLayout = true
            scheduleLoad()
            return
        }
        let next = ImageRequest(
            url: url,
            cacheKey: cacheKey(for: url, headers: headers),
            headers: headers,
            targetPixelSize: target.width > 0 && target.height > 0 ? target : .zero
        )
        if next == request { return }
        task?.cancel()
        task = nil
        if next.cacheKey != request?.cacheKey {
            shown = nil
            content.image = nil
        }
        request = next
        if let cached = ImagePipeline.shared.cached(next) {
            show(cached, animated: false)
            return
        }
        task = ImagePipeline.shared.load(next, scale: UIScreen.main.scale) { [weak self] result, downloaded in
            guard let self, self.request == next else { return }
            self.task = nil
            switch result {
            case .success(let image):
                self.show(image, animated: downloaded)
            case .failure(let error):
                self.failed(error.localizedDescription)
            }
        }
    }

    private func show(_ image: LoadedImage, animated: Bool) {
        shown = image
        if animated {
            UIView.transition(
                with: content,
                duration: 0.2,
                options: [.transitionCrossDissolve, .allowUserInteraction]
            ) { self.content.image = image.image }
        } else {
            content.image = image.image
        }
        loaded(ImageSize(width: image.naturalSize.width, height: image.naturalSize.height))
    }
    #else
    private func load() {
        guard let url else {
            content.kf.cancelDownloadTask()
            content.image = nil
            return
        }
        // Keeping the original means that another size does not decode from disk again.
        let options: KingfisherOptionsInfo = [
            .transition(.fade(0.2)),
            .cacheOriginalImage,
            .scaleFactor(NSScreen.main?.backingScaleFactor ?? 2),
        ] + requestOptions(headers: headers)
        let done: (Result<RetrieveImageResult, KingfisherError>) -> Void = { [weak self] result in
            switch result {
            case .success(let result):
                self?.loaded(pixelSize(of: result.image))
            case .failure(let error):
                // Another source took its place.
                if error.isNotCurrentTask { return }
                self?.failed(error.localizedDescription)
            }
        }
        if url.isFileURL {
            // A URL source would read the file through `URLSession`.
            let provider = LocalFileImageDataProvider(fileURL: url)
            content.kf.setImage(with: .provider(provider), options: options, completionHandler: done)
        } else {
            let resource = KF.ImageResource(
                downloadURL: url,
                cacheKey: cacheKey(for: url, headers: headers)
            )
            content.kf.setImage(with: resource, options: options, completionHandler: done)
        }
    }
    #endif
}

#if canImport(UIKit)
private final class ContentView: UIImageView {
    var onLayout: () -> Void = {}

    override func layoutSubviews() {
        super.layoutSubviews()
        onLayout()
    }
}
#else
private func pixelSize(of image: NSImage) -> ImageSize {
    guard let image = image.cgImage(forProposedRect: nil, context: nil, hints: nil) else {
        return ImageSize(width: image.size.width, height: image.size.height)
    }
    return ImageSize(width: Double(image.width), height: Double(image.height))
}

/// `NSImageView` has no aspect-fill scaling, so the image is shown through
/// the layer's contents gravity instead.
private final class ContentView: NSImageView {
    enum ContentMode { case scaleAspectFill, scaleAspectFit, scaleToFill, center }

    var contentMode = ContentMode.scaleAspectFill {
        didSet { updateContents() }
    }

    override var image: NSImage? {
        didSet { updateContents() }
    }

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
    }

    required init?(coder: NSCoder) { nil }

    override var wantsUpdateLayer: Bool { true }

    override func updateLayer() {
        updateContents()
    }

    private func updateContents() {
        guard let layer else { return }
        layer.contents = image?.cgImage(forProposedRect: nil, context: nil, hints: nil)
        layer.contentsGravity = switch contentMode {
        case .scaleAspectFill: .resizeAspectFill
        case .scaleAspectFit: .resizeAspect
        case .scaleToFill: .resize
        case .center: .center
        }
    }
}
#endif
