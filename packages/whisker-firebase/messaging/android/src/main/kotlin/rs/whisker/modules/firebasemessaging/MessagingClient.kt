package rs.whisker.modules.firebasemessaging

import android.Manifest
import android.app.NotificationManager
import android.content.pm.PackageManager
import android.os.Build
import androidx.activity.result.contract.ActivityResultContracts
import com.google.android.gms.tasks.Task
import com.google.firebase.messaging.FirebaseMessaging
import java.util.Locale
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.suspendCancellableCoroutine
import rs.whisker.module.ModuleContext
import rs.whisker.module.ModuleError
import rs.whisker.module.launchForResult

class MessagingClient(private val context: ModuleContext) : MessagingClientSpec() {
    private val messaging get() = FirebaseMessaging.getInstance()

    override suspend fun requestPermission(options: PermissionOptions): AuthorizationStatus {
        if (!isGranted()) {
            try {
                context.launchForResult(
                    ActivityResultContracts.RequestPermission(), Manifest.permission.POST_NOTIFICATIONS,
                )
            } catch (error: ModuleError.Host) {
                throw NativeError("no-activity", error.message)
            }
        }
        return authorizationStatus()
    }

    override suspend fun authorizationStatus(): AuthorizationStatus {
        val notifications = context.applicationContext.getSystemService(NotificationManager::class.java)
        val enabled = isGranted() && notifications?.areNotificationsEnabled() == true
        return if (enabled) AuthorizationStatus.Authorized else AuthorizationStatus.Denied
    }

    override suspend fun token(): String = finish { messaging.token }

    override suspend fun deleteToken() {
        finish { messaging.deleteToken() }
    }

    override fun apnsToken(): String? = null

    override suspend fun subscribe(topic: String) {
        finish { messaging.subscribeToTopic(topic) }
    }

    override suspend fun unsubscribe(topic: String) {
        finish { messaging.unsubscribeFromTopic(topic) }
    }

    override fun isAutoInitEnabled(): Boolean = attempt { messaging.isAutoInitEnabled }

    override fun setAutoInitEnabled(enabled: Boolean) = attempt { messaging.isAutoInitEnabled = enabled }

    /** Android shows no notification while the app is in the foreground. */
    override fun setForegroundPresentation(options: ForegroundPresentation) {}

    override suspend fun takeInitialMessage(): MessageData? =
        MessagingEvents.takeInitialMessage(context.currentActivity?.intent)

    override fun close() {}

    private fun isGranted(): Boolean = Build.VERSION.SDK_INT < 33 ||
        context.applicationContext.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) ==
        PackageManager.PERMISSION_GRANTED

    private suspend fun <T> finish(start: () -> Task<T>): T {
        val task = attempt(start)
        return suspendCancellableCoroutine { waiting ->
            task.addOnCompleteListener {
                if (it.isSuccessful) waiting.resume(it.result)
                else waiting.resumeWithException(it.exception.toNativeError())
            }
        }
    }

    private inline fun <T> attempt(body: () -> T): T =
        try {
            body()
        } catch (error: Exception) {
            throw error.toNativeError()
        }
}

class MessageListener(@Suppress("UNUSED_PARAMETER") context: ModuleContext) : MessageListenerSpec() {
    init {
        MessagingEvents.messages += this
    }

    fun receive(message: MessageData) = onMessage(message)

    override fun close() {
        MessagingEvents.messages -= this
    }
}

class TokenListener(@Suppress("UNUSED_PARAMETER") context: ModuleContext) : TokenListenerSpec() {
    init {
        MessagingEvents.tokens += this
    }

    fun receive(token: String) = onRefresh(token)

    override fun close() {
        MessagingEvents.tokens -= this
    }
}

class TapListener(@Suppress("UNUSED_PARAMETER") context: ModuleContext) : TapListenerSpec() {
    private val untaken = ArrayDeque<MessageData>()

    init {
        MessagingEvents.add(this)
    }

    fun receive(message: MessageData) {
        untaken += message
        onTap()
    }

    override fun take(): MessageData? = untaken.removeFirstOrNull()

    override fun close() = MessagingEvents.remove(this, untaken.lastOrNull())
}

/** FCM reports failures as IOExceptions whose message is a code such as SERVICE_NOT_AVAILABLE. */
private fun Exception?.toNativeError(): NativeError {
    val cause = generateSequence(this as Throwable?) { it.cause }.mapNotNull { it.message }
        .firstOrNull { it.matches(Regex("[A-Z_]+")) }
    val code = when {
        cause != null -> cause.lowercase(Locale.ROOT).replace('_', '-')
        this is IllegalArgumentException -> "invalid-argument"
        this is IllegalStateException -> "app-not-configured"
        else -> "unknown"
    }
    return NativeError(code, this?.message ?: "Messaging operation failed")
}
