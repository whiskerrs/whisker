import AVFoundation
import WhiskerModule

final class Player: PlayerSpec {
    private let player: AVPlayer
    private var loops = false
    private var endObserver: NSObjectProtocol?
    private var observations: [NSKeyValueObservation] = []
    /// `addPeriodicTimeObserver` never fires in the iOS Simulator.
    private var ticks: Timer?

    init(context: ModuleContext, source: String) {
        AudioSession.activate()
        player = URL(string: source).map(AVPlayer.init(url:)) ?? AVPlayer()
        super.init()
        observations = [
            player.observe(\.rate) { [weak self] _, _ in
                self?.report()
                self?.updateTicks()
            },
            // Through `currentItem`, so that it goes on after the item is replaced.
            player.observe(\.currentItem?.status) { [weak self] _, _ in self?.report() },
        ]
        report()
    }

    func play() { player.play() }

    func pause() { player.pause() }

    func stop() {
        player.pause()
        seekTo(0)
    }

    func seekTo(_ positionSeconds: Double) {
        let time = CMTime(seconds: positionSeconds, preferredTimescale: 600)
        // Nothing else reports the new position while the player is paused.
        player.seek(to: time) { [weak self] _ in self?.report() }
    }

    func setSource(_ source: String) {
        if source.isEmpty {
            player.replaceCurrentItem(with: nil)
        } else if let url = URL(string: source) {
            player.replaceCurrentItem(with: AVPlayerItem(url: url))
        }
        observeEnd()
        report()
    }

    func setVolume(_ value: Double) { player.volume = Float(max(0, min(1, value))) }

    func setLoop(_ looping: Bool) {
        loops = looping
        observeEnd()
    }

    func close() {
        ticks?.invalidate()
        stopObservingEnd()
        observations.forEach { $0.invalidate() }
        player.pause()
        player.replaceCurrentItem(with: nil)
    }

    private func observeEnd() {
        stopObservingEnd()
        guard loops, let item = player.currentItem else { return }
        endObserver = NotificationCenter.default.addObserver(
            forName: .AVPlayerItemDidPlayToEndTime, object: item, queue: .main
        ) { [weak self] _ in
            self?.player.seek(to: .zero)
            self?.player.play()
        }
    }

    private func stopObservingEnd() {
        if let endObserver { NotificationCenter.default.removeObserver(endObserver) }
        endObserver = nil
    }

    private func updateTicks() {
        ticks?.invalidate()
        ticks = nil
        guard player.rate > 0 else { return }
        let timer = Timer(timeInterval: 0.2, repeats: true) { [weak self] _ in self?.report() }
        // `.common` goes on while the user scrolls.
        RunLoop.main.add(timer, forMode: .common)
        ticks = timer
    }

    private func report() {
        let position = player.currentTime().seconds
        let duration = player.currentItem?.duration.seconds ?? 0
        let known = duration.isFinite ? duration : 0
        onStatus(PlaybackStatus(
            position: position.isFinite ? position : 0,
            duration: known,
            // The Simulator does not always report `readyToPlay`.
            isLoaded: known > 0 || player.currentItem?.status == .readyToPlay,
            isPlaying: player.rate > 0 && player.error == nil
        ))
    }
}
