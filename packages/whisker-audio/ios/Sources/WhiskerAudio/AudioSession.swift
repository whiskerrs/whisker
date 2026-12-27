import AVFoundation
import WhiskerModule

/// The settings that every player created from now on uses.
final class AudioSession: AudioSessionSpec {
    private static var playsInSilentMode = true
    private static var interruptionMode = InterruptionMode.doNotMix

    init(context: ModuleContext) {}

    func setMode(_ playsInSilentMode: Bool, _ interruptionMode: InterruptionMode) {
        Self.playsInSilentMode = playsInSilentMode
        Self.interruptionMode = interruptionMode
    }

    func close() {}

    /// Without an active session, `AVPlayer` reports that it plays but its time stays at 0 and
    /// nothing is heard.
    static func activate() {
        let session = AVAudioSession.sharedInstance()
        do {
            try session.setCategory(category, mode: .default, options: options)
            try session.setActive(true)
        } catch {
            NSLog("[whisker-audio] AVAudioSession activate failed: \(error)")
        }
    }

    private static var category: AVAudioSession.Category {
        if playsInSilentMode { return .playback }
        return interruptionMode == .mixWithOthers ? .ambient : .soloAmbient
    }

    private static var options: AVAudioSession.CategoryOptions {
        guard playsInSilentMode else { return [] }
        switch interruptionMode {
        case .mixWithOthers: return .mixWithOthers
        case .duckOthers: return .duckOthers
        case .doNotMix: return []
        }
    }
}
