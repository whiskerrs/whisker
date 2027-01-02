#if canImport(UIKit)
import UIKit
import XCTest

@testable import WhiskerModule

final class StartedStore: NSObject, AppEvents {
    static var created = 0
    override init() {
        super.init()
        Self.created += 1
    }

    final class Nested: NSObject, AppEvents {}
}

private final class HiddenBar: ModuleObject, AppEvents {
    private let hidden: Bool
    init(_ hidden: Bool) { self.hidden = hidden }
    func prefersStatusBarHidden(_ controller: UIViewController) -> Bool { hidden }
}

private final class OtherBar: NSObject, AppEvents {
    func prefersStatusBarHidden(_ controller: UIViewController) -> Bool { false }
}

private final class Fetcher: ModuleObject, AppEvents {
    private let result: UIBackgroundFetchResult
    init(_ result: UIBackgroundFetchResult) { self.result = result }
    func application(
        _ application: UIApplication,
        didReceiveRemoteNotification userInfo: [AnyHashable: Any],
        fetchCompletionHandler completionHandler: @escaping (UIBackgroundFetchResult) -> Void
    ) {
        completionHandler(userInfo["id"] as? Int == 1 ? result : .noData)
    }
}

private final class NotAdopted: ModuleObject {
    @objc func prefersStatusBarHidden(_ controller: UIViewController) -> Bool { true }
}

final class AppEventsTests: XCTestCase {
    private let controller = UIViewController()

    func testClassesOfTheGivenModulesAreFound() {
        let module = String(reflecting: Self.self).components(separatedBy: ".")[0]
        let found = AppEventReceivers.classes(of: [module], beside: Self.self)
        XCTAssertEqual(
            Set(found.map { ObjectIdentifier($0) }),
            Set([StartedStore.self, StartedStore.Nested.self, HiddenBar.self, OtherBar.self, Fetcher.self].map {
                ObjectIdentifier($0 as AnyClass)
            }))
        XCTAssertEqual(AppEventReceivers.classes(of: [String(module.dropLast())], beside: Self.self).count, 0)
    }

    func testTwoClassesCannotAnswerOneQuestion() {
        XCTAssertNil(AppEventReceivers.conflict(between: [StartedStore.self, HiddenBar.self]))
        let conflict = AppEventReceivers.conflict(between: [HiddenBar.self, StartedStore.self, OtherBar.self])
        for part in ["prefersStatusBarHidden", "HiddenBar", "OtherBar"] {
            XCTAssertTrue(conflict!.contains(part), conflict!)
        }
        XCTAssertFalse(conflict!.contains("StartedStore"))
    }

    func testTheNewestObjectAnswersWhileRustKeepsIt() {
        AppEventReceivers.start([StartedStore.self, HiddenBar.self])
        XCTAssertEqual(StartedStore.created, 1)
        XCTAssertTrue(StartedStore.shared === AppEventReceivers.all[0])

        let app = WhiskerApp.shared
        XCTAssertNil(app.prefersStatusBarHidden(controller))
        AppEventReceivers.add(NotAdopted())
        let (first, second) = (HiddenBar(false), HiddenBar(true))
        AppEventReceivers.add(first)
        XCTAssertEqual(app.prefersStatusBarHidden(controller), false)
        AppEventReceivers.add(second)
        XCTAssertEqual(app.prefersStatusBarHidden(controller), true)
        XCTAssertNil(app.preferredStatusBarStyle(controller))
        AppEventReceivers.remove(second)
        XCTAssertEqual(app.prefersStatusBarHidden(controller), false)
        AppEventReceivers.remove(first)
        XCTAssertNil(app.prefersStatusBarHidden(controller))
    }

    func testARemoteNotificationReportsTheBestResult() {
        AppEventReceivers.start([Fetcher.self])
        var results: [UIBackgroundFetchResult] = []
        let receive = {
            WhiskerApp.shared.application(.shared, didReceiveRemoteNotification: ["id": $0]) {
                results.append($0)
            }
        }
        receive(1)
        let fetchers = [Fetcher(.noData), Fetcher(.failed), Fetcher(.newData)]
        for fetcher in fetchers {
            AppEventReceivers.add(fetcher)
            receive(1)
        }
        receive(2)
        fetchers.forEach(AppEventReceivers.remove)
        XCTAssertEqual(results, [.noData, .noData, .failed, .newData, .noData])
    }

    func testCompletesOnceAfterEveryReceiver() {
        var answers: [(Set<Int>) -> Void] = []
        var completed: [Set<Int>] = []
        let receivers: [(receiver: any AppEvents, ask: (@escaping (Set<Int>) -> Void) -> Void)] =
            (0..<2).map { _ in (OtherBar(), { answers.append($0) }) }
        let join = { (all: [Set<Int>]) -> Set<Int> in all.reduce(Set<Int>()) { $0.union($1) } }
        AppEventReceivers.everyone(receivers, join: join) { completed.append($0) }
        answers[1]([1])
        answers[1]([2])
        XCTAssertEqual(completed, [])
        let answered = expectation(description: "answered")
        DispatchQueue.global().async {
            answers[0]([3])
            DispatchQueue.main.async { answered.fulfill() }
        }
        wait(for: [answered], timeout: 5)
        XCTAssertEqual(completed, [[1, 3]])

        AppEventReceivers.everyone([], join: join) { completed.append($0) }
        XCTAssertEqual(completed, [[1, 3], []])
    }
}
#endif
