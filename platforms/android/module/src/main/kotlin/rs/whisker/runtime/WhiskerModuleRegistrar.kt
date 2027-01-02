package rs.whisker.runtime

import android.content.Context
import android.util.Log
import android.view.View
import java.util.concurrent.ConcurrentHashMap

public typealias WhiskerElementEventSink = (WhiskerEventBinding, WhiskerValue) -> Unit

/** Taffy available-space constraint on one measurement axis. */
public enum class WhiskerAvailableSpace { DEFINITE, MIN_CONTENT, MAX_CONTENT }

public data class WhiskerMeasureRequest(
    val availableWidth: Float?, val availableHeight: Float?,
    val availableWidthKind: WhiskerAvailableSpace,
    val availableHeightKind: WhiskerAvailableSpace,
    val knownWidth: Float?, val knownHeight: Float?,
    val payloadVersion: Int, val payload: WhiskerValue,
)

public data class WhiskerMeasuredSize(val width: Float, val height: Float)

/** Decoded `SetText` payload passed to the Host element implementation. */
public data class WhiskerTextContent(
    public val value: String,
    public val paragraph: WhiskerParagraph? = null,
    public val preparedContent: Long = 0,
    public val fontSize: Float,
    public val fontWeight: Int,
    public val fontFamilies: List<String> = listOf("system"),
    public val fontStyle: WhiskerFontStyle = WhiskerFontStyle.NORMAL,
    public val lineHeight: Float? = null,
    public val letterSpacing: Float = 0f,
    public val fontFeatures: List<WhiskerFontFeature> = emptyList(),
    public val fontVariations: List<WhiskerFontVariation> = emptyList(),
    public val fontOpticalSizing: WhiskerFontOpticalSizing = WhiskerFontOpticalSizing.NONE,
    public val color: Int,
    public val direction: WhiskerTextDirection = WhiskerTextDirection.AUTO,
    public val alignment: WhiskerTextAlignment = WhiskerTextAlignment.START,
    public val indent: WhiskerTextIndent = WhiskerTextIndent(),
    public val wrap: Boolean = true,
    public val wordBreak: WhiskerTextWordBreak = WhiskerTextWordBreak.NORMAL,
    public val maxLines: Int = 0,
    public val overflow: WhiskerTextOverflow = WhiskerTextOverflow.CLIP,
    public val decoration: WhiskerTextDecoration? = null,
    public val shadow: WhiskerTextShadow? = null,
)

/** Resolved inherited text style delivered independently from text content. */
public data class WhiskerTextStyle(
    public val fontSize: Float,
    public val fontWeight: Int,
    public val fontFamilies: List<String> = listOf("system"),
    public val fontStyle: WhiskerFontStyle = WhiskerFontStyle.NORMAL,
    public val lineHeight: Float? = null,
    public val letterSpacing: Float = 0f,
    public val fontFeatures: List<WhiskerFontFeature> = emptyList(),
    public val fontVariations: List<WhiskerFontVariation> = emptyList(),
    public val fontOpticalSizing: WhiskerFontOpticalSizing = WhiskerFontOpticalSizing.NONE,
    public val color: Int,
    public val direction: WhiskerTextDirection = WhiskerTextDirection.AUTO,
    public val alignment: WhiskerTextAlignment = WhiskerTextAlignment.START,
    public val decoration: WhiskerTextDecoration? = null,
    public val shadow: WhiskerTextShadow? = null,
)

public fun WhiskerTextContent.styleSnapshot(): WhiskerTextStyle = WhiskerTextStyle(
    fontSize = fontSize,
    fontWeight = fontWeight,
    fontFamilies = fontFamilies,
    fontStyle = fontStyle,
    lineHeight = lineHeight,
    letterSpacing = letterSpacing,
    fontFeatures = fontFeatures,
    fontVariations = fontVariations,
    fontOpticalSizing = fontOpticalSizing,
    color = color,
    direction = direction,
    alignment = alignment,
    decoration = decoration,
    shadow = shadow,
)

public data class WhiskerFontFeature(public val tag: String, public val value: Long)
public data class WhiskerFontVariation(public val tag: String, public val value: Float)
public enum class WhiskerFontOpticalSizing { AUTO, NONE }
public enum class WhiskerFontStyle { NORMAL, ITALIC, OBLIQUE }

public enum class WhiskerTextDirection { AUTO, LEFT_TO_RIGHT, RIGHT_TO_LEFT }

public enum class WhiskerTextAlignment { START, END, LEFT, RIGHT, CENTER }

public enum class WhiskerTextWordBreak { NORMAL, BREAK_ALL, KEEP_ALL }

public enum class WhiskerTextOverflow { CLIP, ELLIPSIS }

/** First-line indentation; percentage is relative to the final Text width. */
public data class WhiskerTextIndent(
    public val logicalPixels: Float = 0f,
    public val percentage: Float = 0f,
)

/** One inherited Whisker text decoration. */
public data class WhiskerTextDecoration(
    public val line: WhiskerTextDecorationLine,
    public val style: WhiskerTextDecorationStyle,
    public val color: Int,
)

public enum class WhiskerTextDecorationLine { UNDERLINE, LINE_THROUGH }

public enum class WhiskerTextDecorationStyle { SOLID, DOUBLE, DOTTED, DASHED, WAVY }

/** One resolved shadow painted behind native text glyphs. */
public data class WhiskerTextShadow(
    public val offsetX: Float,
    public val offsetY: Float,
    public val blurRadius: Float,
    public val color: Int,
)

/** One native View mounted for a retained Whisker node. */
public class WhiskerMountedElement internal constructor(
    context: Context,
    element: WhiskerBoundElement,
    private var eventSink: WhiskerElementEventSink,
) {
    public val registration: WhiskerElementRegistration = element.registration
    public val view: View = element.factory.makeView(context)
    private val factory = element.factory
    private val properties = element.properties
    private val commands = element.commands
    private val eventsByName = element.registration.events.associateBy { it.name }
    private var eventMask: Long = 0

    init {
        installEventSink()
    }

    private fun installEventSink() {
        (view as? WhiskerEventSource)?.installWhiskerEventSink { name, detail ->
            val event = eventsByName[name] ?: return@installWhiskerEventSink
            val bit = 1L shl (event.id - 1)
            if (eventMask and bit != 0L) eventSink(event, detail)
        }
    }

    public fun setProperty(id: Int, value: WhiskerValue) {
        properties[id]?.set?.invoke(view, value)
    }

    /** Clear is a protocol operation and is intentionally not `WhiskerValue.Null`. */
    public fun clearProperty(id: Int) {
        properties[id]?.clear?.invoke(view)
    }

    public fun invokeCommand(id: Int, parameters: WhiskerValue) {
        commands[id]?.invoke(view, parameters)
    }

    public fun setEventMask(mask: Long) { eventMask = mask }

    public fun setText(content: WhiskerTextContent): Boolean {
        val update = factory.textUpdater ?: return false
        update(view, content)
        return true
    }

    public fun setTextStyle(style: WhiskerTextStyle): Boolean {
        val update = factory.textStyleUpdater ?: return false
        update(view, style)
        return true
    }

    public fun childrenHost(): android.view.ViewGroup? = factory.childrenHost?.invoke(view)

    /** Resets protocol-owned state before a built-in presentation is reused. */
    public fun prepareForReuse(eventSink: WhiskerElementEventSink) {
        properties.values.forEach { it.clear(view) }
        view.visibility = View.VISIBLE
        eventMask = 0
        this.eventSink = eventSink
        installEventSink()
    }

    public fun dispose() { (view as? WhiskerEventSource)?.installWhiskerEventSink(null) }
}

/** Host-owned declaration. It contains names and behavior, never Rust IDs. */
public class WhiskerElementFactory(
    public val name: String,
    internal val textUpdater: ((View, WhiskerTextContent) -> Unit)? = null,
    internal val textStyleUpdater: ((View, WhiskerTextStyle) -> Unit)? = null,
    internal val childrenHost: ((View) -> android.view.ViewGroup)? = null,
    internal val measurer: ((WhiskerMeasureRequest) -> WhiskerMeasuredSize?)? = null,
    internal val makeView: (Context) -> View,
) {
    init {
        require(name.isNotEmpty() && '@' !in name) {
            "Host element name must be non-empty and versionless"
        }
    }

}

internal class WhiskerElementProperty(
    val clear: (View) -> Unit,
    val set: (View, WhiskerValue) -> Unit,
)

internal typealias WhiskerElementCommand = (View, WhiskerValue) -> Unit

private data class WhiskerDeclaredElement(
    val factory: WhiskerElementFactory,
    val properties: Map<String, WhiskerElementProperty>,
    val events: Set<String>,
    val commands: Map<String, WhiskerElementCommand>,
)

internal data class WhiskerBoundElement(
    val registration: WhiskerElementRegistration,
    val factory: WhiskerElementFactory,
    val properties: Map<Int, WhiskerElementProperty>,
    val commands: Map<Int, WhiskerElementCommand>,
)

/** One surface's immutable-after-bootstrap mapping from Rust IDs to Host declarations. */
public class WhiskerElementBindings private constructor() {
    @Volatile private var boundByType: Map<Int, WhiskerBoundElement> = emptyMap()

    internal fun publish(bindings: Map<Int, WhiskerBoundElement>) {
        boundByType = bindings
    }

    public fun mount(
        elementType: Int,
        context: Context,
        eventSink: WhiskerElementEventSink,
    ): WhiskerMountedElement? {
        val element = boundByType[elementType] ?: return null
        return WhiskerMountedElement(context, element, eventSink)
    }

    public fun measure(elementType: Int, request: WhiskerMeasureRequest): WhiskerMeasuredSize? =
        boundByType[elementType]?.factory?.measurer?.invoke(request)

    public fun registration(elementType: Int): WhiskerElementRegistration? =
        boundByType[elementType]?.registration

    /** Constant-time validation for compact property operations on this surface. */
    public fun hasProperty(elementType: Int, property: Int): Boolean =
        boundByType[elementType]?.properties?.containsKey(property) == true

    /** Constant-time validation for compact command operations on this surface. */
    public fun hasCommand(elementType: Int, command: Int): Boolean =
        boundByType[elementType]?.commands?.containsKey(command) == true

    internal companion object {
        fun empty(): WhiskerElementBindings = WhiskerElementBindings()
    }
}

/** Process-wide Host declarations used to negotiate independent surface-local binding tables. */
public object WhiskerElementRegistry {
    private const val LOG_TAG = "WhiskerElementRegistry"
    private val declarations = ConcurrentHashMap<String, WhiskerDeclaredElement>()

    @JvmStatic
    public fun newBindings(): WhiskerElementBindings = WhiskerElementBindings.empty()

    @JvmStatic
    public fun register(factory: WhiskerElementFactory) {
        register(factory, emptyMap(), emptySet(), emptyMap())
    }

    internal fun register(
        factory: WhiskerElementFactory,
        properties: Map<String, WhiskerElementProperty>,
        events: Set<String>,
        commands: Map<String, WhiskerElementCommand>,
    ) {
        require(declarations.putIfAbsent(factory.name, WhiskerDeclaredElement(factory, properties, events, commands)) == null) {
            "element factory already registered for ${factory.name}"
        }
    }

    /** Match Host strings to Rust registrations and compile compact dispatch tables. */
    @JvmStatic
    public fun bind(
        target: WhiskerElementBindings,
        registrations: List<WhiskerElementRegistration>,
    ): Boolean {
        fun reject(message: String): Boolean {
            Log.e(LOG_TAG, "Host element bootstrap rejected: $message")
            return false
        }

        val byType = LinkedHashMap<Int, WhiskerBoundElement>()
        val byName = LinkedHashMap<String, WhiskerBoundElement>()
        for (registration in registrations) {
            val declaration = declarations[registration.name]
                ?: return reject("no Host declaration for `${registration.name}`")
            if (registration.childPolicy.acceptsPlainText != (declaration.factory.textUpdater != null)) {
                return reject("child policy mismatch for `${registration.name}`: Rust=${registration.childPolicy}, Host text updater=${declaration.factory.textUpdater != null}")
            }
            if (registration.textStyle != (declaration.factory.textStyleUpdater != null)) {
                return reject("text-style capability mismatch for `${registration.name}`: Rust=${registration.textStyle}, Host=${declaration.factory.textStyleUpdater != null}")
            }
            val needsHostMeasurer = registration.measurement == WhiskerMeasurement.ReplacedContent ||
                registration.measurement == WhiskerMeasurement.Custom
            if (needsHostMeasurer != (declaration.factory.measurer != null)) {
                return reject("measurement capability mismatch for `${registration.name}`: Rust=${registration.measurement}, Host measurer=${declaration.factory.measurer != null}")
            }
            val rustProps = registration.properties.associateBy { it.name }
            if (rustProps.keys != declaration.properties.keys) {
                return reject("property mismatch for `${registration.name}`: Rust=${rustProps.keys.sorted()}, Host=${declaration.properties.keys.sorted()}")
            }
            val rustEvents = registration.events.map { it.name }.toSet()
            if (rustEvents != declaration.events) {
                return reject("event mismatch for `${registration.name}`: Rust=${rustEvents.sorted()}, Host=${declaration.events.sorted()}")
            }
            val rustCommands = registration.commands.map { it.name }.toSet()
            if (rustCommands != declaration.commands.keys) {
                return reject("command mismatch for `${registration.name}`: Rust=${rustCommands.sorted()}, Host=${declaration.commands.keys.sorted()}")
            }
            val properties = registration.properties.associate { property ->
                property.id to requireNotNull(declaration.properties[property.name])
            }
            val commands = registration.commands.associate { command ->
                command.id to requireNotNull(declaration.commands[command.name])
            }
            val bound = WhiskerBoundElement(registration, declaration.factory, properties, commands)
            if (byType.put(registration.elementType, bound) != null) {
                return reject("duplicate Rust element type ${registration.elementType}")
            }
            if (byName.put(registration.name, bound) != null) {
                return reject("duplicate Rust element name `${registration.name}`")
            }
        }
        target.publish(byType)
        return true
    }
}
