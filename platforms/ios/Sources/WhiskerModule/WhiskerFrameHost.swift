import QuartzCore

/** Event source shared by the built-in controls. */
public protocol WhiskerEventSource: AnyObject {
    func installWhiskerEventSink(_ sink: ((String, WhiskerValue) -> Void)?)
}

/** A module View whose frame a `WhiskerFrameHost` runs. */
public protocol WhiskerFrameClient: AnyObject {
    func runWhiskerFrame(_ timestamp: CFTimeInterval)
}

/** Implemented by the View that owns a Whisker runtime; runs requested View frames before its tick. */
public protocol WhiskerFrameHost: AnyObject {
    func requestViewFrame(_ view: WhiskerFrameClient)
}
