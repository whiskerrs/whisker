package rs.whisker.runtime

import android.graphics.Typeface
import android.os.Build
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import rs.whisker.module.ModuleGlue

/** The elements that Whisker itself makes, matched to their Rust registrations by name. */
public object WhiskerBuiltInElements {
    public const val VIEW: String = "whisker.ui/View"
    public const val TEXT: String = "whisker.ui/Text"
    public const val SCROLL_VIEW: String = "whisker.ui/ScrollView"
    public const val MODULE_VIEW: String = "whisker.ui/ModuleView"

    /** A View of a module that contains elements. */
    public const val MODULE_CONTAINER: String = "whisker.ui/ModuleContainer"

    private fun view(): WhiskerElementFactory = WhiskerElementFactory(
        name = VIEW,
        makeView = ::WhiskerContainerView,
    )

    /** The scene places the View of a module instead of what this makes. */
    private fun moduleView(): WhiskerElementFactory = WhiskerElementFactory(
        name = MODULE_VIEW,
        measurer = ModuleGlue::measure,
        makeView = ::View,
    )

    /** The scene places the View of a module instead of what this makes. */
    private fun moduleContainer(): WhiskerElementFactory = WhiskerElementFactory(
        name = MODULE_CONTAINER,
        makeView = ::View,
    )

    private fun text(): WhiskerElementFactory =
        WhiskerElementFactory(
            name = TEXT,
            textUpdater = { view, content ->
                require(view is WhiskerTextView) { "$TEXT factory must create WhiskerTextView" }
                val density = view.resources.displayMetrics.density
                view.setTextSize(TypedValue.COMPLEX_UNIT_PX, content.fontSize * density)
                view.setTextColor(content.color)
                val baseTypeface = resolveWhiskerTypeface(content.fontFamilies)
                view.typeface = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
                    Typeface.create(
                        baseTypeface,
                        content.fontWeight.coerceIn(1, 1000),
                        content.fontStyle != WhiskerFontStyle.NORMAL,
                    )
                } else {
                    val style = (if (content.fontWeight >= 600) Typeface.BOLD else 0) or
                        (if (content.fontStyle != WhiskerFontStyle.NORMAL) Typeface.ITALIC else 0)
                    Typeface.create(baseTypeface, style)
                }
                view.letterSpacing = if (content.fontSize > 0f) {
                    content.letterSpacing / content.fontSize
                } else {
                    0f
                }
                view.setLineSpacing(0f, 1f)
                view.setWhiskerText(content)
                view.textDirection = when (content.direction) {
                    WhiskerTextDirection.AUTO -> View.TEXT_DIRECTION_FIRST_STRONG
                    WhiskerTextDirection.LEFT_TO_RIGHT -> View.TEXT_DIRECTION_LTR
                    WhiskerTextDirection.RIGHT_TO_LEFT -> View.TEXT_DIRECTION_RTL
                }
                view.gravity = Gravity.TOP or when (content.alignment) {
                    WhiskerTextAlignment.START -> Gravity.START
                    WhiskerTextAlignment.END -> Gravity.END
                    WhiskerTextAlignment.LEFT -> Gravity.LEFT
                    WhiskerTextAlignment.RIGHT -> Gravity.RIGHT
                    WhiskerTextAlignment.CENTER -> Gravity.CENTER_HORIZONTAL
                }
                view.whiskerDecoration = content.decoration
                content.shadow?.let { shadow ->
                    val density = view.resources.displayMetrics.density
                    view.setShadowLayer(
                        shadow.blurRadius * density,
                        shadow.offsetX * density,
                        shadow.offsetY * density,
                        shadow.color,
                    )
                } ?: view.setShadowLayer(0f, 0f, 0f, 0)
            },
        ) { context ->
            WhiskerTextView(context).apply {
                // API 28+ can size lines from fallback fonts directly. Older
                // Android releases need font padding as the conservative
                // fallback, otherwise CJK glyph descenders can be clipped.
                includeFontPadding = Build.VERSION.SDK_INT < Build.VERSION_CODES.P
                gravity = Gravity.TOP or Gravity.START
            }
        }

    private fun scrollView(): WhiskerElementFactory =
        WhiskerElementFactory(
            name = SCROLL_VIEW,
            childrenHost = { view ->
                require(view is WhiskerScrollContainerView) {
                    "$SCROLL_VIEW factory must create WhiskerScrollContainerView"
                }
                view.contentView
            },
        ) { context ->
            WhiskerScrollContainerView(context)
        }

    /** Must run once, before the first `WhiskerView` is on screen. */
    @JvmStatic
    public fun install() {
        WhiskerElementRegistry.register(view())
        WhiskerElementRegistry.register(moduleView())
        WhiskerElementRegistry.register(moduleContainer())
        WhiskerElementRegistry.register(
            text(),
            properties = mapOf(
                "selectable" to property(
                    clear = { view: WhiskerTextView -> view.setTextIsSelectable(false) },
                ) { view, value ->
                    view.setTextIsSelectable(value.asBool() ?: false)
                },
            ),
            events = setOf("selectionchange", "textqueryresult", "textactivate"),
            commands = mapOf(
                "setSelection" to command(WhiskerTextView::setWhiskerSelection),
                "clearSelection" to command(WhiskerTextView::clearWhiskerSelection),
                "textQuery" to command(WhiskerTextView::queryWhiskerText),
            ),
        )
        WhiskerElementRegistry.register(
            scrollView(),
            properties = mapOf(
                "scroll-orientation" to property(
                    clear = { view: WhiskerScrollContainerView -> view.setScrollOrientation("vertical") },
                ) { view: WhiskerScrollContainerView, value ->
                    view.setScrollOrientation(value.asString() ?: "vertical")
                },
                "item-snap" to property(
                    clear = WhiskerScrollContainerView::clearItemSnap,
                ) { view: WhiskerScrollContainerView, value ->
                    val snap = (value as? WhiskerValue.Map)?.value.orEmpty()
                    view.setItemSnap(
                        snap["factor"]?.asDouble() ?: 0.0,
                        snap["offset"]?.asDouble() ?: 0.0,
                    )
                },
                "scroll-snap-stop" to property(
                    clear = { view: WhiskerScrollContainerView -> view.setScrollSnapStop("normal") },
                ) { view: WhiskerScrollContainerView, value ->
                    view.setScrollSnapStop(value.asString() ?: "normal")
                },
                "enable-scroll" to property(
                    clear = { view: WhiskerScrollContainerView -> view.setUserScrollEnabled(true) },
                ) { view: WhiskerScrollContainerView, value ->
                    view.setUserScrollEnabled(value.asBool() ?: true)
                },
                "show-scroll-indicator" to property(
                    clear = { view: WhiskerScrollContainerView -> view.setScrollIndicatorVisible(true) },
                ) { view: WhiskerScrollContainerView, value ->
                    view.setScrollIndicatorVisible(value.asBool() ?: true)
                },
                "enable-refresh" to property(
                    clear = { view: WhiskerScrollContainerView -> view.setRefreshEnabled(false) },
                ) { view: WhiskerScrollContainerView, value ->
                    view.setRefreshEnabled(value.asBool() ?: false)
                },
                "refreshing" to property(
                    clear = { view: WhiskerScrollContainerView -> view.setRefreshing(false) },
                ) { view: WhiskerScrollContainerView, value ->
                    view.setRefreshing(value.asBool() ?: false)
                },
            ),
            events = setOf("scroll", "refresh"),
            commands = mapOf(
                "scrollTo" to command { view: WhiskerScrollContainerView, value ->
                    val arguments = (value as? WhiskerValue.Map)?.value.orEmpty()
                    view.scrollToLogicalOffset(
                        arguments["offset"]?.asDouble() ?: 0.0,
                        arguments["smooth"]?.asBool() ?: false,
                        arguments["preserveMomentum"]?.asBool() ?: false,
                    )
                },
                "scrollBy" to command { view: WhiskerScrollContainerView, value ->
                    val arguments = (value as? WhiskerValue.Map)?.value.orEmpty()
                    view.scrollByLogicalOffset(
                        arguments["offset"]?.asDouble() ?: 0.0,
                        arguments["smooth"]?.asBool() ?: false,
                    )
                },
            ),
        )
    }

    @Suppress("UNCHECKED_CAST")
    private fun <V : View> property(clear: (V) -> Unit, set: (V, WhiskerValue) -> Unit) =
        WhiskerElementProperty({ clear(it as V) }, { view, value -> set(view as V, value) })

    @Suppress("UNCHECKED_CAST")
    private fun <V : View> command(run: (V, WhiskerValue) -> Unit): WhiskerElementCommand =
        { view, value -> run(view as V, value) }
}

/** Resolves Whisker's ordered CSS font-family fallback list for Android text Hosts. */
public fun resolveWhiskerTypeface(families: List<String>): Typeface {
    for (family in families) {
        if (family == "system") return Typeface.DEFAULT
        val candidate = Typeface.create(family, Typeface.NORMAL)
        if (candidate != Typeface.DEFAULT) return candidate
    }
    return Typeface.DEFAULT
}
