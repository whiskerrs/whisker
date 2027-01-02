#if canImport(UIKit)
import UIKit
#else
import AppKit
#endif
import WhiskerModule

/// Owns the UIKit projection of one Whisker surface.
final class HostScene {
    private unowned let root: WhiskerPlatformView
    private let preparedParagraphs: PreparedParagraphs
    private let resources: HostResourceStore
    private let logicalBounds: () -> CGRect
    private let emitElementEvent: (UInt64, String, WhiskerValue) -> Void
    private let updateScrollOffset: (UInt64, CGPoint) -> Void
    private let removeScrollOffset: (UInt64) -> Void
    private let capturePointer: (UInt64) -> Void
    private var nodes: [UInt64: WhiskerNodeView] = [:]
    private var nodeOrder: [UInt64] = []
    private var parents: [UInt64: UInt64] = [:]
    private var children: [UInt64: Set<UInt64>] = [:]
    private var presentationPool: [Int: [WhiskerMountedElement]] = [:]
    private var zOrders: [UInt64: Int32] = [:]
    private var sceneEpoch: UInt32 = 0
    private var revision: UInt64 = 0
    private let eventGate = HostEventGate { event in
        DispatchQueue.main.async(execute: event)
    }

    /// The scene node presented by `view` or its nearest ancestor below the root.
    func nodeID(containing view: WhiskerPlatformView) -> UInt64? {
        var current: WhiskerPlatformView? = view
        while let candidate = current, candidate !== root {
            if let node = candidate as? WhiskerNodeView,
               let id = nodes.first(where: { $0.value === node })?.key {
                return id
            }
            current = candidate.superview
        }
        return nil
    }

    init(
        root: WhiskerPlatformView,
        resources: HostResourceStore,
        preparedParagraphs: PreparedParagraphs = PreparedParagraphs(),
        logicalBounds: @escaping () -> CGRect,
        emitElementEvent: @escaping (UInt64, String, WhiskerValue) -> Void,
        updateScrollOffset: @escaping (UInt64, CGPoint) -> Void,
        removeScrollOffset: @escaping (UInt64) -> Void,
        capturePointer: @escaping (UInt64) -> Void = { _ in }
    ) {
        self.root = root
        self.resources = resources
        self.preparedParagraphs = preparedParagraphs
        self.logicalBounds = logicalBounds
        self.emitElementEvent = emitElementEvent
        self.updateScrollOffset = updateScrollOffset
        self.removeScrollOffset = removeScrollOffset
        self.capturePointer = capturePointer
    }

    /// Applies a frame of `frame_bytes.rs`, which Rust has checked.
    func applyFrame(_ bytes: UnsafeRawBufferPointer) {
        var frame = FrameReader(bytes)
        let snapshot = frame.u32() == UInt32(WHISKER_FRAME_SNAPSHOT)
        let epoch = frame.u32()
        let base = frame.u64()
        let target = frame.u64()
        precondition(
            snapshot || (epoch == sceneEpoch && base == revision),
            "a frame for revision \(epoch).\(base) of a scene at \(sceneEpoch).\(revision)"
        )
        eventGate.beginFrame()
        defer { eventGate.endFrame() }
        if snapshot { clear() }
        var reordered = Set<UInt64>()
        let length = Int(frame.u32())
        var operations = FrameReader(frame.slice(length))
        while !operations.isAtEnd { apply(&operations, reordered: &reordered) }
        if !frame.isAtEnd { applyViews(frame.rest()) }
        attachRoots()
        refreshZOrderProjection(parentKeys: snapshot ? nil : reordered)
        sceneEpoch = epoch
        revision = target
    }

    /// Adds the parents whose children may have a new order to `reordered`, where 0 is the root.
    private func apply(_ frame: inout FrameReader, reordered: inout Set<UInt64>) {
        let tag = frame.u32()
        let id = frame.u64()
        if tag == UInt32(WHISKER_OP_CREATE) {
            let element = Int(frame.u32())
            precondition(createNode(id, elementType: element), "unknown element \(element)")
            reordered.insert(0)
            return
        }
        guard let node = nodes[id] else { preconditionFailure("operation \(tag) without a node") }
        switch tag {
        case UInt32(WHISKER_OP_DELETE):
            reordered.insert(parents[id] ?? 0)
            deleteNode(id)
        case UInt32(WHISKER_OP_INSERT), UInt32(WHISKER_OP_MOVE):
            let parent = frame.u64()
            if tag == UInt32(WHISKER_OP_INSERT) { reordered.insert(0) }
            reordered.insert(parent)
            insertChild(parent: parent, child: id, index: Int(frame.u32()))
        case UInt32(WHISKER_OP_REMOVE):
            let parent = frame.u64()
            reordered.formUnion([0, parent])
            detachChild(parent: parent, child: id)
        case UInt32(WHISKER_OP_LAYOUT):
            applyLayout(id, node, border: frame.rect(), content: frame.rect())
        case UInt32(WHISKER_OP_PAINT): applyPaint(node, frame.boxPaint())
        case UInt32(WHISKER_OP_BACKGROUND_LAYERS):
            node.boxPainter.updateBackgroundLayers(
                frame.list { $0.backgroundLayer(resources) }.compactMap { $0 })
            node.boxPaintDidChange()
        case UInt32(WHISKER_OP_BOX_SHADOWS): node.setBoxShadows(frame.list { $0.boxShadow() })
        case UInt32(WHISKER_OP_CLIP_PATH): node.setClipPath(frame.optional { $0.clipPath() })
        case UInt32(WHISKER_OP_BACKDROP_BLUR): node.setBackdropBlur(frame.points())
        case UInt32(WHISKER_OP_IMAGE_RENDERING):
            node.setImageRendering(HostImageRendering(rawValue: frame.i32())!)
        case UInt32(WHISKER_OP_CLIP):
            node.setOverflowClip(horizontal: frame.bool(), vertical: frame.bool())
        case UInt32(WHISKER_OP_TRANSFORM):
            withUnsafeTemporaryAllocation(of: Float.self, capacity: 16) { matrix in
                for index in 0..<16 { matrix.initializeElement(at: index, to: frame.f32()) }
                node.setPresentationTransform(UnsafeBufferPointer(matrix))
            }
        case UInt32(WHISKER_OP_OPACITY): node.alpha = frame.points()
        case UInt32(WHISKER_OP_VISIBILITY): node.setWhiskerVisibility(frame.bool())
        case UInt32(WHISKER_OP_Z_ORDER):
            reordered.insert(parents[id] ?? 0)
            zOrders[id] = frame.i32()
        case UInt32(WHISKER_OP_TEXT): setText(node.mountedElement!, frame.textContent())
        case UInt32(WHISKER_OP_TEXT_STYLE): setTextStyle(node.mountedElement!, frame.textStyle())
        case UInt32(WHISKER_OP_ACCESSIBILITY): node.setAccessibility(frame.accessibility())
        case UInt32(WHISKER_OP_PROPERTY):
            let property = Int(frame.u32())
            let value = frame.value()
            node.mountedElement?.setProperty(property, value: value)
        case UInt32(WHISKER_OP_CLEAR_PROPERTY):
            let property = Int(frame.u32())
            node.mountedElement?.clearProperty(property)
        case UInt32(WHISKER_OP_EVENT_MASK):
            let mask = frame.u64()
            node.mountedElement?.setEventMask(mask)
        case UInt32(WHISKER_OP_HIT_TEST): node.setHitTestBehavior(frame.i32())
        case UInt32(WHISKER_OP_CURSOR): node.setCursorKeyword(frame.i32())
        // SurfaceRuntime routes a captured pointer; the Host only stops its own gestures for it.
        case UInt32(WHISKER_OP_CAPTURE): capturePointer(frame.u64())
        case UInt32(WHISKER_OP_RELEASE_CAPTURE): _ = frame.u64()
        case UInt32(WHISKER_OP_COMMAND):
            let command = Int(frame.u32())
            let arguments = frame.value()
            node.mountedElement?.invokeCommand(command, parameters: arguments)
        default: preconditionFailure("unknown operation \(tag)")
        }
    }

    func dispatchOrDefer(_ event: @escaping () -> Void) {
        eventGate.dispatch(event)
    }

    func clear() {
        nodes.keys.forEach(removeScrollOffset)
        nodes.values.forEach(releasePresentation)
        nodes.values.forEach { $0.removeFromSuperview() }
        nodes.removeAll()
        nodeOrder.removeAll()
        parents.removeAll()
        children.removeAll()
        zOrders.removeAll()
    }

    private func createNode(_ id: UInt64, elementType: Int) -> Bool {
        guard let registration = WhiskerElementRegistry.registration(elementType) else {
            return false
        }
        let node = WhiskerNodeView(element: registration.name)
        nodes[id] = node
        nodeOrder.append(id)
        if registration.name == WhiskerBuiltInElements.moduleViewName { return true }
        if registration.name == WhiskerBuiltInElements.moduleContainerName {
            node.moduleContainer = WhiskerModuleContainerView(frame: .zero)
            return true
        }
        let eventSink: WhiskerElementEventSink = { [weak self] event, detail in
            self?.emitElementEvent(id, event.name, detail)
        }
        let mounted: WhiskerMountedElement
        if var pool = presentationPool[elementType], let reused = pool.popLast() {
            presentationPool[elementType] = pool
            reused.prepareForReuse(eventSink: eventSink)
            mounted = reused
        } else if let created = WhiskerElementRegistry.mount(
            elementType,
            eventSink: eventSink
        ) {
            mounted = created
        } else {
            return false
        }
        node.mountedElement = mounted
        (mounted.view as? WhiskerScrollContainerView)?.installWhiskerPresentationSink {
            [weak self] offset in self?.updateScrollOffset(id, offset)
        }
        node.installMountedContent()
        return true
    }

    private func applyViews(_ bytes: UnsafeRawBufferPointer) {
        ModuleGlue.applyViews(
            bytes,
            frames: root as? WhiskerFrameHost,
            whiskerView: root,
            find: { nodes[$0]?.moduleView },
            container: { nodes[$0]?.moduleContainer },
            place: { node, created in
                guard let node = nodes[node] else { preconditionFailure("a View without a node") }
                node.placeModuleView(created)
            }
        )
    }

    private func attachRoots() {
        for id in nodeOrder where parents[id] == nil {
            guard let node = nodes[id], node.superview !== root else { continue }
            node.removeFromSuperview()
            root.addSubview(node)
        }
    }

    private func insertChild(parent parentID: UInt64, child childID: UInt64, index: Int) {
        guard let parent = nodes[parentID], let child = nodes[childID] else { return }
        precondition(
            parent.moduleContainer != nil
                || parent.mountedElement?.registration.childPolicy.acceptsElements == true,
            "\(parent.element) does not accept element children"
        )
        let childrenHost = parent.sceneChildrenHost()
        // MOVE preserves the live subtree, including focus and window
        // attachment. Only a change of parent requires detachment.
        if child.superview !== childrenHost {
            child.removeFromSuperview()
        }
        setParent(parentID, of: childID)
        // `insertSubview(_:at:)` indexes the backing layer's sublayers, so a
        // paint layer under the node's children (a background or border) would
        // shift the child below the sibling it should sit above. Anchor the
        // insert on the node sibling that currently holds `index` instead.
        let siblings = childrenHost.subviews.filter { $0 !== child && $0 is WhiskerNodeView }
        if index < siblings.count {
            childrenHost.insertSubview(child, belowSubview: siblings[index])
        } else if let last = siblings.last {
            childrenHost.insertSubview(child, aboveSubview: last)
        } else {
            childrenHost.addSubview(child)
        }
    }

    private func detachChild(parent parentID: UInt64, child childID: UInt64) {
        guard nodes[parentID] != nil, let child = nodes[childID] else { return }
        child.removeFromSuperview()
        setParent(nil, of: childID)
    }

    private func setParent(_ parentID: UInt64?, of childID: UInt64) {
        if let previous = parents[childID] { children[previous]?.remove(childID) }
        parents[childID] = parentID
        if let parentID { children[parentID, default: []].insert(childID) }
    }

    private func deleteNode(_ id: UInt64) {
        guard let node = nodes.removeValue(forKey: id) else { return }
        // Leaving the window as one subtree spares each descendant its own UIKit removal walk.
        node.removeFromSuperview()
        var descendants: [UInt64] = []
        var pending = Array(children[id] ?? [])
        while let next = pending.popLast() {
            descendants.append(next)
            pending.append(contentsOf: children[next] ?? [])
        }
        descendants.forEach {
            removeScrollOffset($0)
            if let removed = nodes.removeValue(forKey: $0) {
                releasePresentation(removed)
            }
            parents.removeValue(forKey: $0)
            children.removeValue(forKey: $0)
        }
        let removed = Set(descendants).union([id])
        nodeOrder.removeAll { removed.contains($0) }
        removed.forEach { zOrders.removeValue(forKey: $0) }
        setParent(nil, of: id)
        children.removeValue(forKey: id)
        removeScrollOffset(id)
        releasePresentation(node)
    }

    private func releasePresentation(_ node: WhiskerNodeView) {
        node.removeModuleView().map(ModuleGlue.closeView)
        guard let mounted = node.mountedElement else { return }
        mounted.view.removeFromSuperview()
        node.mountedElement = nil
        mounted.dispose()
        guard mounted.registration.name == "whisker.ui/View"
                || mounted.registration.name == "whisker.ui/Text" else { return }
        if mounted.registration.name == "whisker.ui/View" {
            // A pooled View content view may still hold the children it hosted.
            mounted.view.subviews.forEach { $0.removeFromSuperview() }
        }
        var pool = presentationPool[mounted.registration.elementType] ?? []
        if pool.count < 128 {
            pool.append(mounted)
            presentationPool[mounted.registration.elementType] = pool
        }
    }

    private func normalizeZOrder(
        parent parentID: UInt64?,
        siblings: [UInt64],
        idsByView: [ObjectIdentifier: UInt64]
    ) {
        let host: WhiskerPlatformView?
        if let parentID, let parent = nodes[parentID] {
            host = parent.sceneChildrenHost()
        } else {
            host = root
        }
        let siblingPairs: [(UInt64, Int)] = (host?.subviews ?? []).enumerated()
            .compactMap { index, view in
                guard let id = idsByView[ObjectIdentifier(view)] else { return nil }
                return (id, index)
            }
        let siblingOrder = Dictionary(uniqueKeysWithValues: siblingPairs)
        let creationOrder = Dictionary(uniqueKeysWithValues: siblings.enumerated().map { ($1, $0) })
        let ordered = siblings.sorted { left, right in
            let leftZ = zOrders[left] ?? 0
            let rightZ = zOrders[right] ?? 0
            if leftZ != rightZ { return leftZ < rightZ }
            return siblingOrder[left, default: creationOrder[left, default: 0]] <
                siblingOrder[right, default: creationOrder[right, default: 0]]
        }
        let presented = siblingPairs.sorted { $0.1 < $1.1 }.map(\.0)
        guard ordered != presented else { return }
        for id in ordered {
            guard let node = nodes[id] else { continue }
            // `CALayer.render(in:)`, used by deterministic Host capture as
            // well as some UIKit snapshot paths, preserves sublayer order but
            // does not reliably sort extreme signed zPosition values. Project
            // protocol z-order into stable WhiskerPlatformView sibling order instead.
            node.backingLayer.zPosition = 0
            if node.superview === host { host?.bringSubviewToFront(node) }
        }
    }

    private func refreshZOrderProjection(parentKeys requested: Set<UInt64>?) {
        let rootKey: UInt64 = 0
        var parentKeys: Set<UInt64>
        if let requested {
            parentKeys = requested
        } else {
            parentKeys = Set(parents.values)
            parentKeys.insert(rootKey)
        }
        guard !parentKeys.isEmpty else { return }

        var siblingsByParent: [UInt64: [UInt64]] = [:]
        var idsByView: [ObjectIdentifier: UInt64] = [:]
        for id in nodeOrder where nodes[id] != nil {
            let parentKey = parents[id] ?? rootKey
            guard parentKeys.contains(parentKey), let node = nodes[id] else { continue }
            siblingsByParent[parentKey, default: []].append(id)
            idsByView[ObjectIdentifier(node)] = id
        }
        for parentKey in parentKeys.sorted() {
            normalizeZOrder(
                parent: parentKey == rootKey ? nil : parentKey,
                siblings: siblingsByParent[parentKey] ?? [],
                idsByView: idsByView
            )
        }
    }

    private func applyLayout(
        _ id: UInt64,
        _ node: WhiskerNodeView?,
        border: CGRect,
        content: CGRect
    ) {
        guard let node else { return }
        var frame = border
        if let parentID = parents[id],
           let parent = nodes[parentID],
           parent.mountedElement?.childrenHost() != nil {
            frame.origin.x -= parent.contentFrame.origin.x
            frame.origin.y -= parent.contentFrame.origin.y
        } else if parents[id] == nil {
            frame.origin.x += logicalBounds().origin.x
            frame.origin.y += logicalBounds().origin.y
        }
        node.setLayoutFrame(frame)
        node.contentFrame = content
        node.superview?.setNeedsLayout()
        node.superview?.superview?.setNeedsLayout()
        if let paint = node.paint { applyPaint(node, paint) }
        node.setNeedsLayout()
        node.setNeedsDisplay()
    }

    private func setText(_ mounted: WhiskerMountedElement, _ content: WhiskerTextContent) {
        finishText(mounted, accepted: mounted.setText(content), prepared: content.preparedContent)
    }

    private func setTextStyle(_ mounted: WhiskerMountedElement, _ style: WhiskerTextStyle) {
        finishText(mounted, accepted: mounted.setTextStyle(style), prepared: 0)
    }

    private func finishText(_ mounted: WhiskerMountedElement, accepted: Bool, prepared: UInt64) {
        precondition(
            accepted,
            "text operation sent to element \(mounted.registration.name) without the declared text implementation"
        )
        if let label = mounted.view as? WhiskerTextLabel,
           let layout = preparedParagraphs.layout(prepared) {
            label.installPreparedParagraph(layout)
        }
    }

    private func applyPaint(_ node: WhiskerNodeView, _ paint: HostBoxPaint) {
        node.paint = paint
        node.boxPainter.update(paint, bounds: node.bounds)
        node.boxPaintDidChange()
        node.setNeedsLayout()
    }
}
