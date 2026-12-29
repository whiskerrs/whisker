package rs.whisker.modules.firebasemessaging

import android.content.Intent
import androidx.activity.ComponentActivity
import androidx.core.util.Consumer
import com.google.firebase.messaging.FirebaseMessagingService
import com.google.firebase.messaging.RemoteMessage
import java.util.concurrent.CopyOnWriteArrayList
import rs.whisker.runtime.RuntimeAttachedListener
import rs.whisker.runtime.WhiskerAppContext

/** Android creates it for each message, also in a process where Rust does not run. */
class WhiskerMessagingService : FirebaseMessagingService() {
    override fun onMessageReceived(message: RemoteMessage) {
        val data = message.toData()
        MessagingEvents.messages.forEach { it.receive(data) }
    }

    override fun onNewToken(token: String) = MessagingEvents.tokens.forEach { it.receive(token) }
}

/** Kept for the life of the process. The service calls it on its own thread. */
internal object MessagingEvents {
    val messages = CopyOnWriteArrayList<MessageListener>()
    val tokens = CopyOnWriteArrayList<TokenListener>()
    private val taps = mutableListOf<TapListener>()

    /** A tap that no listener has received. */
    private var untaken: MessageData? = null
    private val seenIds = mutableSetOf<String>()

    private var activity: ComponentActivity? = null
    private val newIntents = Consumer<Intent> { intent ->
        messageIn(intent)?.let { message -> taps.toList().forEach { it.receive(message) } }
    }
    // The Activity that shows Whisker can change.
    private val attached = RuntimeAttachedListener {
        val current = WhiskerAppContext.shared.currentActivity as? ComponentActivity
        if (current != null && current !== activity) {
            activity?.removeOnNewIntentListener(newIntents)
            current.addOnNewIntentListener(newIntents)
            activity = current
        }
    }

    fun add(listener: TapListener) {
        taps += listener
        if (taps.size == 1) WhiskerAppContext.shared.addOnRuntimeAttachedListener(attached)
    }

    fun remove(listener: TapListener, last: MessageData?) {
        taps -= listener
        if (taps.isNotEmpty()) return
        WhiskerAppContext.shared.removeOnRuntimeAttachedListener(attached)
        activity?.removeOnNewIntentListener(newIntents)
        activity = null
        if (last != null) untaken = last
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
