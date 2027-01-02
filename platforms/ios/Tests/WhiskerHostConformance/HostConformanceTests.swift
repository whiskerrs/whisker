import CoreGraphics
import Foundation
#if canImport(UIKit)
import UIKit
#else
import AppKit
#endif
import WhiskerCBridge
@testable import WhiskerRuntime
@testable import WhiskerModule
import XCTest

private final class ClipAnimationProbe: NSObject, CAAction {
    var events: [String] = []
    func run(forKey event: String, object: Any, arguments: [AnyHashable: Any]?) {
        events.append(event)
    }
}

#if canImport(UIKit)
private final class ZOrderCountingView: UIView {
    var reorderCount = 0

    override func bringSubviewToFront(_ view: UIView) {
        reorderCount += 1
        super.bringSubviewToFront(view)
    }
}
#endif

#if canImport(UIKit)
private final class WindowAttachmentProbe: UIView {
    var windowChanges = 0
    override func didMoveToWindow() {
        super.didMoveToWindow()
        windowChanges += 1
    }
}
#endif

@MainActor
final class HostConformanceTests: XCTestCase {
    override class func setUp() {
        super.setUp()
        builtInElements
    }

    func testBootstrapRejectsUnknownEnumDiscriminants() {
        func withStringRef<T>(_ value: String, _ body: (WhiskerStringRef) -> T) -> T {
            let bytes = Array(value.utf8CString)
            return bytes.withUnsafeBufferPointer { buffer in
                body(WhiskerStringRef(
                    ptr: UnsafePointer(buffer.baseAddress!),
                    len: bytes.count - 1
                ))
            }
        }

        func bind(childPolicy: UInt8, measurement: UInt8) -> Bool {
            withStringRef("test:View") { name in
                var registration = WhiskerMobileElementRegistration()
                registration.element_type = 1
                registration.child_policy = childPolicy
                registration.measurement = measurement
                registration.name = name
                return withUnsafePointer(to: &registration) { registrations in
                    var bootstrap = WhiskerMobileBootstrap()
                    bootstrap.abi_major = UInt16(WHISKER_MOBILE_ABI_MAJOR)
                    bootstrap.protocol_major = 1
                    bootstrap.registrations = registrations
                    bootstrap.registration_count = 1
                    return HostElementBootstrap.bind(bootstrap)
                }
            }
        }

        XCTAssertFalse(bind(childPolicy: .max, measurement: 0))
        XCTAssertFalse(bind(childPolicy: 0, measurement: .max))

        withStringRef("test:View") { registrationName in
            withStringRef("value") { memberName in
                var member = WhiskerMobileMemberRegistration()
                member.id = 1
                member.value_kind = .max
                member.name = memberName
                withUnsafePointer(to: &member) { properties in
                    var registration = WhiskerMobileElementRegistration()
                    registration.element_type = 1
                    registration.name = registrationName
                    registration.properties = properties
                    registration.property_count = 1
                    withUnsafePointer(to: &registration) { registrations in
                        var bootstrap = WhiskerMobileBootstrap()
                        bootstrap.abi_major = UInt16(WHISKER_MOBILE_ABI_MAJOR)
                        bootstrap.protocol_major = 1
                        bootstrap.registrations = registrations
                        bootstrap.registration_count = 1
                        XCTAssertFalse(HostElementBootstrap.bind(bootstrap))
                    }
                }
            }
        }
    }

#if canImport(UIKit)
    func testMoveKeepsSubtreeAttachedToWindow() throws {
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 100, height: 100))
        let root = UIView(frame: window.bounds)
        window.addSubview(root)
        let scene = HostScene(root: root, resources: HostResourceStore(),
            logicalBounds: { root.bounds }, emitElementEvent: { _, _, _ in },
            updateScrollOffset: { _, _ in }, removeScrollOffset: { _ in })
        XCTAssertTrue(WhiskerElementRegistry.bind([WhiskerElementRegistration(
            elementType: 1, name: WhiskerBuiltInElements.viewName,
            childPolicy: .elements, measurement: .none)]))
        func present(_ operations: [FrameOperation], revision: UInt64) {
            scene.present(operations, base: revision == 1 ? nil : revision - 1, target: revision)
        }
        present([
            operation(tag: UInt32(WHISKER_OP_CREATE), node: 1, member: 1),
            operation(tag: UInt32(WHISKER_OP_CREATE), node: 2, member: 1),
            operation(tag: UInt32(WHISKER_OP_CREATE), node: 3, member: 1),
            operation(tag: UInt32(WHISKER_OP_INSERT), parent: 1, child: 2),
            operation(tag: UInt32(WHISKER_OP_INSERT), parent: 1, child: 3, index: 1),
        ], revision: 1)
        let parent = try XCTUnwrap(root.subviews.first as? WhiskerNodeView)
        let children = parent.sceneChildrenHost()
        let moved = try XCTUnwrap(children.subviews.first)
        let scroll = UIScrollView(frame: CGRect(x: 0, y: 0, width: 100, height: 100))
        scroll.contentSize = CGSize(width: 100, height: 1000)
        moved.addSubview(scroll)
        let probe = WindowAttachmentProbe()
        scroll.addSubview(probe)
        scroll.contentOffset = CGPoint(x: 0, y: 137)
        XCTAssertTrue(probe.window === window)
        probe.windowChanges = 0
        present([operation(tag: UInt32(WHISKER_OP_MOVE), parent: 1, child: 2, index: 1)], revision: 2)
        XCTAssertTrue(children.subviews.last === moved)
        XCTAssertTrue(probe.window === window)
        XCTAssertEqual(probe.windowChanges, 0)
        XCTAssertEqual(scroll.contentOffset, CGPoint(x: 0, y: 137))
    }

#endif
#if canImport(UIKit)
    func testViewHostsChildrenItselfUntilItClips() throws {
        let root = UIView(frame: CGRect(x: 0, y: 0, width: 100, height: 100))
        let scene = HostScene(root: root, resources: HostResourceStore(),
            logicalBounds: { root.bounds }, emitElementEvent: { _, _, _ in },
            updateScrollOffset: { _, _ in }, removeScrollOffset: { _ in })
        XCTAssertTrue(WhiskerElementRegistry.bind([WhiskerElementRegistration(
            elementType: 1, name: WhiskerBuiltInElements.viewName,
            childPolicy: .elements, measurement: .none)]))
        func present(_ operations: [FrameOperation], revision: UInt64) {
            scene.present(operations, base: revision == 1 ? nil : revision - 1, target: revision)
        }
        present([
            operation(tag: UInt32(WHISKER_OP_CREATE), node: 1, member: 1),
            operation(tag: UInt32(WHISKER_OP_CREATE), node: 2, member: 1),
            operation(tag: UInt32(WHISKER_OP_CREATE), node: 3, member: 1),
            operation(tag: UInt32(WHISKER_OP_INSERT), parent: 1, child: 2),
            operation(tag: UInt32(WHISKER_OP_INSERT), parent: 1, child: 3, index: 1),
        ], revision: 1)
        let parent = try XCTUnwrap(root.subviews.first as? WhiskerNodeView)
        XCTAssertTrue(parent.sceneChildrenHost() === parent)
        let children = parent.subviews
        XCTAssertEqual(children.count, 2)
        XCTAssertTrue(children.allSatisfy { $0 is WhiskerNodeView })

        present([operation(tag: UInt32(WHISKER_OP_CLIP), node: 1, flags: 3)], revision: 2)
        let clipHost = parent.sceneChildrenHost()
        XCTAssertFalse(clipHost === parent)
        XCTAssertTrue(clipHost.superview === parent)
        XCTAssertTrue(clipHost.layer.masksToBounds)
        XCTAssertEqual(clipHost.subviews, children)

        present([
            operation(tag: UInt32(WHISKER_OP_CREATE), node: 4, member: 1),
            operation(tag: UInt32(WHISKER_OP_INSERT), parent: 1, child: 4, index: 1),
        ], revision: 3)
        XCTAssertEqual(clipHost.subviews.count, 3)
        XCTAssertTrue(clipHost.subviews.first === children.first)
        XCTAssertTrue(clipHost.subviews.last === children.last)

        present([operation(tag: UInt32(WHISKER_OP_CLIP), node: 1, flags: 0)], revision: 4)
        XCTAssertTrue(parent.sceneChildrenHost() === parent)
        XCTAssertNil(clipHost.superview)
        XCTAssertEqual(parent.subviews.count, 3)
        XCTAssertTrue(parent.subviews.first === children.first)
        XCTAssertTrue(parent.subviews.last === children.last)
    }

#endif
#if canImport(UIKit)
    func testInsertOrdersChildrenAboveAPaintSublayer() throws {
        let root = UIView(frame: CGRect(x: 0, y: 0, width: 100, height: 100))
        let scene = HostScene(root: root, resources: HostResourceStore(),
            logicalBounds: { root.bounds }, emitElementEvent: { _, _, _ in },
            updateScrollOffset: { _, _ in }, removeScrollOffset: { _ in })
        XCTAssertTrue(WhiskerElementRegistry.bind([WhiskerElementRegistration(
            elementType: 1, name: WhiskerBuiltInElements.viewName,
            childPolicy: .elements, measurement: .none)]))
        func present(_ operations: [FrameOperation], revision: UInt64) {
            scene.present(operations, base: revision == 1 ? nil : revision - 1, target: revision)
        }
        present([
            operation(tag: UInt32(WHISKER_OP_CREATE), node: 1, member: 1),
            operation(tag: UInt32(WHISKER_OP_CREATE), node: 2, member: 1),
            operation(tag: UInt32(WHISKER_OP_INSERT), parent: 1, child: 2),
        ], revision: 1)
        let parent = try XCTUnwrap(root.subviews.first as? WhiskerNodeView)
        let host = parent.sceneChildrenHost()
        XCTAssertTrue(host === parent)
        let first = try XCTUnwrap(host.subviews.first)
        // A background paints into a sublayer below the children, so UIKit's
        // layer-based subview indices are offset by one from the node indices.
        host.layer.insertSublayer(CALayer(), at: 0)

        present([
            operation(tag: UInt32(WHISKER_OP_CREATE), node: 3, member: 1),
            operation(tag: UInt32(WHISKER_OP_INSERT), parent: 1, child: 3, index: 1),
        ], revision: 2)
        let appended = try XCTUnwrap(host.subviews.last)
        XCTAssertTrue(host.subviews.first === first)
        XCTAssertFalse(appended === first)

        present([
            operation(tag: UInt32(WHISKER_OP_CREATE), node: 4, member: 1),
            operation(tag: UInt32(WHISKER_OP_INSERT), parent: 1, child: 4, index: 1),
        ], revision: 3)
        XCTAssertEqual(host.subviews.count, 3)
        XCTAssertTrue(host.subviews[0] === first)
        XCTAssertTrue(host.subviews[2] === appended)

        present([operation(tag: UInt32(WHISKER_OP_MOVE), parent: 1, child: 2, index: 2)], revision: 4)
        XCTAssertTrue(host.subviews.last === first)
        present([operation(tag: UInt32(WHISKER_OP_MOVE), parent: 1, child: 2, index: 0)], revision: 5)
        XCTAssertTrue(host.subviews.first === first)
        XCTAssertTrue(host.subviews.last === appended)
    }

#endif
#if canImport(UIKit)
    func testPaintOnlyFrameDoesNotReprojectRootZOrder() {
        let root = ZOrderCountingView()
        let scene = HostScene(
            root: root,
            resources: HostResourceStore(),
            logicalBounds: { CGRect(x: 0, y: 0, width: 100, height: 100) },
            emitElementEvent: { _, _, _ in },
            updateScrollOffset: { _, _ in },
            removeScrollOffset: { _ in }
        )
        let registration = WhiskerElementRegistration(
            elementType: 1,
            name: WhiskerBuiltInElements.viewName,
            childPolicy: .elements,
            measurement: .none
        )
        XCTAssertTrue(WhiskerElementRegistry.bind([registration]))

        scene.present([
            operation(tag: UInt32(WHISKER_OP_CREATE), node: 1, member: 1),
            operation(tag: UInt32(WHISKER_OP_CREATE), node: 2, member: 1),
        ])
        root.reorderCount = 0

        scene.present([operation(tag: UInt32(WHISKER_OP_OPACITY), node: 1, scalar: 0.5)], base: 1, target: 2)

        XCTAssertEqual(root.reorderCount, 0)
    }

#endif
    func testElementEventsWaitUntilAfterFramePresentationReturns() {
        var scheduled: (() -> Void)?
        let gate = HostEventGate { scheduled = $0 }
        var events: [String] = []

        gate.beginFrame()
        gate.dispatch { events.append("first") }
        gate.dispatch { events.append("second") }
        gate.endFrame()

        XCTAssertTrue(events.isEmpty)
        scheduled?()
        XCTAssertEqual(events, ["first", "second"])
    }

    func testRuntimeOwnedPointerCaptureOperationsAreAcceptedByUIKit() {
        let view = WhiskerView(frame: .zero)
        let registration = WhiskerElementRegistration(
            elementType: 1,
            name: WhiskerBuiltInElements.viewName,
            childPolicy: .elements,
            measurement: .none
        )
        XCTAssertTrue(WhiskerElementRegistry.bind([registration]))
        view.present([
            operation(tag: UInt32(WHISKER_OP_CREATE), node: 1, member: 1),
            operation(tag: UInt32(WHISKER_OP_CAPTURE), node: 1, wide: 7),
            operation(tag: UInt32(WHISKER_OP_RELEASE_CAPTURE), node: 1, wide: 7),
        ])
    }

    func testSceneReportsACapturedPointerAndNotItsRelease() {
        let registration = WhiskerElementRegistration(
            elementType: 1,
            name: WhiskerBuiltInElements.viewName,
            childPolicy: .elements,
            measurement: .none
        )
        XCTAssertTrue(WhiskerElementRegistry.bind([registration]))
        var captured = [UInt64]()
        let root = UIView()
        let scene = HostScene(
            root: root,
            resources: HostResourceStore(),
            logicalBounds: { .zero },
            emitElementEvent: { _, _, _ in },
            updateScrollOffset: { _, _ in },
            removeScrollOffset: { _ in },
            capturePointer: { captured.append($0) }
        )
        scene.present([
            operation(tag: UInt32(WHISKER_OP_CREATE), node: 1, member: 1),
            operation(tag: UInt32(WHISKER_OP_CAPTURE), node: 1, wide: 7),
            operation(tag: UInt32(WHISKER_OP_RELEASE_CAPTURE), node: 1, wide: 7),
        ])

        XCTAssertEqual(captured, [7])
    }

    func testEllipsisMeasurementKeepsMultilineWrapping() {
        var request = WhiskerMobileMeasureRequest()
        request.overflow = 1
        request.word_break = 0

        let paragraph = whiskerTextParagraphStyle(request, widthBasis: 80)

        XCTAssertEqual(paragraph.lineBreakMode, .byWordWrapping)
    }

#if canImport(UIKit)
    func testCommonAccessibilityMapsToUIKitNodeSemantics() {
        let node = WhiskerNodeView(element: "whisker.ui/View")
        node.setAccessibility(HostAccessibility(
            label: "Playback",
            hint: "Starts the episode",
            role: "button",
            identifier: "playback-button",
            modal: true,
            disabled: true,
            selected: true,
            checked: "mixed",
            expanded: false
        ))

        XCTAssertTrue(node.isAccessibilityElement)
        XCTAssertEqual(node.accessibilityLabel, "Playback")
        XCTAssertEqual(node.accessibilityHint, "Starts the episode")
        XCTAssertEqual(node.accessibilityIdentifier, "playback-button")
        XCTAssertTrue(node.accessibilityViewIsModal)
        XCTAssertTrue(node.accessibilityTraits.contains(.button))
        XCTAssertTrue(node.accessibilityTraits.contains(.notEnabled))
        XCTAssertTrue(node.accessibilityTraits.contains(.selected))
        XCTAssertEqual(node.accessibilityValue, "Mixed")

        node.setAccessibility(HostAccessibility(role: "group"))
        XCTAssertFalse(node.isAccessibilityElement)
        XCTAssertTrue(node.shouldGroupAccessibilityChildren)
    }

#endif
    func testEverySharedHostScenarioUsesProductionUIKitHost() throws {
        let manifest = try json(at: fixtureRoot.appendingPathComponent("manifest.json"))
        let cases = try XCTUnwrap(manifest["cases"] as? [[String: Any]])
        var count = 0
        for entry in cases {
            let relative = try XCTUnwrap(entry["fixture"] as? String)
            let scenario = try json(at: fixtureRoot.appendingPathComponent(relative))
            guard try number(scenario, "schema") == 1,
                  try string(scenario, "id") == string(entry, "id") else {
                throw Failure("manifest and iOS fixture disagree")
            }
            let id = try string(scenario, "id")
            let testSide = try object(scenario, "test")
            guard try array(testSide, "commands").contains(where: {
                let type = try string($0, "type")
                return type == "present_box" || type == "present_scene" || type == "measure_text" ||
                    type == "emit_pointer"
            }) else { continue }
            do {
                let test = try Driver(id: id).execute(testSide)
                if let reference = scenario["reference"] as? [String: Any] {
                    let expected = try Driver(id: id).execute(reference)
                    XCTAssertEqual(test.width, expected.width)
                    XCTAssertEqual(test.height, expected.height)
                    XCTAssertLessThanOrEqual(
                        largestDifference(test.bytes, expected.bytes),
                        1,
                        id
                    )
                }
            } catch {
                throw Failure("\(id): \(error)")
            }
            count += 1
        }
        XCTAssertGreaterThan(count, 0)
    }

    func testNoRepeatLeadingEdgeUsesHalfADevicePixel() {
        XCTAssertEqual(backgroundLeadingEdgeInset(deviceScale: 1), 0.5)
        XCTAssertEqual(backgroundLeadingEdgeInset(deviceScale: 2), 0.25)
        XCTAssertEqual(backgroundLeadingEdgeInset(deviceScale: 3), 1.0 / 6.0, accuracy: 0.000_001)
    }

    func testUIKitCursorCompatibilityTable() {
        let expected: [HostCursorPresentation] = [
            .system, .system, .hidden,
            .unsupportedSystemFallback, .unsupportedSystemFallback,
            .unsupportedSystemFallback, .unsupportedSystemFallback,
            .unsupportedSystemFallback, .unsupportedSystemFallback,
            .crosshair, .verticalBeam, .horizontalBeam,
            .unsupportedSystemFallback, .unsupportedSystemFallback,
            .unsupportedSystemFallback, .unsupportedSystemFallback,
            .unsupportedSystemFallback, .unsupportedSystemFallback,
            .unsupportedSystemFallback,
            .horizontalResize, .verticalResize, .verticalResize,
            .horizontalResize, .verticalResize, .horizontalResize,
            .northeastSouthwestResize, .northwestSoutheastResize,
            .northwestSoutheastResize, .northeastSouthwestResize,
            .horizontalResize, .verticalResize,
            .northeastSouthwestResize, .northwestSoutheastResize,
            .unsupportedSystemFallback, .unsupportedSystemFallback,
        ]
        XCTAssertEqual((0...34).map { hostCursorPresentation(keyword: Int32($0)) }, expected)
    }

#if canImport(UIKit)
    func testTouchObserverDoesNotArbitrateDescendantGestures() {
        let observer = WhiskerTouchObserverGestureRecognizer(target: nil, action: nil)
        let controlGesture = UITapGestureRecognizer()
        XCTAssertFalse(observer.cancelsTouchesInView)
        XCTAssertFalse(observer.delaysTouchesBegan)
        XCTAssertFalse(observer.delaysTouchesEnded)
        XCTAssertFalse(observer.canPrevent(controlGesture))
        XCTAssertFalse(observer.canBePrevented(by: controlGesture))
    }

#endif
    func testTouchIdentityRemainsStableForTheStream() {
        let firstTouch = NSObject()
        let secondTouch = NSObject()
        let firstKey = ObjectIdentifier(firstTouch)
        let secondKey = ObjectIdentifier(secondTouch)
        var identities = HostTouchIdentityMap()
        let pointerID = identities.begin(firstKey)
        XCTAssertNotEqual(pointerID, 0)
        XCTAssertEqual(identities.existing(firstKey), pointerID)
        XCTAssertEqual(identities.begin(firstKey), pointerID)
        XCTAssertNotEqual(identities.begin(secondKey), pointerID)
        identities.end(firstKey)
        XCTAssertNil(identities.existing(firstKey))
        XCTAssertEqual(
            logicalPointerPosition(
                CGPoint(x: 34, y: 27),
                viewport: CGRect(x: 10, y: 11, width: 200, height: 100)
            ),
            CGPoint(x: 24, y: 16)
        )
    }

    func testViewportIncludesSystemBarRegions() {
        let bounds = CGRect(x: 0, y: 0, width: 390, height: 844)
        XCTAssertEqual(
            edgeToEdgeViewportBounds(
                bounds,
                safeAreaInsets: UIEdgeInsets(top: 47, left: 0, bottom: 34, right: 0)
            ),
            bounds
        )
    }

#if canImport(UIKit)
    func testScrollViewDoesNotInjectSafeAreaInsets() {
        let scrollView = WhiskerScrollContainerView(frame: .zero)
        XCTAssertEqual(scrollView.contentInsetAdjustmentBehavior, .never)
        XCTAssertFalse(scrollView.automaticallyAdjustsScrollIndicatorInsets)
        XCTAssertEqual(scrollView.contentInset, .zero)
    }

#endif
#if canImport(UIKit)
    func testScrollViewEmitsLogicalScrollGeometry() {
        let scrollView = WhiskerScrollContainerView(
            frame: CGRect(x: 0, y: 0, width: 100, height: 80)
        )
        scrollView.contentView.addSubview(
            UIView(frame: CGRect(x: 0, y: 0, width: 100, height: 300))
        )
        scrollView.layoutIfNeeded()
        var detail: WhiskerValue?
        var presentedOffset: CGPoint?
        scrollView.installWhiskerPresentationSink { presentedOffset = $0 }
        scrollView.installWhiskerEventSink { name, value in
            if name == "scroll" { detail = value }
        }

        scrollView.contentOffset = CGPoint(x: 0, y: 120)

        guard case let .map(values)? = detail else {
            return XCTFail("scroll must emit a map payload")
        }
        XCTAssertEqual(values["scrollTop"], .float(120))
        XCTAssertEqual(values["deltaY"], .float(120))
        XCTAssertEqual(values["deltaX"], .float(0))
        XCTAssertEqual(values["isDragging"], .bool(false))
        XCTAssertEqual(values["viewportHeight"], .float(80))
        XCTAssertEqual(values["scrollHeight"], .float(300))
        XCTAssertEqual(presentedOffset, CGPoint(x: 0, y: 120))
    }

#endif
#if canImport(UIKit)
    func testScrollToBeyondTheContentIsAppliedOnceTheContentCanHoldIt() {
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 100, height: 80))
        let scroll = WhiskerScrollContainerView(frame: window.bounds)
        scroll.setScrollOrientation("horizontal")
        var extent = CGSize.zero
        scroll.installWhiskerContentExtentSource { extent }
        window.addSubview(scroll)
        window.isHidden = false

        // A List's initial scroll arrives before the Host's first layout has
        // assigned the content size that holds the target.
        scroll.scrollToLogicalOffset(500, smooth: false)
        window.layoutIfNeeded()
        extent = CGSize(width: 1000, height: 80)
        scroll.invalidateWhiskerContentExtent()
        window.layoutIfNeeded()

        XCTAssertEqual(scroll.contentSize.width, 1000)
        XCTAssertEqual(scroll.contentOffset.x, 500)
    }

#endif
#if canImport(UIKit)
    func testScrollDragLifecycleAndReleaseVelocityWithoutOffsetChange() {
        let scroll = WhiskerScrollContainerView(frame: CGRect(x: 0, y: 0, width: 100, height: 80))
        var events: [[String: WhiskerValue]] = []
        scroll.installWhiskerEventSink { name, value in
            if name == "scroll", case let .map(detail) = value { events.append(detail) }
        }
        scroll.scrollViewWillBeginDragging(scroll)
        var target = CGPoint.zero
        scroll.scrollViewWillEndDragging(scroll, withVelocity: CGPoint(x: 0, y: 0.8), targetContentOffset: &target)
        scroll.delegate?.scrollViewDidEndDragging?(scroll, willDecelerate: true)
        XCTAssertEqual(events.count, 2)
        XCTAssertEqual(events.first?["isDragging"], .bool(true))
        XCTAssertEqual(events.last?["isDragging"], .bool(false))
        XCTAssertEqual(events.last?["deltaY"], .float(0))
        XCTAssertEqual(events.last?["velocityY"], .float(800))
        XCTAssertEqual(events.last?["velocityX"], .float(0))
        XCTAssertEqual(events.last?["isDragCancelled"], .bool(false))
        scroll.scrollViewDidScroll(scroll)
        XCTAssertEqual(events.last?["velocityY"], .float(0), "release velocity must not leak into later events")
    }

#endif
#if canImport(UIKit)
    func testHorizontalScrollReleaseAndProgrammaticDelta() {
        let scroll = WhiskerScrollContainerView(frame: CGRect(x: 0, y: 0, width: 100, height: 80))
        scroll.setScrollOrientation("horizontal")
        scroll.contentView.addSubview(UIView(frame: CGRect(x: 0, y: 0, width: 1000, height: 80)))
        scroll.layoutIfNeeded()
        var events: [[String: WhiskerValue]] = []
        scroll.installWhiskerEventSink { _, value in
            if case let .map(detail) = value { events.append(detail) }
        }
        scroll.scrollToLogicalOffset(200, smooth: false)
        XCTAssertEqual(events.last?["deltaX"], .float(200))
        XCTAssertEqual(events.last?["isDragging"], .bool(false))
        scroll.scrollViewWillBeginDragging(scroll)
        var target = CGPoint(x: 100, y: 0)
        scroll.scrollViewWillEndDragging(scroll, withVelocity: CGPoint(x: -1.2, y: 0.4), targetContentOffset: &target)
        scroll.scrollViewDidEndDragging(scroll, willDecelerate: false)
        XCTAssertEqual(events.last?["velocityX"], .float(-1200))
        XCTAssertEqual(events.last?["velocityY"], .float(0))
        scroll.scrollToLogicalOffset(180, smooth: false)
        XCTAssertEqual(events.last?["deltaX"], .float(-20))
        XCTAssertEqual(events.last?["velocityX"], .float(0))
    }

#endif
#if canImport(UIKit)
    func testDisablingScrollCancelsDragOnlyOnceAndClearsReleaseVelocity() {
        let scroll = WhiskerScrollContainerView(frame: .zero)
        var events: [[String: WhiskerValue]] = []
        scroll.installWhiskerEventSink { _, value in
            if case let .map(detail) = value { events.append(detail) }
        }
        scroll.scrollViewWillBeginDragging(scroll)
        var target = CGPoint.zero
        scroll.scrollViewWillEndDragging(scroll, withVelocity: CGPoint(x: 0, y: 1), targetContentOffset: &target)
        scroll.isScrollEnabled = false
        scroll.scrollViewDidEndDragging(scroll, willDecelerate: false)
        XCTAssertEqual(events.count, 2)
        XCTAssertEqual(events.last?["isDragCancelled"], .bool(true))
        XCTAssertEqual(events.last?["isDragging"], .bool(false))
        XCTAssertEqual(events.last?["velocityY"], .float(0))
        scroll.isScrollEnabled = true
        scroll.scrollViewWillBeginDragging(scroll)
        scroll.scrollViewDidEndDragging(scroll, willDecelerate: false)
        XCTAssertEqual(events.last?["isDragCancelled"], .bool(false))
        XCTAssertEqual(events.last?["velocityY"], .float(0))
    }

#endif
#if canImport(UIKit)
    func testHiddenScrollViewSuppressesOnlyItsNativeIndicators() throws {
        let registration = WhiskerElementRegistration(
            elementType: 3,
            name: WhiskerBuiltInElements.scrollViewName,
            childPolicy: .elements,
            measurement: .none,
            properties: [
                WhiskerPropertyBinding(id: 1, name: "scroll-orientation", value: .string),
                WhiskerPropertyBinding(id: 2, name: "item-snap", value: .map),
                WhiskerPropertyBinding(id: 3, name: "scroll-snap-stop", value: .string),
                WhiskerPropertyBinding(id: 4, name: "enable-scroll", value: .bool),
                WhiskerPropertyBinding(id: 5, name: "show-scroll-indicator", value: .bool),
                WhiskerPropertyBinding(id: 6, name: "enable-refresh", value: .bool),
                WhiskerPropertyBinding(id: 7, name: "refreshing", value: .bool),
            ],
            events: [
                WhiskerEventBinding(id: 1, name: "scroll", detail: .map),
                WhiskerEventBinding(id: 2, name: "refresh", detail: .map),
            ],
            commands: [
                WhiskerCommandBinding(id: 1, name: "scrollTo", arguments: .map),
                WhiskerCommandBinding(id: 2, name: "scrollBy", arguments: .map),
            ]
        )
        XCTAssertTrue(WhiskerElementRegistry.bind([registration]))
        let mounted = try XCTUnwrap(WhiskerElementRegistry.mount(3) { _, _ in })
        let scrollView = try XCTUnwrap(mounted.view as? WhiskerScrollContainerView)
        let node = WhiskerNodeView(element: registration.name)
        node.mountedElement = mounted

        node.setWhiskerVisibility(false)

        XCTAssertFalse(scrollView.isHidden)
        XCTAssertFalse(scrollView.showsHorizontalScrollIndicator)
        XCTAssertFalse(scrollView.showsVerticalScrollIndicator)

        scrollView.setScrollOrientation("horizontal")
        node.setWhiskerVisibility(true)
        XCTAssertTrue(scrollView.showsHorizontalScrollIndicator)
        XCTAssertFalse(scrollView.showsVerticalScrollIndicator)
    }

    func testScrollIndicatorCanBeDisabledIndependentlyOfVisibility() {
        let scrollView = WhiskerScrollContainerView(frame: .zero)
        scrollView.setScrollOrientation("horizontal")

        scrollView.setScrollIndicatorVisible(false)
        XCTAssertFalse(scrollView.showsHorizontalScrollIndicator)
        XCTAssertFalse(scrollView.showsVerticalScrollIndicator)

        scrollView.setWhiskerChromeVisible(true)
        XCTAssertFalse(scrollView.showsHorizontalScrollIndicator)

        scrollView.setScrollIndicatorVisible(true)
        XCTAssertTrue(scrollView.showsHorizontalScrollIndicator)
        XCTAssertFalse(scrollView.showsVerticalScrollIndicator)
    }

#endif
#if canImport(UIKit)
    func testHorizontalScrollViewSettlesOnNearestCarouselItem() {
        let scrollView = WhiskerScrollContainerView(
            frame: CGRect(x: 0, y: 0, width: 320, height: 180)
        )
        scrollView.setScrollOrientation("horizontal")
        scrollView.setItemSnap(factor: 0, offset: 0)
        scrollView.setScrollSnapStop("always")
        for index in 0..<3 {
            scrollView.contentView.addSubview(
                UIView(frame: CGRect(x: index * 296, y: 0, width: 280, height: 180))
            )
        }
        scrollView.layoutIfNeeded()
        scrollView.scrollViewWillBeginDragging(scrollView)
        var proposed = CGPoint(x: 700, y: 0)

        scrollView.scrollViewWillEndDragging(
            scrollView,
            withVelocity: CGPoint(x: 1, y: 0),
            targetContentOffset: &proposed
        )

        XCTAssertEqual(proposed.x, 296)
        XCTAssertEqual(proposed.y, 0)
    }

#endif
#if canImport(UIKit)
    func testScrollOverflowClipUsesStationaryViewportInsteadOfMovingContent() throws {
        let registration = WhiskerElementRegistration(
            elementType: 3,
            name: WhiskerBuiltInElements.scrollViewName,
            childPolicy: .elements,
            measurement: .none,
            properties: [
                WhiskerPropertyBinding(id: 1, name: "scroll-orientation", value: .string),
                WhiskerPropertyBinding(id: 2, name: "item-snap", value: .map),
                WhiskerPropertyBinding(id: 3, name: "scroll-snap-stop", value: .string),
                WhiskerPropertyBinding(id: 4, name: "enable-scroll", value: .bool),
                WhiskerPropertyBinding(id: 5, name: "show-scroll-indicator", value: .bool),
                WhiskerPropertyBinding(id: 6, name: "enable-refresh", value: .bool),
                WhiskerPropertyBinding(id: 7, name: "refreshing", value: .bool),
            ],
            events: [
                WhiskerEventBinding(id: 1, name: "scroll", detail: .map),
                WhiskerEventBinding(id: 2, name: "refresh", detail: .map),
            ],
            commands: [
                WhiskerCommandBinding(id: 1, name: "scrollTo", arguments: .map),
                WhiskerCommandBinding(id: 2, name: "scrollBy", arguments: .map),
            ]
        )
        XCTAssertTrue(WhiskerElementRegistry.bind([registration]))
        let mounted = try XCTUnwrap(WhiskerElementRegistry.mount(3) { _, _ in })
        let scrollView = try XCTUnwrap(mounted.view as? WhiskerScrollContainerView)
        let node = WhiskerNodeView(element: registration.name)
        node.mountedElement = mounted
        node.installMountedContent()
        node.contentFrame = CGRect(x: 0, y: 0, width: 100, height: 100)
        node.setLayoutFrame(CGRect(x: 0, y: 0, width: 100, height: 100))
        node.layoutIfNeeded()

        let initiallyOffscreenChild = UIView(frame: CGRect(x: 0, y: 150, width: 100, height: 50))
        scrollView.contentView.addSubview(initiallyOffscreenChild)
        scrollView.setNeedsLayout()
        scrollView.layoutIfNeeded()
        node.setOverflowClip(horizontal: true, vertical: true)

        // A square viewport clips through the scroll view's own bounds.
        XCTAssertNil(scrollView.layer.mask)
        XCTAssertTrue(scrollView.layer.masksToBounds)
        XCTAssertFalse(scrollView.contentView.layer.masksToBounds)

        var rounded = FrameBoxPaint()
        rounded.setRadius(0, topLeft: 20)
        let paint = rounded.host
        node.paint = paint
        node.boxPainter.update(paint, bounds: node.bounds)
        node.boxPaintDidChange()

        XCTAssertTrue(scrollView.layer.mask != nil)
        XCTAssertNil(scrollView.contentView.layer.mask)
        XCTAssertGreaterThan(scrollView.contentSize.height, scrollView.bounds.height)

        let mask = try XCTUnwrap(scrollView.layer.mask)
        let animation = ClipAnimationProbe()
        mask.actions = ["position": animation, "bounds": animation, "path": animation]
        CATransaction.begin()
        CATransaction.setDisableActions(false)
        scrollView.contentOffset = CGPoint(x: 0, y: 100)
        scrollView.layoutIfNeeded()
        CATransaction.commit()
        XCTAssertTrue(animation.events.isEmpty, "viewport clipping must follow scrolling immediately: \(animation.events)")
        XCTAssertTrue(scrollView.layer.mask != nil)
        XCTAssertNil(scrollView.contentView.layer.mask)
        XCTAssertEqual(scrollView.layer.mask?.frame.minY, scrollView.bounds.minY)
    }

#endif
#if canImport(UIKit)
    func testOneAxisOverflowClipTracksAncestorScrollOffset() throws {
        let root = UIView(frame: CGRect(x: 0, y: 0, width: 100, height: 100))
        let scrollView = UIScrollView(frame: root.bounds)
        scrollView.contentSize = CGSize(width: 100, height: 400)
        root.addSubview(scrollView)

        let node = WhiskerNodeView(element: WhiskerBuiltInElements.viewName)
        scrollView.addSubview(node)
        node.setLayoutFrame(CGRect(x: 0, y: 150, width: 80, height: 40))
        node.setOverflowClip(horizontal: true, vertical: false)
        let mask = try XCTUnwrap(node.sceneChildrenHost().layer.mask)
        let initialY = mask.frame.minY

        let animation = ClipAnimationProbe()
        mask.actions = ["position": animation, "bounds": animation, "path": animation]
        CATransaction.begin()
        CATransaction.setDisableActions(false)
        scrollView.contentOffset = CGPoint(x: 0, y: 60)
        CATransaction.commit()

        XCTAssertTrue(animation.events.isEmpty, "ancestor scrolling must not animate the clipping viewport: \(animation.events)")
        XCTAssertEqual(mask.frame.minY, initialY + 60, accuracy: 0.001)
    }

#endif
#if canImport(UIKit)
    func testUIKitTouchTypesMapToProtocolPointerKinds() {
        XCTAssertEqual(hostPointerKind(for: .direct), .touch)
        XCTAssertEqual(hostPointerKind(for: .pencil), .pen)
        XCTAssertEqual(hostPointerKind(for: .indirect), .unknown)
        if #available(iOS 13.4, *) {
            XCTAssertEqual(hostPointerKind(for: .indirectPointer), .mouse)
        }
        XCTAssertEqual(HostPointerKind.touch.changedButton(for: .down), -1)
        XCTAssertEqual(HostPointerKind.mouse.changedButton(for: .down), 0)
        XCTAssertEqual(HostPointerKind.mouse.changedButton(for: .up), 0)
        XCTAssertEqual(HostPointerKind.pen.changedButton(for: .down), 0)
        XCTAssertEqual(HostPointerKind.pen.changedButton(for: .cancel), -1)
    }

#endif
    func testContentBoxRadiiUseTheCompleteInsetFromTheBorderBox() {
        XCTAssertEqual(
            insetCornerRadii(
                [CGSize(width: 30, height: 30), CGSize(width: 30, height: 30),
                 CGSize(width: 30, height: 30), CGSize(width: 30, height: 30)],
                top: 10,
                right: 20,
                bottom: 20,
                left: 20
            ),
            [
                CGSize(width: 10, height: 20),
                CGSize(width: 10, height: 20),
                CGSize(width: 10, height: 10),
                CGSize(width: 10, height: 10)
            ]
        )
    }

    func testAZeroRadiusAxisMakesTheWholeCornerSquare() {
        XCTAssertEqual(
            normalizedRadii(
                [
                    CGSize(width: 0, height: 20),
                    CGSize(width: 20, height: 0),
                    CGSize(width: 20, height: 10),
                    CGSize(width: -1, height: 20),
                ],
                in: CGRect(x: 0, y: 0, width: 100, height: 100)
            ),
            [
                .zero,
                .zero,
                CGSize(width: 20, height: 10),
                .zero,
            ]
        )
    }

    func testABackgroundLayerWithoutItsImageIsLeftOut() throws {
        var pixel: [UInt8] = [0, 0, 255, 255]
        let context = try XCTUnwrap(CGContext(
            data: &pixel,
            width: 1,
            height: 1,
            bitsPerComponent: 8,
            bytesPerRow: 4,
            space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        ))
        let raster = try XCTUnwrap(context.makeImage())
        let view = WhiskerView(frame: .zero)
        let registration = WhiskerElementRegistration(
            elementType: 1,
            name: WhiskerBuiltInElements.viewName,
            childPolicy: .elements,
            measurement: .none
        )
        XCTAssertTrue(WhiskerElementRegistry.bind([registration]))
        let stops = [0, 1].map {
            FrameGradientStop(
                color: FrameColor(red: 255, alpha: 1), position: HostLengthPercentage(fraction: $0))
        }
        let valid = FrameBackgroundLayer(
            image: .linear(degrees: 0, stops: stops),
            size: .explicit(
                width: HostLengthPercentage(length: 10), height: HostLengthPercentage(length: 10)),
            repeatX: UInt32(WHISKER_BACKGROUND_NO_REPEAT),
            repeatY: UInt32(WHISKER_BACKGROUND_NO_REPEAT),
            origin: UInt32(WHISKER_BACKGROUND_BOX_BORDER)
        )
        var missing = valid
        missing.image = .resource(.max)
        let operations = [
            operation(tag: UInt32(WHISKER_OP_CREATE), node: 1, member: 1),
            operation(
                tag: UInt32(WHISKER_OP_BACKGROUND_LAYERS), node: 1,
                payload: .layers([valid, missing])),
        ]
        view.present(operations)
        XCTAssertTrue(view.registerRasterResource(id: .max, image: raster))
        view.present(operations)
    }

    func testBackgroundTileOriginsRespectEachRepeatAxis() {
        XCTAssertEqual(
            backgroundTileOrigins(
                base: 20,
                tileSize: 20,
                positioning: 0..<100,
                coverage: 0..<100,
                repeatMode: .repeat
            ),
            [0, 20, 40, 60, 80]
        )
        XCTAssertEqual(
            backgroundTileOrigins(
                base: 20,
                tileSize: 20,
                positioning: 0..<100,
                coverage: 0..<100,
                repeatMode: .noRepeat
            ),
            [20]
        )
        XCTAssertEqual(
            backgroundTileOrigins(
                base: 7,
                tileSize: 30,
                positioning: 0..<100,
                coverage: 0..<100,
                repeatMode: .space
            ),
            [0, 35, 70]
        )
        XCTAssertEqual(
            backgroundTileOrigins(
                base: 5,
                tileSize: 32,
                positioning: 0..<48,
                coverage: 0..<48,
                repeatMode: .space
            ),
            [5]
        )
        XCTAssertEqual(
            backgroundTileOrigins(
                base: 5,
                tileSize: 36,
                positioning: 0..<72,
                coverage: 0..<72,
                repeatMode: .round
            ),
            [-31, 5, 41]
        )
        XCTAssertEqual(
            backgroundRoundTileSize(
                originalTileSize: 32,
                positioningSize: 72,
                repeatMode: .round
            ),
            36
        )
        XCTAssertEqual(
            backgroundRoundTileSize(
                originalTileSize: 32,
                positioningSize: 72,
                repeatMode: .repeat
            ),
            32
        )

        let mixed = HostBackgroundGeometry(
            positionX: HostLengthPercentage(),
            positionY: HostLengthPercentage(length: 7, fraction: 0),
            sizeWidth: HostLengthPercentage(length: 30, fraction: 0),
            sizeHeight: HostLengthPercentage(length: 20, fraction: 0),
            repeatX: .space,
            repeatY: .noRepeat,
            origin: .padding,
            clip: .border
        )
        XCTAssertEqual(
            mixed.tileRects(
                in: CGRect(x: 0, y: 0, width: 100, height: 60),
                covering: CGRect(x: 0, y: 0, width: 100, height: 60)
            ),
            [
                CGRect(x: 0, y: 7, width: 30, height: 20),
                CGRect(x: 35, y: 7, width: 30, height: 20),
                CGRect(x: 70, y: 7, width: 30, height: 20)
            ]
        )

        let roundMixed = HostBackgroundGeometry(
            positionX: HostLengthPercentage(),
            positionY: HostLengthPercentage(length: 7, fraction: 0),
            sizeWidth: HostLengthPercentage(length: 32, fraction: 0),
            sizeHeight: HostLengthPercentage(length: 20, fraction: 0),
            repeatX: .round,
            repeatY: .noRepeat,
            origin: .padding,
            clip: .border
        )
        XCTAssertEqual(
            roundMixed.tileRects(
                in: CGRect(x: 0, y: 0, width: 72, height: 60),
                covering: CGRect(x: 0, y: 0, width: 72, height: 60)
            ),
            [
                CGRect(x: 0, y: 7, width: 36, height: 20),
                CGRect(x: 36, y: 7, width: 36, height: 20)
            ]
        )
    }

    func testResourceServiceIgnoresStaleCompletionAndOldRelease() throws {
        let store = HostResourceStore()
        var completions = [(Result<Data, Error>) -> Void]()
        let service = HostResourceService(store: store, urlLoader: { _, completion in
            completions.append(completion)
            return {}
        })

        XCTAssertTrue(service.load(
            id: 7,
            generation: 1,
            source: .url("https://example.com/old.png")
        ))
        XCTAssertTrue(service.load(
            id: 7,
            generation: 2,
            source: .url("https://example.com/new.png")
        ))
        XCTAssertEqual(completions.count, 2)

        completions[1](.success(try fixturePNGData()))
        XCTAssertEqual(
            try awaitResourceState(in: service, id: 7, generation: 2),
            .ready(width: 2, height: 2)
        )
        completions[0](.failure(URLError(.cancelled)))
        RunLoop.current.run(until: Date().addingTimeInterval(0.02))
        XCTAssertEqual(service.state(id: 7, generation: 2), .ready(width: 2, height: 2))

        XCTAssertTrue(service.release(id: 7, generation: 1))
        XCTAssertNotNil(store.rasterImage(id: 7))
        XCTAssertEqual(service.state(id: 7, generation: 1), .released)
        XCTAssertTrue(service.release(id: 7, generation: 2))
        XCTAssertNil(store.rasterImage(id: 7))
    }

    func testResourceServiceReportsDecodeFailure() throws {
        let service = HostResourceService(store: HostResourceStore())
        XCTAssertTrue(service.load(
            id: 8,
            generation: 1,
            source: .bytes(mediaType: "image/png", data: Data([0, 1, 2, 3]))
        ))
        XCTAssertEqual(
            try awaitResourceState(in: service, id: 8, generation: 1),
            .failed
        )
    }

#if canImport(UIKit)
    func testResourceServiceDecodesJPEGDataURLs() throws {
        let png = try fixturePNGData()
        let image = try XCTUnwrap(UIImage(data: png))
        let jpeg = try XCTUnwrap(image.jpegData(compressionQuality: 0.8))
        let url = "data:image/jpeg;charset=binary;BASE64,\(jpeg.base64EncodedString())"
        let service = HostResourceService(store: HostResourceStore())

        XCTAssertTrue(service.load(id: 9, generation: 1, source: .url(url)))

        XCTAssertEqual(
            try awaitResourceState(in: service, id: 9, generation: 1),
            .ready(width: 2, height: 2)
        )
    }

#endif
    func testResourceChannelCopiesBorrowedBytesAndEncodesTypedEvents() throws {
        let view = WhiskerView(frame: .zero)
        var bytes = try fixturePNGData()
        let mediaType = Array("image/png".utf8CString)
        let accepted = mediaType.withUnsafeBufferPointer { mediaBuffer in
            bytes.withUnsafeBytes { dataBuffer in
                var command = WhiskerMobileResourceCommand()
                command.command = UInt32(WHISKER_RESOURCE_COMMAND_LOAD)
                command.kind = UInt32(WHISKER_RESOURCE_RASTER_IMAGE)
                command.source = UInt32(WHISKER_RESOURCE_SOURCE_BYTES)
                command.resource = 19
                command.generation = 1
                command.identifier = WhiskerStringRef(
                    ptr: mediaBuffer.baseAddress,
                    len: mediaBuffer.count - 1
                )
                command.data = WhiskerBytesRef(
                    ptr: dataBuffer.baseAddress?.assumingMemoryBound(to: UInt8.self),
                    len: dataBuffer.count
                )
                return withUnsafePointer(to: &command) { pointer in
                    whiskerIOSResourceCommand(
                        hostData(view),
                        pointer
                    )
                }
            }
        }
        XCTAssertTrue(accepted)
        bytes.resetBytes(in: bytes.startIndex..<bytes.endIndex)
        XCTAssertEqual(
            try awaitResourceState(in: view, id: 19, generation: 1),
            .ready(width: 2, height: 2)
        )

        let failed = WhiskerRasterResourceEvent(
            id: 19,
            generation: 2,
            state: .failed,
            failureCode: .decode,
            diagnostic: "invalid png"
        )
        let encoded = withMobileResourceEvent(failed) { raw -> Bool in
            XCTAssertEqual(raw.status, UInt32(WHISKER_RESOURCE_EVENT_FAILED))
            XCTAssertEqual(raw.failure_code, UInt32(WHISKER_RESOURCE_FAILURE_DECODE))
            XCTAssertEqual(raw.resource, 19)
            XCTAssertEqual(raw.generation, 2)
            XCTAssertEqual(hostString(raw.diagnostic), "invalid png")
            return true
        }
        XCTAssertEqual(encoded, true)
    }
}

@MainActor
private final class Driver {
    private let id: String
    private let view = WhiskerView(frame: .zero)
    private var logicalSize = CGSize.zero
    private var surfaceScale: CGFloat = 1
    private var checkpoint: Pixels?
    private var measurements: [UInt64: WhiskerMobileMeasureResponse] = [:]
    private var pointerInput: WhiskerPointerDispatch?

    init(id: String) throws {
        self.id = id
        let registration = WhiskerElementRegistration(
            elementType: 1,
            name: WhiskerBuiltInElements.viewName,
            childPolicy: .elements,
            measurement: .none
        )
        let textRegistration = WhiskerElementRegistration(
            elementType: 2,
            name: WhiskerBuiltInElements.textName,
            childPolicy: .richText,
            measurement: .text,
            properties: [WhiskerPropertyBinding(id: 1, name: "selectable", value: .bool)],
            events: [WhiskerEventBinding(id: 1, name: "selectionchange", detail: .map), WhiskerEventBinding(id: 2, name: "textqueryresult", detail: .map), WhiskerEventBinding(id: 3, name: "textactivate", detail: .map)],
            commands: [WhiskerCommandBinding(id: 1, name: "setSelection", arguments: .map), WhiskerCommandBinding(id: 2, name: "clearSelection", arguments: .map), WhiskerCommandBinding(id: 3, name: "textQuery", arguments: .map)]
        )
        guard WhiskerElementRegistry.bind([registration, textRegistration]) else {
            throw Failure("bind built-in UIKit View")
        }
    }

    func execute(_ side: [String: Any]) throws -> Pixels {
        for command in try array(side, "commands") {
            switch try string(command, "type") {
            case "attach_surface":
                logicalSize = CGSize(
                    width: try number(command, "width"),
                    height: try number(command, "height")
                )
                surfaceScale = CGFloat(try number(command, "scale"))
            case "register_raster_resource":
                try registerRasterResource(command)
            case "load_raster_resource":
                try loadRasterResource(command)
            case "release_raster_resource":
                try releaseRasterResource(command)
            case "checkpoint_resource":
                try checkpointRasterResource(command)
            case "present_box":
                try present(command)
            case "present_scene":
                try presentScene(command)
            case "measure_text":
                try measureText(command)
            case "checkpoint_measurement":
                try checkpointMeasurement(command)
            case "emit_pointer":
                try emitPointer(command)
            case "checkpoint_input":
                try checkpointInput(command)
            case "checkpoint":
                let name = try string(command, "name")
                guard name == "paint.box" ||
                    name == "paint.background-layers.linear-gradient" ||
                    name == "paint.background-layers.radial-gradient" ||
                    name == "paint.background-layers.conic-gradient" ||
                    name == "paint.background-layers.explicit-size-no-repeat" ||
                    name == "paint.background-layers.position-length-percentage" ||
                    name == "paint.background-layers.origin-border-box" ||
                    name == "paint.background-layers.clip-padding-box" ||
                    name == "paint.background-layers.repeat-x" ||
                    name == "paint.background-layers.repeat-y" ||
                    name == "paint.background-layers.repeat-space" ||
                    name == "paint.background-layers.repeat-space-single" ||
                    name == "paint.background-layers.repeat-round-x" ||
                    name == "paint.background-layers.repeat-round-y" ||
                    name == "paint.background-layers.repeat-round-position" ||
                    name == "paint.background-layers.origin-content-box" ||
                    name == "paint.background-layers.clip-content-box" ||
                    name == "paint.background-layers.clip-border-area" ||
                    name == "paint.background-layers.stacking" ||
                    name == "paint.background-layers.resource-image" ||
                    name == "paint.background-layers.resource-lifecycle" ||
                    name == "paint.background-layers.intrinsic-auto" ||
                    name == "paint.background-layers.size-cover" ||
                    name == "paint.background-layers.size-contain" ||
                    name == "paint.background-layers.round-auto-aspect-ratio" ||
                    name == "paint.visual-effects.box-shadow-offset" ||
                    name == "paint.visual-effects.box-shadow-spread" ||
                    name == "paint.visual-effects.box-shadow-blur" ||
                    name == "paint.visual-effects.box-shadow-inset" ||
                    name == "paint.visual-effects.box-shadow-multiple" ||
                    name == "paint.visual-effects.clip-path-inset" ||
                    name == "paint.visual-effects.clip-path-circle" ||
                    name == "paint.visual-effects.clip-path-ellipse" ||
                    name == "paint.visual-effects.clip-path-path-nonzero" ||
                    name == "paint.visual-effects.clip-path-path-evenodd" ||
                    name == "paint.visual-effects.backdrop-blur" ||
                    name == "paint.visual-effects.image-rendering-pixelated" ||
                    name == "paint.visual-effects.image-rendering-crisp-edges" ||
                    name == "paint.transform.projective-plane" ||
                    name == "paint.transform.motion-path-line" ||
                    name == "paint.transform.motion-path-curves" ||
                    name == "paint.transform.motion-path-ellipses" ||
                    name == "paint.transform.motion-path-inset" ||
                    name == "paint.transform.motion-path-arcs" ||
                    name == "paint.text.shadow-single" ||
                    name == "paint.text.decoration-lynx" ||
                    name == "paint.text.align-lynx" ||
                    name == "paint.text.indent-lynx" ||
                    name == "paint.text.wrap-overflow-lynx" ||
                    name == "paint.text.font-features-lynx" ||
                    name == "paint.text.basic-style-lynx" ||
                    name == "interaction.pointer.lynx" else {
                    throw Failure("unsupported UIKit checkpoint")
                }
                if name == "paint.visual-effects.backdrop-blur" {
                    XCTAssertTrue(
                        containsActiveBackdropBlur(view),
                        "\(id) must project backdrop blur to UIVisualEffectView"
                    )
                }
                if name == "paint.visual-effects.image-rendering-crisp-edges" {
                    let nodes = findNodeViews(view)
                    XCTAssertEqual(nodes.count, 1)
                    XCTAssertEqual(nodes.first?.imageRendering, .crispEdges)
                    XCTAssertEqual(
                        nodes.first?.imageRendering.interpolationQuality,
                        CGInterpolationQuality.none
                    )
                }
                if id == "core.pointer-cursor-fidelity" {
                    let nodes = findNodeViews(view).sorted { $0.frame.minX < $1.frame.minX }
                    XCTAssertEqual(nodes.map(\.cursorKeyword), [0, 5, 10, 17, 2])
                    XCTAssertEqual(
                        nodes.map(\.cursorPresentation),
                        [
                            .system,
                            .unsupportedSystemFallback,
                            .verticalBeam,
                            .unsupportedSystemFallback,
                            .hidden,
                        ]
                    )
                }
                if name == "paint.transform.projective-plane" {
                    XCTAssertTrue(
                        containsProjectiveTransform(view),
                        "\(id) must project the 4x4 matrix to CATransform3D"
                    )
                }
                if name == "paint.text.shadow-single" {
                    let label = try XCTUnwrap(findLabel(view))
                    XCTAssertEqual(label.attributedText?.string ?? label.text, "Whisker")
                    let shadow = try XCTUnwrap(
                        label.attributedText?.attribute(.shadow, at: 0, effectiveRange: nil)
                            as? NSShadow
                    )
                    XCTAssertEqual(shadow.shadowOffset, CGSize(width: 3, height: 4))
                    XCTAssertEqual(shadow.shadowBlurRadius, 2)
                }
                if name == "paint.text.decoration-lynx" {
                    let labels = findTextLabels(view)
                    XCTAssertEqual(labels.count, 5)
                    XCTAssertEqual(labels[0].whiskerDecoration?.style, .solid)
                    XCTAssertEqual(labels[1].whiskerDecoration?.style, .double)
                    XCTAssertEqual(labels[2].whiskerDecoration?.style, .dotted)
                    XCTAssertEqual(labels[3].whiskerDecoration?.style, .dashed)
                    XCTAssertEqual(labels[4].whiskerDecoration?.style, .wavy)
                    XCTAssertEqual(labels[0].whiskerDecoration?.line, .underline)
                    XCTAssertEqual(labels[4].whiskerDecoration?.line, .lineThrough)
                }
                if name == "paint.text.align-lynx" {
                    let labels = findTextLabels(view)
                    XCTAssertEqual(labels.map(\.textAlignment), [.left, .right, .center, .right, .left])
                    XCTAssertEqual(
                        labels.map(\.whiskerDirection),
                        [.auto, .auto, .auto, .rightToLeft, .rightToLeft]
                    )
                }
                if name == "paint.text.indent-lynx" {
                    let labels = findTextLabels(view)
                    XCTAssertEqual(labels.count, 2)
                    let indents = labels.map { label -> CGFloat in
                        let paragraph = label.attributedText?.attribute(
                            .paragraphStyle,
                            at: 0,
                            effectiveRange: nil
                        ) as? NSParagraphStyle
                        return paragraph?.firstLineHeadIndent ?? 0
                    }
                    XCTAssertEqual(indents, [24, 30])
                }
                if name == "paint.text.wrap-overflow-lynx" {
                    let labels = findTextLabels(view)
                    XCTAssertEqual(labels.count, 5)
                    XCTAssertEqual(labels[1].numberOfLines, 1)
                    XCTAssertEqual(labels[2].lineBreakMode, .byCharWrapping)
                    XCTAssertTrue(labels[3].attributedText?.string.contains("\u{2060}") == true)
                    XCTAssertEqual(labels[4].numberOfLines, 1)
                    XCTAssertEqual(labels[4].lineBreakMode, .byTruncatingTail)
                }
                if name == "paint.text.font-features-lynx" {
                    let labels = findTextLabels(view)
                    XCTAssertEqual(labels.count, 3)
                    XCTAssertEqual(
                        labels[0].whiskerFontFeatures,
                        [
                            WhiskerFontFeature(tag: "kern", value: 0),
                            WhiskerFontFeature(tag: "liga", value: 1),
                        ]
                    )
                    XCTAssertEqual(
                        labels[1].whiskerFontVariations,
                        [
                            WhiskerFontVariation(tag: "wdth", value: 90),
                            WhiskerFontVariation(tag: "wght", value: 650),
                        ]
                    )
                    XCTAssertEqual(labels[2].whiskerFontOpticalSizing, .auto)
                }
                if name == "paint.text.basic-style-lynx" {
                    let labels = findTextLabels(view)
                    XCTAssertEqual(labels.count, 1)
                    let label = try XCTUnwrap(labels.first)
                    XCTAssertEqual(label.whiskerFontFamilies, ["Whisker Fixture Sans", "system"])
                    XCTAssertEqual(label.whiskerResolvedFontFamily, "system")
                    XCTAssertEqual(label.font.pointSize, 20, accuracy: 0.001)
                    XCTAssertEqual(label.whiskerFontWeight, 650)
                    let traits = try XCTUnwrap(
                        label.font.fontDescriptor.object(forKey: .traits)
                            as? [UIFontDescriptor.TraitKey: Any]
                    )
                    let appliedWeight = try XCTUnwrap(
                        traits[.weight] as? NSNumber
                    )
                    XCTAssertGreaterThan(appliedWeight.doubleValue, 0)
                    XCTAssertEqual(label.whiskerFontStyle, .italic)
                    XCTAssertTrue(label.font.fontDescriptor.symbolicTraits.contains(.traitItalic))
                    XCTAssertEqual(try XCTUnwrap(label.whiskerLineHeight), 28)
                    XCTAssertEqual(label.whiskerLetterSpacing, 1.5)
                    let attributes = try XCTUnwrap(label.attributedText)
                    let paragraph = try XCTUnwrap(
                        attributes.attribute(.paragraphStyle, at: 0, effectiveRange: nil)
                            as? NSParagraphStyle
                    )
                    XCTAssertEqual(paragraph.minimumLineHeight, 28)
                    XCTAssertEqual(paragraph.maximumLineHeight, 28)
                    let kern = try XCTUnwrap(
                        attributes.attribute(.kern, at: 0, effectiveRange: nil) as? NSNumber
                    )
                    XCTAssertEqual(kern.doubleValue, 1.5)
                }
                let pixels = try capture()
                checkpoint = pixels
                if name != "paint.transform.projective-plane",
                   let samples = command["samples"] as? [[String: Any]] {
                    try assertPixelSamples(id: id, pixels: pixels, samples: samples)
                }
                if name != "paint.visual-effects.backdrop-blur",
                   let relations = command["relations"] as? [[String: Any]] {
                    try assertPixelRelations(id: id, pixels: pixels, relations: relations)
                }
            default:
                throw Failure("unsupported UIKit paint command")
            }
        }
        return try unwrap(checkpoint, "paint checkpoint")
    }

    private func measureText(_ command: [String: Any]) throws {
        let key = UInt64(try number(command, "key"))
        let value = try string(command, "text")
        let families = try (command["font_families"] as? [Any] ?? ["system"]).map {
            guard let family = $0 as? String else {
                throw Failure("measurement font family must be a string")
            }
            return family
        }
        guard !families.isEmpty else { throw Failure("measurement needs a font family") }
        let fontStyle: UInt8
        switch command["font_style"] as? String ?? "normal" {
        case "normal": fontStyle = 0
        case "italic": fontStyle = 1
        case "oblique": fontStyle = 2
        default: throw Failure("unknown measurement font style")
        }
        let fontFeatures = try (command["font_features"] as? [[String: Any]] ?? []).map {
            (tag: try string($0, "tag"), value: UInt32(try number($0, "value")))
        }
        let fontVariations = try (command["font_variations"] as? [[String: Any]] ?? []).map {
            (tag: try string($0, "tag"), value: Float(try number($0, "value")))
        }
        let fontOpticalSizing: UInt8
        switch command["font_optical_sizing"] as? String ?? "none" {
        case "auto": fontOpticalSizing = 0
        case "none": fontOpticalSizing = 1
        default: throw Failure("unknown measurement optical sizing")
        }
        let wrap: UInt8
        switch command["white_space"] as? String ?? "normal" {
        case "normal": wrap = 1
        case "no_wrap": wrap = 0
        default: throw Failure("unknown measurement white-space")
        }
        let wordBreak: UInt8
        switch command["word_break"] as? String ?? "normal" {
        case "normal": wordBreak = 0
        case "break_all": wordBreak = 1
        case "keep_all": wordBreak = 2
        default: throw Failure("unknown measurement word-break")
        }
        let maxLines = UInt32((command["max_lines"] as? NSNumber)?.uintValue ?? 0)
        let overflow: UInt8
        switch command["overflow"] as? String ?? "clip" {
        case "clip": overflow = 0
        case "ellipsis": overflow = 1
        default: throw Failure("unknown measurement overflow")
        }
        let direction: UInt8
        switch command["direction"] as? String ?? "auto" {
        case "auto": direction = 0
        case "left_to_right": direction = 1
        case "right_to_left": direction = 2
        default: throw Failure("unknown measurement direction")
        }
        let alignment: UInt8
        switch command["alignment"] as? String ?? "start" {
        case "start": alignment = 0
        case "end": alignment = 1
        case "left": alignment = 2
        case "right": alignment = 3
        case "center": alignment = 4
        default: throw Failure("unknown measurement alignment")
        }
        let indent = command["indent"] as? [String: Any]
        let indentLogicalPixels = Float(
            try indent.map { try number($0, "logical_pixels") } ?? 0
        )
        let indentPercentage = Float(
            try indent.map { try number($0, "percentage") } ?? 0
        )

        let textBytes = Array(value.utf8CString)
        let textStorage = UnsafeMutablePointer<CChar>.allocate(capacity: textBytes.count)
        textStorage.initialize(from: textBytes, count: textBytes.count)
        defer { textStorage.deallocate() }

        let familyReferences = UnsafeMutablePointer<WhiskerStringRef>.allocate(
            capacity: families.count
        )
        var familyStrings = [UnsafeMutablePointer<CChar>]()
        defer {
            familyReferences.deinitialize(count: families.count)
            familyReferences.deallocate()
            for storage in familyStrings { storage.deallocate() }
        }
        for (index, family) in families.enumerated() {
            let bytes = Array(family.utf8CString)
            let storage = UnsafeMutablePointer<CChar>.allocate(capacity: bytes.count)
            storage.initialize(from: bytes, count: bytes.count)
            familyStrings.append(storage)
            familyReferences.advanced(by: index).initialize(to: WhiskerStringRef(
                ptr: UnsafePointer(storage),
                len: bytes.count - 1
            ))
        }

        let featureStorage: UnsafeMutablePointer<WhiskerMobileFontFeature>? =
            fontFeatures.isEmpty ? nil : .allocate(capacity: fontFeatures.count)
        defer {
            featureStorage?.deinitialize(count: fontFeatures.count)
            featureStorage?.deallocate()
        }
        for (index, setting) in fontFeatures.enumerated() {
            var native = WhiskerMobileFontFeature()
            let tag = try fontTag(setting.tag)
            native.tag = (tag[0], tag[1], tag[2], tag[3])
            native.value = setting.value
            featureStorage?.advanced(by: index).initialize(to: native)
        }

        let variationStorage: UnsafeMutablePointer<WhiskerMobileFontVariation>? =
            fontVariations.isEmpty ? nil : .allocate(capacity: fontVariations.count)
        defer {
            variationStorage?.deinitialize(count: fontVariations.count)
            variationStorage?.deallocate()
        }
        for (index, setting) in fontVariations.enumerated() {
            var native = WhiskerMobileFontVariation()
            let tag = try fontTag(setting.tag)
            native.tag = (tag[0], tag[1], tag[2], tag[3])
            native.value = setting.value
            variationStorage?.advanced(by: index).initialize(to: native)
        }

        var request = WhiskerMobileMeasureRequest()
        request.key = key
        request.node = 1
        request.element_type = 2
        request.kind = UInt32(WHISKER_MEASURE_TEXT)
        request.environment_epoch = 1
        request.available_width = Float(try number(command, "available_width"))
        request.available_width_kind = switch command["available_width_kind"] as? String ?? "definite" {
        case "definite": 0
        case "min_content": 1
        case "max_content": 2
        default: throw Failure("unsupported available_width_kind")
        }
        request.available_height_kind = 2
        request.font_style = fontStyle
        request.wrap = wrap
        request.word_break = wordBreak
        request.max_lines = maxLines
        request.overflow = overflow
        request.text = WhiskerStringRef(
            ptr: UnsafePointer(textStorage),
            len: textBytes.count - 1
        )
        request.font_families = UnsafePointer(familyReferences)
        request.font_family_count = families.count
        request.font_size = Float(try number(command, "font_size"))
        request.font_weight = UInt16((command["font_weight"] as? NSNumber)?.uintValue ?? 400)
        request.line_height = Float(try number(command, "line_height"))
        request.letter_spacing = (command["letter_spacing"] as? NSNumber)?.floatValue ?? 0
        request.font_features = featureStorage.map { UnsafePointer($0) }
        request.font_feature_count = fontFeatures.count
        request.font_variations = variationStorage.map { UnsafePointer($0) }
        request.font_variation_count = fontVariations.count
        request.font_optical_sizing = fontOpticalSizing
        request.direction = direction
        request.alignment = alignment
        request.indent_logical_pixels = indentLogicalPixels
        request.indent_percentage = indentPercentage

        XCTAssertEqual(request.wrap, wrap)
        XCTAssertEqual(request.word_break, wordBreak)
        XCTAssertEqual(request.max_lines, maxLines)
        XCTAssertEqual(request.overflow, overflow)
        XCTAssertEqual(request.direction, direction)
        XCTAssertEqual(request.alignment, alignment)
        XCTAssertEqual(request.indent_logical_pixels, indentLogicalPixels)
        XCTAssertEqual(request.indent_percentage, indentPercentage)

        if id == "host.measure.text.direction" {
            let paragraph = whiskerTextParagraphStyle(
                request,
                widthBasis: CGFloat(request.available_width)
            )
            if key == 20 {
                XCTAssertEqual(paragraph.baseWritingDirection, .rightToLeft)
                XCTAssertEqual(paragraph.alignment, .left)
                XCTAssertEqual(paragraph.firstLineHeadIndent, 30, accuracy: 0.001)
            } else if key == 21 {
                XCTAssertEqual(paragraph.baseWritingDirection, .leftToRight)
                XCTAssertEqual(paragraph.alignment, .center)
                XCTAssertEqual(paragraph.firstLineHeadIndent, 0, accuracy: 0.001)
            }
        }

        if !fontFeatures.isEmpty || !fontVariations.isEmpty {
            XCTAssertEqual(request.font_feature_count, 2)
            let projectedFeatures = UnsafeBufferPointer(
                start: request.font_features,
                count: request.font_feature_count
            )
            XCTAssertEqual(projectedFeatures.map { decodedFontTag($0.tag) }, ["kern", "liga"])
            XCTAssertEqual(projectedFeatures.map(\.value), [0, 0])
            XCTAssertEqual(request.font_variation_count, 1)
            let variation = try XCTUnwrap(request.font_variations?.pointee)
            XCTAssertEqual(decodedFontTag(variation.tag), "wght")
            XCTAssertEqual(variation.value, 720)
            XCTAssertEqual(request.font_optical_sizing, 1)
        }

        if id == "host.measure.text.basic" {
            XCTAssertEqual(families, ["Whisker Fixture Missing", "system"])
            XCTAssertEqual(request.font_size, 20)
            XCTAssertEqual(request.font_weight, 650)
            XCTAssertEqual(request.font_style, 1)
            XCTAssertEqual(request.line_height, 28)
            XCTAssertEqual(request.letter_spacing, 1.5)
            let resolved = resolveWhiskerBaseFont(
                fontFamilies: families,
                fontSize: CGFloat(request.font_size),
                fontWeight: Int(request.font_weight),
                fontStyle: .italic
            )
            XCTAssertEqual(resolved.family, "system")
            XCTAssertTrue(
                resolved.font.fontDescriptor.symbolicTraits.contains(.traitItalic)
            )
            let traits = try XCTUnwrap(
                resolved.font.fontDescriptor.object(forKey: .traits)
                    as? [UIFontDescriptor.TraitKey: Any]
            )
            XCTAssertGreaterThan(
                try XCTUnwrap(traits[.weight] as? NSNumber).doubleValue,
                0
            )
        }

        var response = WhiskerMobileMeasureResponse()
        let accepted = withUnsafePointer(to: &request) { requestPointer in
            withUnsafeMutablePointer(to: &response) { responsePointer in
                whiskerIOSMeasure(
                    hostData(view),
                    requestPointer,
                    1,
                    responsePointer
                )
            }
        }
        guard accepted else { throw Failure("production iOS text measurer rejected fixture") }
        measurements[key] = response
    }

    private func checkpointMeasurement(_ command: [String: Any]) throws {
        let key = UInt64(try number(command, "key"))
        let response = try unwrap(measurements[key], "measurement key \(key)")
        XCTAssertEqual(response.status, UInt32(WHISKER_MEASURE_READY))
        XCTAssertEqual(response.key, key)
        XCTAssertGreaterThanOrEqual(response.width, Float(try number(command, "min_width")))
        XCTAssertLessThanOrEqual(response.width, Float(try number(command, "max_width")))
        XCTAssertGreaterThanOrEqual(response.height, Float(try number(command, "min_height")))
        XCTAssertLessThanOrEqual(response.height, Float(try number(command, "max_height")))
        XCTAssertEqual(response.metrics_mask & 3, 3)
        if id == "host.measure.text.basic" {
            XCTAssertGreaterThanOrEqual(response.height, 28)
        }
        checkpoint = Pixels(width: 0, height: 0, bytes: [])
    }

    private func emitPointer(_ command: [String: Any]) throws {
        let event: HostPointerEvent = switch try string(command, "event") {
        case "down": .down
        case "move": .move
        case "up": .up
        case "cancel": .cancel
        default: throw Failure("unknown pointer event")
        }
        let pointerKind = try fixturePointerKind(command)
        let input = try unwrap(makeWhiskerPointerDispatch(
            timestampMs: try number(command, "timestamp_ms"),
            event: event,
            pointerID: UInt64(try number(command, "pointer_id")),
            pointerKind: pointerKind,
            x: Float(try number(command, "x")),
            y: Float(try number(command, "y"))
        ), "production pointer ABI dispatch")
        XCTAssertEqual(input.timestampMs, try number(command, "timestamp_ms"))
        XCTAssertEqual(input.event, event.rawValue)
        XCTAssertNotEqual(input.pointerID, 0)
        XCTAssertEqual(input.pointerKind, pointerKind.rawValue)
        XCTAssertEqual(input.buttons, UInt32(try number(command, "buttons")))
        XCTAssertEqual(input.changedButton, Int16(try number(command, "changed_button")))
        pointerInput = input
    }

    private func checkpointInput(_ command: [String: Any]) throws {
        let input = try unwrap(pointerInput, "pointer input checkpoint")
        let event: HostPointerEvent = switch try string(command, "event") {
        case "down": .down
        case "move": .move
        case "up": .up
        case "cancel": .cancel
        default: throw Failure("unknown checkpoint pointer event")
        }
        let pointerKind = try fixturePointerKind(command)
        XCTAssertEqual(input.event, event.rawValue)
        XCTAssertEqual(input.pointerID, UInt64(try number(command, "pointer_id")))
        XCTAssertEqual(input.pointerKind, pointerKind.rawValue)
        XCTAssertEqual(input.x, Float(try number(command, "x")))
        XCTAssertEqual(input.y, Float(try number(command, "y")))
        checkpoint = Pixels(width: 0, height: 0, bytes: [])
    }

    private func fixturePointerKind(_ command: [String: Any]) throws -> HostPointerKind {
        switch try string(command, "pointer_kind") {
        case "mouse": .mouse
        case "touch": .touch
        case "pen": .pen
        case "unknown": .unknown
        default: throw Failure("unknown pointer kind")
        }
    }

    private func registerRasterResource(_ command: [String: Any]) throws {
        let id = UInt64(try number(command, "id"))
        let width = Int(try number(command, "width"))
        let height = Int(try number(command, "height"))
        let pixels = try objectArray(command, "pixels").map { try color($0) }
        guard id != 0, width > 0, height > 0, pixels.count == width * height else {
            throw Failure("invalid raster resource")
        }
        var bytes = pixels.flatMap { pixel -> [UInt8] in
            let alpha = CGFloat(pixel.alpha)
            return [
                UInt8((CGFloat(pixel.red) * alpha).rounded()),
                UInt8((CGFloat(pixel.green) * alpha).rounded()),
                UInt8((CGFloat(pixel.blue) * alpha).rounded()),
                UInt8((alpha * 255).rounded())
            ]
        }
        let colorSpace = CGColorSpace(name: CGColorSpace.sRGB) ?? CGColorSpaceCreateDeviceRGB()
        guard let context = CGContext(
            data: &bytes,
            width: width,
            height: height,
            bitsPerComponent: 8,
            bytesPerRow: width * 4,
            space: colorSpace,
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        ), let image = context.makeImage(), view.registerRasterResource(id: id, image: image) else {
            throw Failure("register raster resource")
        }
    }

    private func loadRasterResource(_ command: [String: Any]) throws {
        let id = UInt64(try number(command, "id"))
        let generation = UInt64(try number(command, "generation"))
        let fixture = try object(command, "source")
        let sourceKind: UInt32
        let identifier: String
        let data: Data
        switch try string(fixture, "kind") {
        case "bytes":
            guard let decoded = Data(base64Encoded: try string(fixture, "base64")) else {
                throw Failure("invalid base64 raster resource")
            }
            sourceKind = UInt32(WHISKER_RESOURCE_SOURCE_BYTES)
            identifier = try string(fixture, "media_type")
            data = decoded
        case "url":
            sourceKind = UInt32(WHISKER_RESOURCE_SOURCE_URL)
            identifier = try string(fixture, "value")
            data = Data()
        default:
            throw Failure("unsupported raster resource source")
        }
        guard dispatchResourceLoad(
            to: view,
            id: id,
            generation: generation,
            source: sourceKind,
            identifier: identifier,
            data: data
        ) else {
            throw Failure("load raster resource")
        }
    }

    private func releaseRasterResource(_ command: [String: Any]) throws {
        var raw = WhiskerMobileResourceCommand()
        raw.command = UInt32(WHISKER_RESOURCE_COMMAND_RELEASE)
        raw.source = UInt32(WHISKER_RESOURCE_SOURCE_NONE)
        raw.resource = UInt64(try number(command, "id"))
        raw.generation = UInt64(try number(command, "generation"))
        let accepted = withUnsafePointer(to: &raw) { pointer in
            whiskerIOSResourceCommand(hostData(view), pointer)
        }
        guard accepted else {
            throw Failure("release raster resource")
        }
    }

    private func checkpointRasterResource(_ command: [String: Any]) throws {
        let id = UInt64(try number(command, "id"))
        let generation = UInt64(try number(command, "generation"))
        let expected = try string(command, "state")
        let state = try awaitResourceState(in: view, id: id, generation: generation)
        switch (expected, state) {
        case let ("ready", .ready(width, height)):
            guard width == Int(try number(command, "width")),
                  height == Int(try number(command, "height")) else {
                throw Failure("raster resource dimensions disagree")
            }
        case ("failed", .failed), ("released", .released):
            break
        default:
            throw Failure("raster resource state disagrees")
        }
    }

    private func present(_ command: [String: Any]) throws {
        let revision = UInt64(try number(command, "revision"))
        let values = try numberArray(command, "rect")
        guard values.count == 4 else { throw Failure("box rect needs four values") }
        let content = try command["content_box"].map { _ in
            try numberArray(command, "content_box")
        } ?? [0, 0, values[2], values[3]]
        guard content.count == 4 else { throw Failure("content box needs four values") }
        let layout = FrameLayout(border: rect(values), content: rect(content))
        view.present([
            operation(tag: UInt32(WHISKER_OP_CREATE), member: 1),
            operation(tag: UInt32(WHISKER_OP_LAYOUT), payload: .layout(layout)),
            operation(tag: UInt32(WHISKER_OP_PAINT), payload: .paint(try boxPaint(command))),
        ], target: revision)
    }

    private func presentScene(_ command: [String: Any]) throws {
        let revision = UInt64(try number(command, "revision"))
        let fixtures = try objectArray(command, "nodes").map(sceneNode)
        var operations = fixtures.map {
            operation(
                tag: UInt32(WHISKER_OP_CREATE),
                node: $0.id,
                member: $0.text == nil ? 1 : 2
            )
        }
        var childCounts: [UInt64: UInt32] = [:]
        for fixture in fixtures {
            guard let parent = fixture.parent else { continue }
            let index = childCounts[parent, default: 0]
            operations.append(operation(
                tag: UInt32(WHISKER_OP_INSERT),
                parent: parent,
                child: fixture.id,
                index: index
            ))
            childCounts[parent] = index + 1
        }
        for fixture in fixtures {
            operations.append(operation(
                tag: UInt32(WHISKER_OP_LAYOUT),
                node: fixture.id,
                payload: .layout(fixture.layout)
            ))
            operations.append(operation(
                tag: UInt32(WHISKER_OP_PAINT),
                node: fixture.id,
                payload: .paint(fixture.paint)
            ))
            if let text = fixture.text {
                operations.append(operation(
                    tag: UInt32(WHISKER_OP_TEXT),
                    node: fixture.id,
                    payload: .text(text)
                ))
            }
            operations.append(operation(
                tag: UInt32(WHISKER_OP_CLIP),
                node: fixture.id,
                flags: fixture.clipFlags
            ))
            if let transform = fixture.transform {
                operations.append(operation(
                    tag: UInt32(WHISKER_OP_TRANSFORM),
                    node: fixture.id,
                    payload: .transform(transform)
                ))
            }
            if let opacity = fixture.opacity {
                operations.append(operation(
                    tag: UInt32(WHISKER_OP_OPACITY),
                    node: fixture.id,
                    scalar: opacity
                ))
            }
            if let visible = fixture.visible {
                operations.append(operation(
                    tag: UInt32(WHISKER_OP_VISIBILITY),
                    node: fixture.id,
                    integer: visible ? 1 : 0
                ))
            }
            if let zOrder = fixture.zOrder {
                operations.append(operation(
                    tag: UInt32(WHISKER_OP_Z_ORDER),
                    node: fixture.id,
                    integer: zOrder
                ))
            }
            if !fixture.backgroundLayers.isEmpty {
                operations.append(operation(
                    tag: UInt32(WHISKER_OP_BACKGROUND_LAYERS),
                    node: fixture.id,
                    payload: .layers(fixture.backgroundLayers)
                ))
            }
            if !fixture.boxShadows.isEmpty {
                operations.append(operation(
                    tag: UInt32(WHISKER_OP_BOX_SHADOWS),
                    node: fixture.id,
                    payload: .shadows(fixture.boxShadows)
                ))
            }
            if let clipPath = fixture.clipPath {
                operations.append(operation(
                    tag: UInt32(WHISKER_OP_CLIP_PATH),
                    node: fixture.id,
                    payload: .clip(clipPath)
                ))
            }
            if let backdropBlur = fixture.backdropBlur {
                operations.append(operation(
                    tag: UInt32(WHISKER_OP_BACKDROP_BLUR),
                    node: fixture.id,
                    scalar: backdropBlur
                ))
            }
            operations.append(operation(
                tag: UInt32(WHISKER_OP_IMAGE_RENDERING),
                node: fixture.id,
                integer: fixture.imageRendering
            ))
            operations.append(operation(
                tag: UInt32(WHISKER_OP_CURSOR),
                node: fixture.id,
                integer: fixture.cursor
            ))
            operations.append(operation(
                tag: UInt32(WHISKER_OP_HIT_TEST),
                node: fixture.id,
                integer: fixture.pointerEvents
            ))
        }
        view.present(operations, target: revision)
    }

    private func capture() throws -> Pixels {
        guard logicalSize.width > 0, logicalSize.height > 0 else {
            throw Failure("fixture has no surface")
        }
        view.frame = CGRect(origin: .zero, size: logicalSize)
        view.setNeedsLayout()
        view.layoutIfNeeded()
        setContentScale(surfaceScale, in: view)
        view.layoutIfNeeded()
        let width = Int(logicalSize.width.rounded())
        let height = Int(logicalSize.height.rounded())
        var bytes = [UInt8](repeating: 0, count: width * height * 4)
        let colorSpace = CGColorSpaceCreateDeviceRGB()
        guard let context = CGContext(
            data: &bytes,
            width: width,
            height: height,
            bitsPerComponent: 8,
            bytesPerRow: width * 4,
            space: colorSpace,
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        ) else { throw Failure("create UIKit checkpoint context") }
        context.translateBy(x: 0, y: CGFloat(height))
        context.scaleBy(x: 1, y: -1)
        renderLayer(of: view, in: context)
        return Pixels(width: width, height: height, bytes: bytes)
    }
}

private func setContentScale(_ scale: CGFloat, in view: UIView) {
    view.contentScaleFactor = scale
    view.setNeedsDisplay()
    view.subviews.forEach { setContentScale(scale, in: $0) }
}

@MainActor
private func awaitResourceState(
    in view: WhiskerView,
    id: UInt64,
    generation: UInt64
) throws -> WhiskerRasterResourceState {
    try awaitResourceState(id: id, generation: generation) {
        view.rasterResourceState(id: id, generation: generation)
    }
}

@MainActor
private func awaitResourceState(
    in service: HostResourceService,
    id: UInt64,
    generation: UInt64
) throws -> WhiskerRasterResourceState {
    try awaitResourceState(id: id, generation: generation) {
        service.state(id: id, generation: generation)
    }
}

@MainActor
private func awaitResourceState(
    id: UInt64,
    generation: UInt64,
    read: () -> WhiskerRasterResourceState?
) throws -> WhiskerRasterResourceState {
    let deadline = Date().addingTimeInterval(5)
    repeat {
        if let state = read(), state != .loading { return state }
        RunLoop.current.run(mode: .default, before: Date().addingTimeInterval(0.01))
    } while Date() < deadline
    throw Failure("timed out waiting for raster resource \(id):\(generation)")
}

private func fixturePNGData() throws -> Data {
    let encoded = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAF0lEQVR4nAXBAQEAAACCIKb33EBkQpUOQdYIeRyCeLsAAAAASUVORK5CYII="
    return try unwrap(Data(base64Encoded: encoded), "fixture PNG")
}

@MainActor
private func dispatchResourceLoad(
    to view: WhiskerView,
    id: UInt64,
    generation: UInt64,
    source: UInt32,
    identifier: String,
    data: Data
) -> Bool {
    let identifierBytes = Array(identifier.utf8CString)
    return identifierBytes.withUnsafeBufferPointer { identifierBuffer in
        data.withUnsafeBytes { dataBuffer in
            var raw = WhiskerMobileResourceCommand()
            raw.command = UInt32(WHISKER_RESOURCE_COMMAND_LOAD)
            raw.kind = UInt32(WHISKER_RESOURCE_RASTER_IMAGE)
            raw.source = source
            raw.resource = id
            raw.generation = generation
            raw.identifier = WhiskerStringRef(
                ptr: identifierBuffer.baseAddress,
                len: identifierBuffer.count - 1
            )
            raw.data = WhiskerBytesRef(
                ptr: dataBuffer.baseAddress?.assumingMemoryBound(to: UInt8.self),
                len: dataBuffer.count
            )
            return withUnsafePointer(to: &raw) { pointer in
                whiskerIOSResourceCommand(hostData(view), pointer)
            }
        }
    }
}

private struct Pixels {
    let width: Int
    let height: Int
    let bytes: [UInt8]
}

private struct SceneFixtureNode {
    let id: UInt64
    let parent: UInt64?
    let layout: FrameLayout
    let paint: FrameBoxPaint
    let clipFlags: UInt32
    let transform: [Float]?
    let opacity: Float?
    let visible: Bool?
    let zOrder: Int32?
    let text: FrameText?
    let backgroundLayers: [FrameBackgroundLayer]
    let boxShadows: [FrameBoxShadow]
    let backdropBlur: Float?
    let imageRendering: Int32
    let cursor: Int32
    let pointerEvents: Int32
    let clipPath: FrameClipPath?
}

private struct Failure: Error, CustomStringConvertible {
    let description: String
    init(_ description: String) { self.description = description }
}

private func sceneNode(_ fixture: [String: Any]) throws -> SceneFixtureNode {
    let id = UInt64(try number(fixture, "id"))
    let parent = (fixture["parent"] as? NSNumber).map { UInt64($0.doubleValue) }
    let border = try numberArray(fixture, "rect")
    guard border.count == 4 else { throw Failure("scene node rect needs four values") }
    let content = try fixture["content_box"].map { _ in
        try numberArray(fixture, "content_box")
    } ?? [0, 0, border[2], border[3]]
    guard content.count == 4 else { throw Failure("content box needs four values") }
    let layout = FrameLayout(border: rect(border), content: rect(content))
    let clip = fixture["clip"] as? [String: Any]
    let horizontal = try clip.map { try string($0, "horizontal") } ?? "visible"
    let vertical = try clip.map { try string($0, "vertical") } ?? "visible"
    guard horizontal == "visible" || horizontal == "hidden",
          vertical == "visible" || vertical == "hidden" else {
        throw Failure("unknown overflow clip")
    }
    let flags = UInt32(horizontal == "hidden" ? 1 : 0) |
        UInt32(vertical == "hidden" ? 2 : 0)
    let transform: [Float]?
    if let raw = fixture["transform"] as? [NSNumber] {
        guard raw.count == 16 else { throw Failure("transform needs sixteen values") }
        transform = raw.map { $0.floatValue }
    } else {
        transform = nil
    }
    let opacity = (fixture["opacity"] as? NSNumber)?.floatValue
    let visible: Bool?
    if let visibility = fixture["visibility"] as? String {
        guard visibility == "visible" || visibility == "hidden" else {
            throw Failure("unknown visibility")
        }
        visible = visibility == "visible"
    } else {
        visible = nil
    }
    let zOrder: Int32?
    if let number = fixture["z_order"] as? NSNumber {
        let value = number.int64Value
        guard value >= Int64(Int32.min), value <= Int64(Int32.max) else {
            throw Failure("z-order is outside signed 32-bit range")
        }
        zOrder = Int32(value)
    } else {
        zOrder = nil
    }
    let text: FrameText?
    if let raw = fixture["text"] as? [String: Any] {
        let shadow = raw["shadow"] as? [String: Any]
        let decoration = raw["decoration"] as? [String: Any]
        let alignment: UInt32
        switch raw["alignment"] as? String ?? "start" {
        case "start": alignment = 0
        case "end": alignment = 1
        case "left": alignment = 2
        case "right": alignment = 3
        case "center": alignment = 4
        default: throw Failure("unknown text alignment")
        }
        let direction: UInt32
        switch raw["direction"] as? String ?? "auto" {
        case "auto": direction = 0
        case "left_to_right": direction = 1
        case "right_to_left": direction = 2
        default: throw Failure("unknown text direction")
        }
        let indent = raw["indent"] as? [String: Any]
        let wordBreak: UInt32
        switch raw["word_break"] as? String ?? "normal" {
        case "normal": wordBreak = 0
        case "break_all": wordBreak = 1
        case "keep_all": wordBreak = 2
        default: throw Failure("unknown word-break")
        }
        let fontStyle: UInt32
        switch raw["font_style"] as? String ?? "normal" {
        case "normal": fontStyle = 0
        case "italic": fontStyle = 1
        case "oblique": fontStyle = 2
        default: throw Failure("unknown font style")
        }
        text = FrameText(
            value: try string(raw, "value"),
            fontFamilies: try (raw["font_families"] as? [Any] ?? ["system"]).map {
                guard let family = $0 as? String else {
                    throw Failure("font family must be a string")
                }
                return family
            },
            fontSize: Float(try number(raw, "font_size")),
            fontWeight: UInt32((raw["font_weight"] as? NSNumber)?.intValue ?? 400),
            fontStyle: fontStyle,
            lineHeight: (raw["line_height"] as? NSNumber)?.floatValue ?? 0,
            letterSpacing: (raw["letter_spacing"] as? NSNumber)?.floatValue ?? 0,
            color: try color(object(raw, "color")),
            direction: direction,
            alignment: alignment,
            indentLogicalPixels: Float(try indent.map { try number($0, "logical_pixels") } ?? 0),
            indentPercentage: Float(try indent.map { try number($0, "percentage") } ?? 0),
            wraps: (raw["white_space"] as? String ?? "normal") == "normal",
            wordBreak: wordBreak,
            maxLines: UInt32((raw["max_lines"] as? NSNumber)?.uintValue ?? 0),
            hasEllipsis: (raw["overflow"] as? String ?? "clip") == "ellipsis",
            fontFeatures: try (raw["font_features"] as? [[String: Any]] ?? []).map {
                (try string($0, "tag"), UInt32(try number($0, "value")))
            },
            fontVariations: try (raw["font_variations"] as? [[String: Any]] ?? []).map {
                (try string($0, "tag"), Float(try number($0, "value")))
            },
            hasOpticalSizing: (raw["font_optical_sizing"] as? String ?? "none") == "auto",
            decorationFlags: try decoration.map {
                switch try string($0, "line") {
                case "underline": 1
                case "line_through": 2
                default: throw Failure("unknown text decoration line")
                }
            } ?? 0,
            decorationStyle: try decoration.map {
                switch try string($0, "style") {
                case "solid": 0
                case "double": 1
                case "dotted": 2
                case "dashed": 3
                case "wavy": 4
                default: throw Failure("unknown text decoration style")
                }
            } ?? 0,
            decorationColor: try decoration.map { try color(object($0, "color")) } ?? FrameColor(),
            shadow: try shadow.map {
                let offset = try numberArray($0, "offset")
                return (
                    CGSize(width: offset[0], height: offset[1]),
                    Float(try number($0, "blur_radius")),
                    try color(object($0, "color"))
                )
            }
        )
    } else {
        text = nil
    }
    let layers = fixture["background_layers"] as? [[String: Any]] ?? []
    let backgroundLayers = if layers.isEmpty {
        try sceneImage(fixture).map { [try sceneBackgroundLayer(fixture["background_layer"], image: $0)] } ?? []
    } else {
        try layers.map { layer in
            guard let image = try sceneImage(object(layer, "image")) else {
                throw Failure("background layer needs one supported image")
            }
            return try sceneBackgroundLayer(layer["geometry"], image: image)
        }
    }
    let boxShadows = try (fixture["box_shadows"] as? [[String: Any]] ?? []).map {
        try sceneBoxShadow($0)
    }
    let backdropBlur = (fixture["backdrop_blur"] as? NSNumber)?.floatValue
    let imageRendering: Int32 = switch fixture["image_rendering"] as? String {
    case "pixelated": Int32(WHISKER_IMAGE_RENDERING_PIXELATED)
    case "crisp_edges": Int32(WHISKER_IMAGE_RENDERING_CRISP_EDGES)
    default: Int32(WHISKER_IMAGE_RENDERING_AUTO)
    }
    let cursor: Int32 = switch fixture["cursor"] as? String {
    case "pointer": 5
    case "text": 10
    case "grab": 17
    case "none": 2
    default: 0
    }
    let pointerEvents: Int32 = fixture["pointer_events"] as? String == "none" ? 1 : 0
    let clipPath = try (fixture["clip_path"] as? [String: Any]).map(sceneClipPath)
    return SceneFixtureNode(
        id: id,
        parent: parent,
        layout: layout,
        paint: try boxPaint(fixture),
        clipFlags: flags,
        transform: transform,
        opacity: opacity,
        visible: visible,
        zOrder: zOrder,
        text: text,
        backgroundLayers: backgroundLayers,
        boxShadows: boxShadows,
        backdropBlur: backdropBlur,
        imageRendering: imageRendering,
        cursor: cursor,
        pointerEvents: pointerEvents,
        clipPath: clipPath
    )
}

private func fontTag(_ value: String) throws -> [UInt8] {
    let bytes = Array(value.utf8)
    guard bytes.count == 4, bytes.allSatisfy({ (0x20...0x7e).contains($0) }) else {
        throw Failure("OpenType tag must contain four printable ASCII bytes")
    }
    return bytes
}

private func decodedFontTag<T>(_ value: T) -> String {
    withUnsafeBytes(of: value) { String(decoding: $0, as: UTF8.self) }
}

private func sceneClipPath(_ fixture: [String: Any]) throws -> FrameClipPath {
    let shape = try object(fixture, "shape")
    let kind = try string(shape, "kind")
    let referenceBox = try backgroundBox(fixture["reference_box"] as? String ?? "border")
    if kind == "circle" {
        let center = try (shape["center"] as? [Any] ?? []).map(lengthPercentage)
        guard center.count == 2 else { throw Failure("circle needs a center") }
        return FrameClipPath(
            referenceBox: referenceBox, kind: UInt32(WHISKER_CLIP_SHAPE_CIRCLE),
            lengths: [try lengthPercentage(shape["radius"] as Any)] + center)
    }
    if kind == "ellipse" {
        let radii = try (shape["radii"] as? [Any] ?? []).map(lengthPercentage)
        let center = try (shape["center"] as? [Any] ?? []).map(lengthPercentage)
        guard radii.count == 2, center.count == 2 else { throw Failure("ellipse needs radii and center") }
        return FrameClipPath(
            referenceBox: referenceBox, kind: UInt32(WHISKER_CLIP_SHAPE_ELLIPSE),
            lengths: radii + center)
    }
    if kind == "path" {
        guard let rawCommands = shape["commands"] as? [[String: Any]], !rawCommands.isEmpty else {
            throw Failure("path clip needs commands")
        }
        let commands = try rawCommands.map { raw -> (kind: UInt32, points: [HostLengthPercentage]) in
            let name = try string(raw, "command")
            let fields: [String]
            let commandKind: UInt32
            switch name {
            case "move_to": commandKind = UInt32(WHISKER_PATH_MOVE_TO); fields = ["point"]
            case "line_to": commandKind = UInt32(WHISKER_PATH_LINE_TO); fields = ["point"]
            case "quadratic_to": commandKind = UInt32(WHISKER_PATH_QUADRATIC_TO); fields = ["control", "end"]
            case "cubic_to": commandKind = UInt32(WHISKER_PATH_CUBIC_TO); fields = ["control_1", "control_2", "end"]
            case "close": commandKind = UInt32(WHISKER_PATH_CLOSE); fields = []
            default: throw Failure("unsupported path command")
            }
            let points = try fields.flatMap { field in
                guard let pair = raw[field] as? [Any], pair.count == 2 else {
                    throw Failure("path point needs two coordinates")
                }
                return try pair.map(lengthPercentage)
            }
            return (commandKind, points)
        }
        return FrameClipPath(
            referenceBox: referenceBox,
            kind: UInt32(WHISKER_CLIP_SHAPE_PATH),
            isEvenOdd: (shape["fill_rule"] as? String) == "even_odd",
            commands: commands
        )
    }
    guard kind == "inset" else { throw Failure("unsupported clip-path shape") }
    guard let rawEdges = shape["edges"] as? [Any],
          let rawRadii = shape["radii"] as? [Any] else {
        throw Failure("inset clip-path needs edge and radius arrays")
    }
    let edges = try rawEdges.map(lengthPercentage)
    guard edges.count == 4, rawRadii.count == 4 else {
        throw Failure("inset clip-path needs four edges and radii")
    }
    let radii = try rawRadii.map { value -> (Float, Float) in
        if let number = value as? NSNumber {
            return (number.floatValue, number.floatValue)
        }
        guard let pair = value as? [NSNumber] else {
            throw Failure("clip-path radius must be a number or pair")
        }
        guard pair.count == 2 else { throw Failure("clip-path radius pair needs two values") }
        return (pair[0].floatValue, pair[1].floatValue)
    }
    return FrameClipPath(
        referenceBox: referenceBox,
        kind: UInt32(WHISKER_CLIP_SHAPE_INSET),
        lengths: edges
            + radii.map { HostLengthPercentage(length: $0.0) }
            + radii.map { HostLengthPercentage(length: $0.1) }
    )
}

private func sceneBoxShadow(_ fixture: [String: Any]) throws -> FrameBoxShadow {
    let offset = try numberArray(fixture, "offset")
    guard offset.count == 2 else { throw Failure("box shadow offset needs two values") }
    return FrameBoxShadow(
        offset: CGSize(width: offset[0], height: offset[1]),
        blurRadius: Float(try number(fixture, "blur_radius")),
        spreadRadius: Float(try number(fixture, "spread_radius")),
        color: try color(try object(fixture, "color")),
        inset: (fixture["inset"] as? Bool) == true
    )
}

private func sceneGradientStops(_ gradient: [String: Any]) throws -> [FrameGradientStop] {
    let stops = try objectArray(gradient, "stops").map {
        FrameGradientStop(
            color: try color(try object($0, "color")),
            position: HostLengthPercentage(fraction: Float(try number($0, "position")))
        )
    }
    guard stops.count >= 2 else { throw Failure("gradient needs at least two stops") }
    return stops
}

private func sceneImage(_ fixture: [String: Any]) throws -> FrameBackgroundLayer.Image? {
    if let resource = fixture["resource"] as? NSNumber {
        guard resource.uint64Value != 0 else { throw Failure("resource id must be non-zero") }
        return .resource(resource.uint64Value)
    }
    if let gradient = fixture["linear_gradient"] as? [String: Any] {
        return .linear(
            degrees: Float(try number(gradient, "angle_degrees")),
            stops: try sceneGradientStops(gradient))
    }
    if let gradient = fixture["radial_gradient"] as? [String: Any] {
        let center = try numberArray(gradient, "center").map(length)
        let radii = try numberArray(gradient, "radii").map(length)
        guard center.count == 2, radii.count == 2 else {
            throw Failure("radial gradient needs a center and two radii")
        }
        return .radial(center + radii, stops: try sceneGradientStops(gradient))
    }
    if let gradient = fixture["conic_gradient"] as? [String: Any] {
        let center = try numberArray(gradient, "center").map(length)
        guard center.count == 2 else { throw Failure("conic gradient needs a center") }
        return .conic(
            degrees: Float(try number(gradient, "from_degrees")), center: center,
            stops: try sceneGradientStops(gradient))
    }
    return nil
}

private func sceneBackgroundLayer(
    _ value: Any?, image: FrameBackgroundLayer.Image
) throws -> FrameBackgroundLayer {
    var layer = FrameBackgroundLayer(image: image)
    guard let value else { return layer }
    guard let object = value as? [String: Any] else {
        throw Failure("background_layer must be an object")
    }
    if let position = object["position"] as? [Any] {
        layer.position = try position.map(lengthPercentage)
    }
    guard layer.position.count == 2 else { throw Failure("background layer position needs two axes") }
    layer.size = try sceneBackgroundSize(object["size"])
    layer.repeatX = try backgroundRepeat(object["repeat_x"] as? String ?? "repeat")
    layer.repeatY = try backgroundRepeat(object["repeat_y"] as? String ?? "repeat")
    layer.origin = try backgroundBox(object["origin"] as? String ?? "padding")
    layer.clip = try backgroundBox(object["clip"] as? String ?? "border")
    return layer
}

private func sceneBackgroundSize(_ value: Any?) throws -> FrameBackgroundLayer.Size {
    guard let value else { return .auto }
    if let keyword = value as? String {
        return switch keyword {
        case "auto": .auto
        case "cover": .cover
        case "contain": .contain
        default: throw Failure("unsupported background size keyword")
        }
    }
    if let pair = value as? [Any] {
        guard pair.count == 2 else { throw Failure("background size needs two axes") }
        return .explicit(width: try lengthPercentage(pair[0]), height: try lengthPercentage(pair[1]))
    }
    if let object = value as? [String: Any] {
        let width = try optionalLengthPercentage(object["width"])
        let height = try optionalLengthPercentage(object["height"])
        return width == nil && height == nil ? .auto : .explicit(width: width, height: height)
    }
    throw Failure("background size must be a keyword, pair, or width/height object")
}

private func optionalLengthPercentage(
    _ value: Any?
) throws -> HostLengthPercentage? {
    guard let value, !(value is NSNull) else { return nil }
    return try lengthPercentage(value)
}

private func lengthPercentage(_ value: Any) throws -> HostLengthPercentage {
    guard let object = value as? [String: Any] else {
        throw Failure("length-percentage must be an object")
    }
    return HostLengthPercentage(
        length: Float(try number(object, "length")),
        fraction: (object["fraction"] as? NSNumber)?.floatValue ?? 0
    )
}

private func backgroundRepeat(_ value: String) throws -> UInt32 {
    switch value {
    case "repeat": UInt32(WHISKER_BACKGROUND_REPEAT)
    case "no_repeat": UInt32(WHISKER_BACKGROUND_NO_REPEAT)
    case "space": UInt32(WHISKER_BACKGROUND_SPACE)
    case "round": UInt32(WHISKER_BACKGROUND_ROUND)
    default: throw Failure("unsupported background repeat")
    }
}

private func backgroundBox(_ value: String) throws -> UInt32 {
    switch value {
    case "border": UInt32(WHISKER_BACKGROUND_BOX_BORDER)
    case "padding": UInt32(WHISKER_BACKGROUND_BOX_PADDING)
    case "content": UInt32(WHISKER_BACKGROUND_BOX_CONTENT)
    case "border_area": UInt32(WHISKER_BACKGROUND_BOX_BORDER_AREA)
    default: throw Failure("unsupported background box")
    }
}

private func rect(_ values: [Double]) -> CGRect {
    CGRect(x: values[0], y: values[1], width: values[2], height: values[3])
}

private func boxPaint(_ command: [String: Any]) throws -> FrameBoxPaint {
    var value = FrameBoxPaint()
    value.background = try color(try object(command, "background"))
    guard let border = command["border"] as? [String: Any] else { return value }
    let widths = try numberArray(border, "widths").map(length)
    let colors = try objectArray(border, "colors").map(color)
    let styles = try stringArray(border, "styles").map(borderStyle)
    let radii = try radiusPairs(border)
    guard widths.count == 4, colors.count == 4, styles.count == 4, radii.count == 4 else {
        throw Failure("border arrays need four values")
    }
    value.widths = widths
    value.colors = colors
    value.styles = styles
    value.radiiHorizontal = radii.map { length($0.0) }
    value.radiiVertical = radii.map { length($0.1) }
    return value
}

private func radiusPairs(_ border: [String: Any]) throws -> [(Double, Double)] {
    guard let values = border["radii"] as? [Any] else { throw Failure("missing or invalid radii") }
    return try values.map { value in
        if let number = value as? NSNumber {
            let radius = number.doubleValue
            return (radius, radius)
        }
        if let pair = value as? [NSNumber], pair.count == 2 {
            return (pair[0].doubleValue, pair[1].doubleValue)
        }
        throw Failure("radius must be a number or horizontal/vertical pair")
    }
}

private func color(_ fixture: [String: Any]) throws -> FrameColor {
    let rgba: (UInt8, UInt8, UInt8, Float)
    if try string(fixture, "kind") == "named" {
        switch try string(fixture, "value") {
        case "aqua": rgba = (0, 255, 255, 1)
        case "black": rgba = (0, 0, 0, 1)
        case "blue": rgba = (0, 0, 255, 1)
        case "gray": rgba = (128, 128, 128, 1)
        case "green": rgba = (0, 128, 0, 1)
        case "gold": rgba = (255, 215, 0, 1)
        case "red": rgba = (255, 0, 0, 1)
        case "transparent": rgba = (0, 0, 0, 0)
        case "white": rgba = (255, 255, 255, 1)
        default: throw Failure("unsupported fixture named color")
        }
    } else {
        rgba = (
            UInt8(try number(fixture, "red")),
            UInt8(try number(fixture, "green")),
            UInt8(try number(fixture, "blue")),
            Float(try number(fixture, "alpha"))
        )
    }
    return FrameColor(red: rgba.0, green: rgba.1, blue: rgba.2, alpha: rgba.3)
}

private func length(_ value: Double) -> HostLengthPercentage {
    HostLengthPercentage(length: Float(value))
}

private func borderStyle(_ value: String) throws -> UInt32 {
    let names = ["none", "hidden", "solid", "dashed", "dotted", "double", "groove", "ridge", "inset", "outset"]
    guard let index = names.firstIndex(of: value) else { throw Failure("unknown border style") }
    return UInt32(index)
}

private var fixtureRoot: URL {
    URL(fileURLWithPath: #filePath)
        .deletingLastPathComponent()
        .deletingLastPathComponent()
        .deletingLastPathComponent()
        .deletingLastPathComponent()
        .deletingLastPathComponent()
        .appendingPathComponent("tests/host-conformance")
}

private func json(at url: URL) throws -> [String: Any] {
    try unwrap(try JSONSerialization.jsonObject(with: Data(contentsOf: url)) as? [String: Any], url.path)
}

private func object(_ value: [String: Any], _ key: String) throws -> [String: Any] {
    try unwrap(value[key] as? [String: Any], key)
}

private func array(_ value: [String: Any], _ key: String) throws -> [[String: Any]] {
    try objectArray(value, key)
}

private func objectArray(_ value: [String: Any], _ key: String) throws -> [[String: Any]] {
    try unwrap(value[key] as? [[String: Any]], key)
}

private func numberArray(_ value: [String: Any], _ key: String) throws -> [Double] {
    try unwrap(value[key] as? [Double], key)
}

private func stringArray(_ value: [String: Any], _ key: String) throws -> [String] {
    try unwrap(value[key] as? [String], key)
}

private func string(_ value: [String: Any], _ key: String) throws -> String {
    try unwrap(value[key] as? String, key)
}

private func number(_ value: [String: Any], _ key: String) throws -> Double {
    try unwrap(value[key] as? NSNumber, key).doubleValue
}

private func unwrap<T>(_ value: T?, _ context: String) throws -> T {
    guard let value else { throw Failure("missing or invalid \(context)") }
    return value
}

private func largestDifference(_ left: [UInt8], _ right: [UInt8]) -> UInt8 {
    zip(left, right).map { $0 > $1 ? $0 - $1 : $1 - $0 }.max() ?? 0
}

private func assertPixelSamples(
    id: String,
    pixels: Pixels,
    samples: [[String: Any]]
) throws {
    for sample in samples {
        let point = try numberArray(sample, "point")
        guard point.count == 2 else { throw Failure("pixel sample needs two coordinates") }
        let x = Int(point[0].rounded(.down))
        let y = Int(point[1].rounded(.down))
        guard x >= 0, x < pixels.width, y >= 0, y < pixels.height else {
            throw Failure("pixel sample is outside the surface")
        }
        let offset = (y * pixels.width + x) * 4
        let actual = Array(pixels.bytes[offset..<(offset + 4)])
        let expectedColor = try color(try object(sample, "color"))
        let expected = [
            expectedColor.red,
            expectedColor.green,
            expectedColor.blue,
            UInt8((expectedColor.alpha * 255).rounded())
        ]
        let tolerance = UInt8((sample["tolerance"] as? NSNumber)?.uint8Value ?? 0)
        let difference = largestDifference(actual, expected)
        XCTAssertLessThanOrEqual(
            difference,
            tolerance,
            "\(id) sample (\(x), \(y)): \(actual) != \(expected)"
        )
    }
}

private func assertPixelRelations(
    id: String,
    pixels: Pixels,
    relations: [[String: Any]]
) throws {
    for relation in relations {
        let firstPoint = try numberArray(relation, "first")
        let secondPoint = try numberArray(relation, "second")
        guard firstPoint.count == 2, secondPoint.count == 2 else {
            throw Failure("pixel relation needs two coordinates per point")
        }
        let first = try pixel(at: firstPoint, in: pixels)
        let second = try pixel(at: secondPoint, in: pixels)
        let firstLuminance = luminance(first)
        let secondLuminance = luminance(second)
        let minimum = UInt32(try number(relation, "minimum_difference"))
        let matches: Bool
        switch try string(relation, "relation") {
        case "lighter": matches = firstLuminance >= secondLuminance + minimum
        case "darker": matches = firstLuminance + minimum <= secondLuminance
        default: throw Failure("unknown pixel relation")
        }
        XCTAssertTrue(
            matches,
            "\(id) relation: \(first) (\(firstLuminance)) vs \(second) (\(secondLuminance))"
        )
    }
}

private func pixel(at point: [Double], in pixels: Pixels) throws -> [UInt8] {
    let x = Int(point[0].rounded(.down))
    let y = Int(point[1].rounded(.down))
    guard x >= 0, x < pixels.width, y >= 0, y < pixels.height else {
        throw Failure("pixel relation is outside the surface")
    }
    let offset = (y * pixels.width + x) * 4
    return Array(pixels.bytes[offset..<(offset + 4)])
}

private func containsActiveBackdropBlur(_ view: UIView) -> Bool {
    if let blur = view as? HostBackdropBlurView, !blur.isHidden {
        return true
    }
    return view.subviews.contains(where: containsActiveBackdropBlur)
}

private func findLabel(_ view: UIView) -> UILabel? {
    if let label = view as? UILabel { return label }
    return view.subviews.lazy.compactMap(findLabel).first
}

private func findTextLabels(_ view: UIView) -> [WhiskerTextLabel] {
    var result = view.subviews.flatMap(findTextLabels)
    if let label = view as? WhiskerTextLabel { result.insert(label, at: 0) }
    return result
}

private func findNodeViews(_ view: UIView) -> [WhiskerNodeView] {
    var result = view.subviews.flatMap(findNodeViews)
    if let node = view as? WhiskerNodeView { result.insert(node, at: 0) }
    return result
}

private func containsProjectiveTransform(_ view: UIView) -> Bool {
    let transform = layerTransform(of: view)
    if abs(transform.m14) > 0.000_001 || abs(transform.m24) > 0.000_001 {
        return true
    }
    return view.subviews.contains(where: containsProjectiveTransform)
}

private func luminance(_ color: [UInt8]) -> UInt32 {
    (UInt32(color[0]) * 299 + UInt32(color[1]) * 587 + UInt32(color[2]) * 114) / 1000
}
