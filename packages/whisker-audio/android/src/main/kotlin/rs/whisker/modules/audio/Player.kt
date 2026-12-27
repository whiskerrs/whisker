package rs.whisker.modules.audio

import android.os.Handler
import android.os.Looper
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player as MediaPlayer
import androidx.media3.exoplayer.ExoPlayer
import rs.whisker.module.ModuleContext

class Player(context: ModuleContext, source: String) : PlayerSpec() {
    private val exo = ExoPlayer.Builder(context.applicationContext).build()
    private val main = Handler(Looper.getMainLooper())
    private val tick = object : Runnable {
        override fun run() {
            report()
            main.postDelayed(this, 200)
        }
    }

    init {
        if (source.isNotEmpty()) setSource(source)
        exo.addListener(object : MediaPlayer.Listener {
            override fun onIsPlayingChanged(isPlaying: Boolean) {
                report()
                main.removeCallbacks(tick)
                if (isPlaying) main.post(tick)
            }

            override fun onPlaybackStateChanged(state: Int) = report()

            override fun onPlayerError(error: PlaybackException) = report()
        })
        report()
    }

    override fun play() = exo.play()

    override fun pause() = exo.pause()

    override fun stop() {
        exo.pause()
        exo.seekTo(0)
    }

    override fun seekTo(positionSeconds: Double) = exo.seekTo((positionSeconds * 1000).toLong())

    override fun setSource(source: String) {
        exo.setMediaItem(MediaItem.fromUri(source))
        exo.prepare()
    }

    override fun setVolume(value: Double) {
        exo.volume = value.toFloat().coerceIn(0f, 1f)
    }

    override fun setLoop(looping: Boolean) {
        exo.repeatMode = if (looping) MediaPlayer.REPEAT_MODE_ONE else MediaPlayer.REPEAT_MODE_OFF
    }

    override fun close() {
        main.removeCallbacks(tick)
        exo.release()
    }

    private fun report() {
        val duration = exo.duration
        onStatus(
            PlaybackStatus(
                position = exo.currentPosition / 1000.0,
                duration = if (duration == C.TIME_UNSET) 0.0 else duration / 1000.0,
                isLoaded = exo.playbackState == MediaPlayer.STATE_READY ||
                    exo.playbackState == MediaPlayer.STATE_BUFFERING,
                isPlaying = exo.isPlaying,
            )
        )
    }
}
