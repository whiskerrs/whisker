package rs.whisker.runtime

/**
 * Gate for intents reaching the generated Activity.
 *
 * The Activity is exported, so any app can start it explicitly with an
 * arbitrary action and data. Only forward an intent when it is a VIEW intent
 * whose data the receiving Activity has itself declared through an
 * `ACTION_VIEW` intent filter — the `url_schemes` filter, or any filter a
 * project plugin adds (App Links, `https` OAuth redirects).
 */
internal object DeepLinkPolicy {
    const val ACTION_VIEW: String = "android.intent.action.VIEW"

    /**
     * @param receiver class name of the Activity that received the intent.
     * @param declaredHandlers class names (including alias targets) of this
     *   package's Activities whose `ACTION_VIEW` filters match the data.
     */
    fun accepts(action: String?, data: String?, receiver: String, declaredHandlers: Collection<String>): Boolean =
        action == ACTION_VIEW && !data.isNullOrEmpty() && receiver in declaredHandlers
}
