package rs.whisker.modules.video

import android.view.View
import androidx.media3.common.MediaItem
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.ui.PlayerView
import rs.whisker.module.ViewContext

class Video(private val context: ViewContext) : VideoSpec() {
    private var player: ExoPlayer? = null

    override val view = PlayerView(context.context).apply {
        useController = false
        addOnAttachStateChangeListener(object : View.OnAttachStateChangeListener {
            override fun onViewAttachedToWindow(view: View) {}

            override fun onViewDetachedFromWindow(view: View) {
                // Moving the View to another parent detaches it for a moment.
                view.post { if (!view.isAttachedToWindow) player?.pause() }
            }
        })
    }

    override fun setSrc(src: String) {
        release()
        if (src.isEmpty()) return
        player = ExoPlayer.Builder(context.context).build().apply {
            view.player = this
            setMediaItem(MediaItem.fromUri(src))
            prepare()
            playWhenReady = true
        }
    }

    override fun play() {
        player?.play()
    }

    override fun pause() {
        player?.pause()
    }

    override fun seek(seconds: Double) {
        player?.seekTo((seconds.coerceAtLeast(0.0) * 1000.0).toLong())
    }

    override fun close() = release()

    private fun release() {
        view.player = null
        player?.release()
        player = null
    }
}
