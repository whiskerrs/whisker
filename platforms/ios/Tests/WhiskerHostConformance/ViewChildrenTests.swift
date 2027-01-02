#if canImport(UIKit)
import UIKit
#else
import AppKit
#endif
import XCTest
@testable import WhiskerModule
@testable import WhiskerRuntime

private final class Card: ModuleView, ModuleViewMethods {
    static var alive: [Card] = []
    static var closes = 0

    let view: WhiskerPlatformView = UIView()
    let inner: WhiskerPlatformView = UIView()

    init(_ context: ViewContext) {
        view.addSubview(inner)
        inner.addSubview(context.container)
        super.init()
        Self.alive.append(self)
    }

    func propsApplied() {}

    func close() {
        Self.alive.removeAll { $0 === self }
        Self.closes += 1
    }
}

final class ViewChildrenTests: XCTestCase {
    private let root = UIView(frame: CGRect(x: 0, y: 0, width: 200, height: 200))
    private var scene: HostScene!
    private var revision: UInt64 = 0
    private var found = WhiskerMobileModuleClass()

    override func setUp() {
        builtInElements
        Card.alive = []
        Card.closes = 0
        ModuleGlue.registerView("test:Card", check: 1, create: { Card($0) }, run: { _, _, _ in })
        ModuleGlue.connect({ resolve in
            Array("test:Card".utf8).withUnsafeBufferPointer {
                XCTAssertTrue(resolve($0.baseAddress, $0.count, &found))
            }
        }, finish: { _, _, _, _, _, _ in }, notify: { _, _, _, _ in },
        ask: { _, _, _, _, _ in nil }, askWithSurface: { _, _, _, _, _ in })
        XCTAssertTrue(WhiskerElementRegistry.bind([
            WhiskerElementRegistration(
                elementType: 1, name: WhiskerBuiltInElements.viewName,
                childPolicy: .elements, measurement: .none),
            WhiskerElementRegistration(
                elementType: 2, name: WhiskerBuiltInElements.moduleContainerName,
                childPolicy: .elements, measurement: .none),
        ]))
        scene = HostScene(
            root: root, resources: HostResourceStore(), logicalBounds: { [root] in root.bounds },
            emitElementEvent: { _, _, _ in }, updateScrollOffset: { _, _ in },
            removeScrollOffset: { _ in })
    }

    private func present(
        _ operations: [FrameOperation], snapshot: Bool = false, views: [UInt8] = []
    ) {
        revision += 1
        scene.present(
            operations, base: snapshot ? nil : revision - 1, target: revision, views: views)
        root.layoutIfNeeded()
    }

    private func create(_ node: UInt64, _ element: UInt32 = 1) -> FrameOperation {
        operation(tag: UInt32(WHISKER_OP_CREATE), node: node, member: element)
    }

    private func insert(_ child: UInt64, in parent: UInt64, at index: UInt32 = 0) -> FrameOperation {
        operation(tag: UInt32(WHISKER_OP_INSERT), parent: parent, child: child, index: index)
    }

    private func layout(_ node: UInt64, _ rect: CGRect) -> FrameOperation {
        let content = CGRect(x: 12, y: 12, width: rect.width - 24, height: rect.height - 24)
        return operation(
            tag: UInt32(WHISKER_OP_LAYOUT), node: node,
            payload: .layout(FrameLayout(border: rect, content: content)))
    }

    /// The border is `top` above and 2 on the other sides.
    private func paint(_ node: UInt64, top: Float) -> FrameOperation {
        var paint = FrameBoxPaint()
        paint.widths = [top, 2, 2, 2].map { HostLengthPercentage(length: $0) }
        paint.styles = four(1)
        paint.setRadius(10)
        return operation(tag: UInt32(WHISKER_OP_PAINT), node: node, payload: .paint(paint))
    }

    /// A screen with a `Card` (2) that contains two Views (3 and 4).
    private func presentCard() {
        var views: [UInt8] = []
        func append<T>(_ value: T) { withUnsafeBytes(of: value) { views.append(contentsOf: $0) } }
        append(UInt64(2))
        append(UInt32(0))
        append(UInt32(16))
        append(Int64(1) << 32 | 70)
        append(Int64(found.view))
        present([
            create(1), create(2, 2), create(3), create(4),
            insert(3, in: 2), insert(4, in: 2, at: 1), insert(2, in: 1),
            layout(2, CGRect(x: 10, y: 10, width: 100, height: 60)),
            layout(3, CGRect(x: 12, y: 15, width: 20, height: 10)), paint(2, top: 5),
        ], snapshot: true, views: views)
    }

    @MainActor func testChildrenGoInTheContainerAtTheirOwnCoordinates() throws {
        presentCard()
        let card = try XCTUnwrap(Card.alive.first)
        let container = try XCTUnwrap(card.inner.subviews.first)
        let node = try XCTUnwrap(card.view.superview)
        XCTAssertEqual(container.subviews.count, 2)
        XCTAssertEqual(card.view.frame, CGRect(x: 2, y: 5, width: 96, height: 53))
        let (first, second) = (container.subviews[0], container.subviews[1])

        // The author's view did not lay out `inner`.
        XCTAssertEqual(container.frame, card.inner.bounds)
        card.inner.frame = card.view.bounds
        XCTAssertEqual(container.frame, card.view.bounds)
        XCTAssertEqual(first.convert(CGPoint.zero, to: node), CGPoint(x: 12, y: 15))

        present([paint(2, top: 8)])
        XCTAssertEqual(card.view.frame.minY, 8)
        card.inner.frame = card.view.bounds
        XCTAssertEqual(first.convert(CGPoint.zero, to: node), CGPoint(x: 12, y: 15))

        present([operation(tag: UInt32(WHISKER_OP_Z_ORDER), node: 3, integer: 1)])
        XCTAssertEqual(container.subviews, [second, first])
        present([create(5), insert(5, in: 2, at: 2)])
        XCTAssertEqual(container.subviews.count, 3)
        XCTAssertTrue(container.subviews.last === first)
        present([
            operation(tag: UInt32(WHISKER_OP_REMOVE), parent: 2, child: 4),
            operation(tag: UInt32(WHISKER_OP_DELETE), node: 4),
        ])
        XCTAssertEqual(container.subviews.count, 2)
        XCTAssertNil(second.superview)
    }

    @MainActor func testOverflowClipsTheViewAndGivesBackItsOwnCorners() throws {
        presentCard()
        #if canImport(UIKit)
        let layer = try XCTUnwrap(Card.alive.first).view.layer
        #else
        let layer = try XCTUnwrap(Card.alive.first?.view.layer)
        #endif
        XCTAssertFalse(layer.masksToBounds)
        XCTAssertNil(layer.mask)
        layer.cornerRadius = 3
        // AppKit turns it on with the radius.
        let own = layer.masksToBounds
        present([paint(2, top: 2), operation(tag: UInt32(WHISKER_OP_CLIP), node: 2, flags: 3)])
        XCTAssertTrue(layer.masksToBounds)
        XCTAssertEqual(layer.cornerRadius, 8)
        present([operation(tag: UInt32(WHISKER_OP_CLIP), node: 2)])
        XCTAssertEqual(layer.masksToBounds, own)
        XCTAssertEqual(layer.cornerRadius, 3)
    }

    @MainActor func testASnapshotReplacesTheView() throws {
        presentCard()
        let old = try XCTUnwrap(Card.alive.first)
        presentCard()
        XCTAssertEqual(Card.closes, 1)
        XCTAssertEqual(Card.alive.count, 1)
        XCTAssertFalse(Card.alive.first === old)
        XCTAssertNil(old.view.superview)
        XCTAssertEqual(Card.alive.first?.inner.subviews.first?.subviews.count, 2)
    }
}
