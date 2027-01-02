package rs.whisker.runtime

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Path
import android.graphics.Region
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import rs.whisker.runtime.paint.HostBoxShadow
import rs.whisker.runtime.paint.ResolvedBoxGeometry
import rs.whisker.runtime.paint.drawInsetBoxShadows
import rs.whisker.runtime.paint.drawOuterBoxShadows

private class CountingCanvas : Canvas(Bitmap.createBitmap(20, 20, Bitmap.Config.ARGB_8888)) {
    var saves = 0
    var clips = 0
    var paths = 0

    override fun save(): Int {
        saves++
        return super.save()
    }

    @Suppress("OVERRIDE_DEPRECATION", "DEPRECATION")
    override fun clipPath(path: Path, op: Region.Op): Boolean {
        clips++
        return super.clipPath(path, op)
    }

    override fun clipPath(path: Path): Boolean {
        clips++
        return super.clipPath(path)
    }

    override fun drawPath(path: Path, paint: android.graphics.Paint) {
        paths++
        super.drawPath(path, paint)
    }
}

@RunWith(AndroidJUnit4::class)
class BoxShadowRecordingTest {
    private val geometry = ResolvedBoxGeometry(10f, 10f, FloatArray(4), FloatArray(8))
    private val outer = HostBoxShadow(2f, 2f, 0f, 0f, Color.BLACK, inset = false)
    private val inset = HostBoxShadow(2f, 2f, 0f, 0f, Color.BLACK, inset = true)

    @Test
    fun noShadowsRecordNothing() {
        val canvas = CountingCanvas()
        drawOuterBoxShadows(canvas, geometry, emptyList())
        drawInsetBoxShadows(canvas, geometry, emptyList())
        assertEquals(0, canvas.saves)
        assertEquals(0, canvas.clips)
        assertEquals(0, canvas.paths)
    }

    @Test
    fun insetOnlyShadowsSkipTheOuterPass() {
        val canvas = CountingCanvas()
        drawOuterBoxShadows(canvas, geometry, listOf(inset))
        assertEquals(0, canvas.saves)
        drawInsetBoxShadows(canvas, geometry, listOf(inset))
        assertTrue(canvas.paths > 0)
    }

    @Test
    fun outerOnlyShadowsSkipTheInsetPass() {
        val canvas = CountingCanvas()
        drawInsetBoxShadows(canvas, geometry, listOf(outer))
        assertEquals(0, canvas.saves)
        drawOuterBoxShadows(canvas, geometry, listOf(outer))
        assertTrue(canvas.paths > 0)
    }
}
