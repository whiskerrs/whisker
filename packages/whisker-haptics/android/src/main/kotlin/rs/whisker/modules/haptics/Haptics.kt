package rs.whisker.modules.haptics

import android.content.Context
import android.os.Build
import android.os.VibrationEffect
import android.os.Vibrator
import android.os.VibratorManager
import rs.whisker.module.ModuleContext

/** Needs `android.permission.VIBRATE`, which the plugin of this crate adds. */
class Haptics(context: ModuleContext) : HapticsSpec() {
    private val vibrator: Vibrator =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            val manager = context.applicationContext
                .getSystemService(Context.VIBRATOR_MANAGER_SERVICE) as VibratorManager
            manager.defaultVibrator
        } else {
            @Suppress("DEPRECATION")
            context.applicationContext.getSystemService(Context.VIBRATOR_SERVICE) as Vibrator
        }

    override fun impact(style: ImpactStyle) = when (style) {
        ImpactStyle.Light ->
            predefined(VibrationEffect.EFFECT_TICK, fallbackMs = 10, fallbackAmplitude = 100)
        ImpactStyle.Medium ->
            predefined(VibrationEffect.EFFECT_CLICK, fallbackMs = 20, fallbackAmplitude = 180)
        ImpactStyle.Heavy ->
            predefined(VibrationEffect.EFFECT_HEAVY_CLICK, fallbackMs = 30, fallbackAmplitude = 255)
    }

    override fun selection() =
        predefined(VibrationEffect.EFFECT_TICK, fallbackMs = 5, fallbackAmplitude = 80)

    /** Android has no predefined effects for these, so each one is a short pattern. */
    override fun notification(kind: NotificationType) = when (kind) {
        NotificationType.Success ->
            waveform(longArrayOf(0, 20, 40, 20), intArrayOf(0, 150, 0, 220))
        NotificationType.Warning ->
            waveform(longArrayOf(0, 60), intArrayOf(0, 180))
        NotificationType.Error ->
            waveform(longArrayOf(0, 40, 60, 40, 60, 40), intArrayOf(0, 255, 0, 255, 0, 255))
    }

    override fun close() {}

    private fun predefined(effect: Int, fallbackMs: Long, fallbackAmplitude: Int) = when {
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q ->
            vibrator.vibrate(VibrationEffect.createPredefined(effect))
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.O ->
            vibrator.vibrate(VibrationEffect.createOneShot(fallbackMs, fallbackAmplitude))
        else -> {
            @Suppress("DEPRECATION")
            vibrator.vibrate(fallbackMs)
        }
    }

    private fun waveform(timingsMs: LongArray, amplitudes: IntArray) =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            vibrator.vibrate(VibrationEffect.createWaveform(timingsMs, amplitudes, -1))
        } else {
            @Suppress("DEPRECATION")
            vibrator.vibrate(timingsMs, -1)
        }
}
