import AVFoundation
import UIKit
import WhiskerModule

private final class PlayerView: UIView {
    override class var layerClass: AnyClass { AVPlayerLayer.self }

    var player: AVPlayer? {
        get { (layer as! AVPlayerLayer).player }
        set { (layer as! AVPlayerLayer).player = newValue }
    }
}

final class Video: VideoSpec {
    private let playerView = PlayerView()

    var view: UIView { playerView }

    init(context: ViewContext) {
        super.init()
        playerView.backgroundColor = .black
        (playerView.layer as! AVPlayerLayer).videoGravity = .resizeAspectFill
    }

    func setSrc(_ src: String) {
        playerView.player?.pause()
        playerView.player = nil
        guard !src.isEmpty, let url = URL(string: src) else { return }
        playerView.player = AVPlayer(url: url)
        playerView.player?.play()
    }

    func play() { playerView.player?.play() }

    func pause() { playerView.player?.pause() }

    func seek(_ seconds: Double) {
        playerView.player?.seek(to: CMTime(seconds: max(0, seconds), preferredTimescale: 600))
    }

    func close() { playerView.player?.pause() }
}
