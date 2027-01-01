import Foundation
import WhiskerModule

typealias WhiskerRequestFrame = WhiskerMobileRequestFrameCallback
typealias WhiskerBootstrapHost = WhiskerMobileBootstrapCallback
typealias WhiskerMeasureHost = WhiskerMobileMeasureCallback
typealias WhiskerPresentFrame = WhiskerMobilePresentFrameCallback
typealias WhiskerResourceCommandHost = WhiskerMobileResourceCommandCallback
typealias WhiskerInvokeModule = WhiskerMobileInvokeModuleCallback
typealias WhiskerObserveModule = WhiskerMobileObserveModuleCallback

func whiskerViewCreate(
    _ width: Float, _ height: Float, _ scale: Float,
    _ capabilities: WhiskerMobileHostCapabilities,
    _ requestFrame: WhiskerRequestFrame, _ requestData: UnsafeMutableRawPointer?,
    _ bootstrap: WhiskerBootstrapHost, _ bootstrapData: UnsafeMutableRawPointer?,
    _ measure: WhiskerMeasureHost, _ measureData: UnsafeMutableRawPointer?,
    _ presentFrame: WhiskerPresentFrame, _ presentData: UnsafeMutableRawPointer?,
    _ resourceCommand: WhiskerResourceCommandHost, _ resourceData: UnsafeMutableRawPointer?,
    _ invokeModule: WhiskerInvokeModule, _ observeModule: WhiskerObserveModule,
    _ moduleData: UnsafeMutableRawPointer?
) -> UnsafeMutableRawPointer? {
    var capabilities = capabilities
    return withUnsafePointer(to: &capabilities) { capabilities in
        whisker_view_create(
            width, height, scale, capabilities,
            requestFrame, requestData,
            bootstrap, bootstrapData,
            measure, measureData,
            presentFrame, presentData,
            resourceCommand, resourceData,
            invokeModule, observeModule, moduleData
        )
    }
}

func whiskerViewTick(
    _ handle: UnsafeMutableRawPointer?, _ timestampMs: Double,
    _ width: Float, _ height: Float, _ scale: Float
) -> Bool {
    whisker_view_tick(handle, timestampMs, width, height, scale)
}

func whiskerViewPause(_ handle: UnsafeMutableRawPointer?) -> Bool {
    whisker_view_pause(handle)
}

func whiskerViewResume(_ handle: UnsafeMutableRawPointer?) -> Bool {
    whisker_view_resume(handle)
}

func whiskerViewDestroy(_ handle: UnsafeMutableRawPointer?) {
    whisker_view_destroy(handle)
}

func whiskerViewDispatchEvent(
    _ handle: UnsafeMutableRawPointer?, _ timestampMs: Double, _ node: UInt64,
    _ name: UnsafePointer<UInt8>?, _ nameLength: Int,
    _ detail: UnsafePointer<WhiskerValueRaw>?
) -> Bool {
    whisker_view_dispatch_event(handle, timestampMs, node, name, nameLength, detail)
}

func whiskerViewDispatchPointer(
    _ handle: UnsafeMutableRawPointer?,
    _ timestampMs: Double,
    _ event: UInt32,
    _ pointerID: UInt64,
    _ pointerKind: UInt32,
    _ x: Float,
    _ y: Float,
    _ buttons: UInt32,
    _ changedButton: Int16,
    _ scrollNodes: UnsafePointer<UInt64>?,
    _ scrollOffsets: UnsafePointer<Float>?,
    _ scrollCount: Int
) -> Bool {
    whisker_view_dispatch_pointer(
        handle, timestampMs, event, pointerID, pointerKind,
        x, y, buttons, changedButton, scrollNodes, scrollOffsets, scrollCount
    )
}

func whiskerViewDispatchWheel(
    _ handle: UnsafeMutableRawPointer?,
    _ timestampMs: Double,
    _ x: Float,
    _ y: Float,
    _ deltaX: Double,
    _ deltaY: Double,
    _ ctrlKey: Bool,
    _ scroller: UInt64,
    _ scrollNodes: UnsafePointer<UInt64>?,
    _ scrollOffsets: UnsafePointer<Float>?,
    _ scrollCount: Int
) -> Bool {
    whisker_view_dispatch_wheel(
        handle, timestampMs, x, y, deltaX, deltaY, ctrlKey, scroller,
        scrollNodes, scrollOffsets, scrollCount
    )
}

struct WhiskerPointerDispatch: Equatable {
    let timestampMs: Double
    let event: UInt32
    let pointerID: UInt64
    let pointerKind: UInt32
    let x: Float
    let y: Float
    let buttons: UInt32
    let changedButton: Int16
}

func makeWhiskerPointerDispatch(
    timestampMs: Double,
    event: HostPointerEvent,
    pointerID: UInt64,
    pointerKind: HostPointerKind,
    x: Float,
    y: Float
) -> WhiskerPointerDispatch? {
    guard timestampMs.isFinite, pointerID != 0, x.isFinite, y.isFinite else { return nil }
    return WhiskerPointerDispatch(
        timestampMs: timestampMs,
        event: event.rawValue,
        pointerID: pointerID,
        pointerKind: pointerKind.rawValue,
        x: x,
        y: y,
        buttons: event.buttons,
        changedButton: pointerKind.changedButton(for: event)
    )
}

@discardableResult
/// Returns whether a catching listener took the wheel, which tells the Host to skip native scrolling.
func dispatchWhiskerWheel(
    handle: UnsafeMutableRawPointer,
    timestampMs: Double,
    position: CGPoint,
    delta: CGPoint,
    ctrlKey: Bool,
    scroller: UInt64,
    scrollOffsets: [UInt64: CGPoint]
) -> Bool {
    let nodes = Array(scrollOffsets.keys)
    let values = nodes.flatMap { node -> [Float] in
        let offset = scrollOffsets[node] ?? .zero
        return [Float(offset.x), Float(offset.y)]
    }
    return nodes.withUnsafeBufferPointer { nodeBuffer in
        values.withUnsafeBufferPointer { valueBuffer in
            whiskerViewDispatchWheel(
                handle,
                timestampMs,
                Float(position.x),
                Float(position.y),
                Double(delta.x),
                Double(delta.y),
                ctrlKey,
                scroller,
                nodeBuffer.baseAddress,
                valueBuffer.baseAddress,
                nodes.count
            )
        }
    }
}

func dispatchWhiskerPointer(
    handle: UnsafeMutableRawPointer,
    input: WhiskerPointerDispatch,
    scrollOffsets: [UInt64: CGPoint]
) -> Bool {
    let nodes = Array(scrollOffsets.keys)
    var values = [Float]()
    values.reserveCapacity(nodes.count * 2)
    for node in nodes {
        let offset = scrollOffsets[node] ?? .zero
        values.append(Float(offset.x))
        values.append(Float(offset.y))
    }
    return nodes.withUnsafeBufferPointer { nodeBuffer in
        values.withUnsafeBufferPointer { valueBuffer in
            whiskerViewDispatchPointer(
                handle,
                input.timestampMs,
                input.event,
                input.pointerID,
                input.pointerKind,
                input.x,
                input.y,
                input.buttons,
                input.changedButton,
                nodeBuffer.baseAddress,
                valueBuffer.baseAddress,
                nodes.count
            )
        }
    }
}

func whiskerViewDispatchResourceEvent(
    _ handle: UnsafeMutableRawPointer?,
    _ event: UnsafePointer<WhiskerMobileResourceEvent>?
) -> Bool {
    whisker_view_dispatch_resource_event(handle, event)
}

extension ModuleWindow {
    var whiskerView: WhiskerView? { view.map { unsafeDowncast($0, to: WhiskerView.self) } }
}

let whiskerIOSRequestFrame: WhiskerRequestFrame = { data in
    guard let data else { return }
    let token = ModuleWindow.from(data)
    // The main queue stands still while one of its own blocks runs an event loop.
    CFRunLoopPerformBlock(CFRunLoopGetMain(), CFRunLoopMode.commonModes.rawValue) {
        token.whiskerView?.requestFrame()
    }
    CFRunLoopWakeUp(CFRunLoopGetMain())
}

let whiskerIOSBootstrap: WhiskerBootstrapHost = { data, bootstrap in
    guard let data, let bootstrap, let view = ModuleWindow.from(data).whiskerView else { return false }
    return view.bootstrap(bootstrap.pointee)
}

let whiskerIOSPresentFrame: WhiskerPresentFrame = { data, frame, response in
    guard let data, let frame, let response else { return false }
    precondition(Thread.isMainThread, "Whisker frame presentation must run on the UI thread")
    guard let view = ModuleWindow.from(data).whiskerView else { return false }
    return view.applyFrame(frame.pointee, response: &response.pointee)
}

let whiskerIOSPresentBytes: WhiskerMobilePresentBytesCallback = { data, bytes, count in
    precondition(Thread.isMainThread, "Whisker frame presentation must run on the UI thread")
    guard let data, let view = ModuleWindow.from(data).whiskerView else { return }
    view.applyFrame(UnsafeRawBufferPointer(start: bytes, count: count))
}

let whiskerIOSResourceCommand: WhiskerResourceCommandHost = { data, command in
    guard let data, let command, let decoded = hostResourceCommand(command.pointee) else {
        return false
    }
    precondition(Thread.isMainThread, "Whisker resource commands must run on the UI thread")
    guard let view = ModuleWindow.from(data).whiskerView else { return false }
    return view.applyResourceCommand(decoded)
}

/// Contract modules do not come through here: `ModuleGlue` connects them.
let whiskerIOSInvokeModule: WhiskerInvokeModule = { _, _, _, _, _, _, _, _, _, _ in false }
let whiskerIOSObserveModule: WhiskerObserveModule = { _, _, _, _, _, _ in }

func hostString(_ value: WhiskerStringRef) -> String {
    guard let pointer = value.ptr, value.len > 0 else { return "" }
    return String(
        decoding: UnsafeBufferPointer(
            start: UnsafeRawPointer(pointer).assumingMemoryBound(to: UInt8.self),
            count: value.len
        ),
        as: UTF8.self
    )
}
