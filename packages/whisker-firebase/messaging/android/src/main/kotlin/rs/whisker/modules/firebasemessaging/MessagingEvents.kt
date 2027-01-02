package rs.whisker.modules.firebasemessaging

import android.app.Activity
import android.app.ActivityManager
import android.content.Intent
import android.os.Bundle
import android.util.Log
import androidx.activity.ComponentActivity
import androidx.core.util.Consumer
import com.google.firebase.messaging.FirebaseMessagingService
import com.google.firebase.messaging.RemoteMessage
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeoutOrNull
import rs.whisker.module.AppEvents
import rs.whisker.module.ModuleError

/** Android creates it for each message, also in a process where Rust does not run. */
class WhiskerMessagingService : FirebaseMessagingService() {
    override fun onMessageReceived(message: RemoteMessage) {
        val data = message.toData()
        if (isInForeground()) {
            MessagingEvents.messages.forEach { it.receive(data) }
        } else {
            // Android can stop the process once this returns.
            runBlocking { handleInBackground(data) }
        }
    }

    override fun onNewToken(token: String) = MessagingEvents.tokens.forEach { it.receive(token) }

    private suspend fun handleInBackground(message: MessageData) {
        val problem = try {
            when (withTimeoutOrNull(BACKGROUND_LIMIT) { MessagingClientSpec.onBackgroundMessage(this@WhiskerMessagingService, message) }) {
                true -> return
                false -> "the app has no `background_handler!`"
                null -> "`background_handler!` did not finish within $BACKGROUND_LIMIT"
            }
        } catch (error: ModuleError) {
            error.message
        } catch (error: IllegalStateException) {
            // An app that embeds a WhiskerView has not started one yet.
            error.message
        }
        Log.w("WhiskerFirebase", "A background message was not handled: $problem")
    }

    /** As Firebase decides whether to show a notification itself. */
    private fun isInForeground(): Boolean {
        val state = ActivityManager.RunningAppProcessInfo()
        ActivityManager.getMyMemoryState(state)
        return state.importance == ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND
    }

    private companion object {
        /** Firebase asks for `onMessageReceived` to return within it. */
        val BACKGROUND_LIMIT = 20.seconds
    }
}

/** Kept for the life of the process. The service calls it on its own thread. */
internal object MessagingEvents : AppEvents {
    val messages = CopyOnWriteArrayList<MessageListener>()
    val tokens = CopyOnWriteArrayList<TokenListener>()
    private val taps = mutableListOf<TapListener>()

    /** A tap that no listener has received. */
    private var untaken: MessageData? = null
    private val seenIds = mutableSetOf<String>()

    private val newIntents = Consumer<Intent> { intent ->
        if (taps.isEmpty()) return@Consumer
        messageIn(intent)?.let { message -> taps.toList().forEach { it.receive(message) } }
    }

    override fun onActivityPreCreated(activity: Activity, savedInstanceState: Bundle?) {
        (activity as? ComponentActivity)?.addOnNewIntentListener(newIntents)
    }

    fun add(listener: TapListener) {
        taps += listener
    }

    fun remove(listener: TapListener, last: MessageData?) {
        taps -= listener
        if (taps.isEmpty() && last != null) untaken = last
    }

    fun takeInitialMessage(launch: Intent?): MessageData? =
        (untaken ?: launch?.let(::messageIn)).also { untaken = null }

    /** A tap on a notification starts the Activity with the message as its extras. */
    private fun messageIn(intent: Intent): MessageData? {
        val extras = intent.extras ?: return null
        val id = extras.getString("google.message_id") ?: extras.getString("message_id")
        return if (id != null && seenIds.add(id)) RemoteMessage(extras).toData() else null
    }
}

private fun RemoteMessage.toData() = MessageData(
    messageId = messageId,
    from = from,
    collapseKey = collapseKey,
    sentMillis = sentTime,
    data = data,
    notification = notification?.let {
        NotificationData(title = it.title, body = it.body, imageUrl = it.imageUrl?.toString())
    },
)
