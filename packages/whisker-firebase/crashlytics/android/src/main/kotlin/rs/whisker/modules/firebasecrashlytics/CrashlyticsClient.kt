package rs.whisker.modules.firebasecrashlytics

import com.google.firebase.crashlytics.FirebaseCrashlytics
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.suspendCancellableCoroutine
import rs.whisker.module.ModuleContext

/** A Rust error report; Crashlytics groups non-fatals by the exception class and stack. */
class RustError(name: String, reason: String) : Exception("$name: $reason")

class RustPanic(message: String) : RuntimeException(message)

class CrashlyticsClient(@Suppress("UNUSED_PARAMETER") context: ModuleContext) : CrashlyticsClientSpec() {
    private val crashlytics get() = FirebaseCrashlytics.getInstance()

    override fun log(message: String) = attempt { crashlytics.log(message) }

    override fun setUserId(id: String) = attempt { crashlytics.setUserId(id) }

    override fun setCustomKey(key: String, value: CustomValue) = attempt {
        when (value) {
            is CustomValue.String -> crashlytics.setCustomKey(key, value.value)
            is CustomValue.Integer -> crashlytics.setCustomKey(key, value.value)
            is CustomValue.Double -> crashlytics.setCustomKey(key, value.value)
            is CustomValue.Bool -> crashlytics.setCustomKey(key, value.value)
        }
    }

    override fun recordError(report: Report) =
        attempt { crashlytics.recordException(RustError(report.name, report.reason).at(report)) }

    /**
     * `recordException` writes on a background executor that the abort would cut short. The
     * uncaught-exception handler records synchronously and ends the process.
     */
    override fun recordPanic(report: Report) = endWith(RustPanic(report.reason).at(report))

    override fun isCollectionEnabled(): Boolean = attempt { crashlytics.isCrashlyticsCollectionEnabled }

    override fun setCollectionEnabled(enabled: Boolean) =
        attempt { crashlytics.isCrashlyticsCollectionEnabled = enabled }

    override suspend fun checkForUnsentReports(): Boolean {
        val task = attempt { crashlytics.checkForUnsentReports() }
        return suspendCancellableCoroutine { waiting ->
            task.addOnCompleteListener {
                if (it.isSuccessful) waiting.resume(it.result == true)
                else waiting.resumeWithException(it.exception.toNativeError())
            }
        }
    }

    override fun sendUnsentReports() = attempt { crashlytics.sendUnsentReports() }

    override fun deleteUnsentReports() = attempt { crashlytics.deleteUnsentReports() }

    override fun didCrashOnPreviousExecution(): Boolean = attempt { crashlytics.didCrashOnPreviousExecution() }

    /** Whisker turns exceptions into Rust errors, so this one goes straight to the handler. */
    override fun crash() = endWith(RuntimeException("Whisker Firebase Crashlytics test crash"))

    override fun close() {}

    private fun endWith(thrown: Throwable) {
        val thread = Thread.currentThread()
        thread.uncaughtExceptionHandler?.uncaughtException(thread, thrown)
    }

    private fun <T : Throwable> T.at(report: Report): T = apply {
        if (report.frames.isEmpty()) return@apply
        stackTrace = Array(report.frames.size) { index ->
            val frame = report.frames[index]
            val owner = frame.symbol.substringBeforeLast("::", "rust")
            StackTraceElement(owner, frame.symbol.substringAfterLast("::"), frame.file, frame.line?.toInt() ?: -1)
        }
    }

    private inline fun <T> attempt(body: () -> T): T =
        try {
            body()
        } catch (error: Exception) {
            throw error.toNativeError()
        }

    private fun Exception?.toNativeError(): NativeError {
        val code = when (this) {
            is IllegalArgumentException -> "invalid-argument"
            is IllegalStateException -> "app-not-configured"
            else -> "unknown"
        }
        return NativeError(code, this?.message ?: "Crashlytics operation failed")
    }
}
