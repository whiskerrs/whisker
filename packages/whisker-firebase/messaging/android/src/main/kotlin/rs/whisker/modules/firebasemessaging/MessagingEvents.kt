package rs.whisker.modules.firebasemessaging

import android.app.Activity
import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.core.util.Consumer
import com.google.firebase.messaging.FirebaseMessagingService
import com.google.firebase.messaging.RemoteMessage
import java.util.concurrent.CopyOnWriteArrayList
import rs.whisker.module.AppEvents

/** Android creates it for each message, also in a process where Rust does not run. */
class WhiskerMessagingService : FirebaseMessagingService() {
    override fun onMessageReceived(message: RemoteMessage) {
        val data = message.toData()
        MessagingEvents.messages.forEach { it.receive(data) }
    }

    override fun onNewToken(token: String) = MessagingEvents.tokens.forEach { it.receive(token) }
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
