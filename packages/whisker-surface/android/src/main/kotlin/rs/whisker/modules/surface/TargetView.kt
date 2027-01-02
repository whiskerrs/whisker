package rs.whisker.modules.surface

import android.content.Context
import android.graphics.SurfaceTexture
import android.view.Surface
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.TextureView
import android.view.View
import android.widget.FrameLayout
import rs.whisker.module.FrameCallback
import rs.whisker.module.ViewContext

/** Only a frame calls Rust, except for `destroyed`, which cannot wait. */
class TargetView(private val context: ViewContext) :
    TargetViewSpec(), SurfaceHolder.Callback, TextureView.SurfaceTextureListener {
    private val container = Container(context.context)
    override val view: View get() = container

    private val onFrame = FrameCallback(::draw)
    private var frameRequested = false
    private var surface: Surface? = null
    private var isCreated = false
    private var width = 0
    private var height = 0
    private var texture = false
    private var target = createTarget()

    override fun setTextureView(textureView: Boolean) {
        if (textureView == texture) return
        destroy()
        texture = textureView
        container.removeView(target)
        target = createTarget()
        requestFrame()
    }

    override fun requestFrame() {
        if (frameRequested) return
        frameRequested = true
        context.requestFrame(onFrame)
    }

    private fun createTarget(): View {
        val view = if (texture) {
            TextureView(container.context).also { it.surfaceTextureListener = this }
        } else {
            SurfaceView(container.context).also { it.holder.addCallback(this) }
        }
        val fill = FrameLayout.LayoutParams.MATCH_PARENT
        container.addView(view, FrameLayout.LayoutParams(fill, fill))
        return view
    }

    private fun draw(time: Double) {
        frameRequested = false
        if (container.windowVisibility != View.VISIBLE) return
        val surface = surface ?: return
        val width = container.width
        val height = container.height
        if (width == 0 || height == 0) return
        val scale = container.resources.displayMetrics.density
        if (!isCreated) {
            isCreated = true
            created(surface, width, height, scale)
        } else if (width != this.width || height != this.height) {
            resized(width, height, scale)
        }
        this.width = width
        this.height = height
        if (frame(time) == true) requestFrame()
    }

    private fun destroy() {
        if (!isCreated) return
        isCreated = false
        destroyed()
    }

    override fun surfaceCreated(holder: SurfaceHolder) {
        surface = holder.surface
        requestFrame()
    }

    override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) =
        requestFrame()

    // The GPU surface must be gone before this returns, since the window is destroyed right after.
    override fun surfaceDestroyed(holder: SurfaceHolder) {
        destroy()
        surface = null
    }

    override fun onSurfaceTextureAvailable(texture: SurfaceTexture, width: Int, height: Int) {
        surface = Surface(texture)
        requestFrame()
    }

    override fun onSurfaceTextureSizeChanged(texture: SurfaceTexture, width: Int, height: Int) =
        requestFrame()

    override fun onSurfaceTextureDestroyed(texture: SurfaceTexture): Boolean {
        destroy()
        surface?.release()
        surface = null
        return true
    }

    override fun onSurfaceTextureUpdated(texture: SurfaceTexture) = Unit

    private inner class Container(context: Context) : FrameLayout(context) {
        // A SurfaceView that is 0x0 when its window comes back never asks for a surface again, so it
        // waits out a zero size as GONE, set before measuring so it is laid out at full size once VISIBLE.
        override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
            val empty = MeasureSpec.getSize(widthMeasureSpec) == 0 ||
                MeasureSpec.getSize(heightMeasureSpec) == 0
            (target as? SurfaceView)?.visibility = if (empty) GONE else VISIBLE
            super.onMeasure(widthMeasureSpec, heightMeasureSpec)
        }

        override fun onWindowVisibilityChanged(visibility: Int) {
            super.onWindowVisibilityChanged(visibility)
            if (visibility == VISIBLE) requestFrame()
        }
    }
}
