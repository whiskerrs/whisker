package rs.whisker.runtime

import android.content.Context

/** Context supplied when a module element is mounted by `WhiskerView`. */
public typealias WhiskerContext = Context

/** Event source shared by the built-in controls. */
public interface WhiskerEventSource {
    public fun installWhiskerEventSink(sink: ((String, WhiskerValue) -> Unit)?)
}

/** A module View whose frame a [WhiskerFrameHost] runs. */
public interface WhiskerFrameClient {
    public fun runWhiskerFrame(frameTimeNanos: Long)
}

/** Implemented by the View that owns a Whisker runtime; runs requested View frames before its tick. */
public interface WhiskerFrameHost {
    public fun requestViewFrame(view: WhiskerFrameClient)
}
