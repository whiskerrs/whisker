package rs.whisker.modules.audio

import rs.whisker.module.ModuleContext

class AudioSession(@Suppress("UNUSED_PARAMETER") context: ModuleContext) : AudioSessionSpec() {
    // TODO: honor both settings. Playback ignores the ringer mode and requests no audio focus, so
    // it always mixes with other apps.
    override fun setMode(playsInSilentMode: Boolean, interruptionMode: InterruptionMode) = Unit

    override fun close() = Unit
}
