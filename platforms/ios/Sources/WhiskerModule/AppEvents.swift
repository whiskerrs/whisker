#if canImport(UIKit)
import MachO
import ObjectiveC
import UIKit
import UserNotifications

/// Events that reach only one place in the app. A class writes the methods it needs.
///
/// - The class of a `#[whisker::module]` or `#[whisker::view]` receives them while Rust keeps the
///   object.
/// - Of every other class, Whisker creates one object with `init()` at startup, before Rust, and
///   keeps it. Other code of the module reaches it as `shared`. Such a class cannot be renamed
///   with `@objc(Name)`, because Whisker finds it by the name of its Swift module.
@objc public protocol AppEvents: NSObjectProtocol {
    /// Every class that writes this answers for each notification, with `[]` for one that is not
    /// its own. The notification is presented in all the ways they ask for.
    @objc optional func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        willPresent notification: UNNotification,
        withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void
    )

    /// Every class that writes this completes for each notification, also for one that is not its
    /// own.
    @objc optional func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        didReceive response: UNNotificationResponse,
        withCompletionHandler completionHandler: @escaping () -> Void
    )

    /// Every class that writes this completes for each remote notification, with `.noData` for one
    /// that is not its own.
    @objc optional func application(
        _ application: UIApplication,
        didReceiveRemoteNotification userInfo: [AnyHashable: Any],
        fetchCompletionHandler completionHandler: @escaping (UIBackgroundFetchResult) -> Void
    )

    /// Only one class in the app may answer this.
    @objc optional func prefersStatusBarHidden(_ controller: UIViewController) -> Bool

    /// Only one class in the app may answer this.
    @objc optional func preferredStatusBarStyle(_ controller: UIViewController) -> UIStatusBarStyle
}

extension AppEvents {
    /// The object that Whisker created at startup. The class of a `#[whisker::module]` or
    /// `#[whisker::view]` has none.
    public static var shared: Self { AppEventReceivers.shared(self) as! Self }
}

/// Used by generated code and by the runtime. Not an API for module authors.
public enum AppEventReceivers {
    // `shared` can be read on any thread and inside the `init` of another class.
    private static let lock = NSRecursiveLock()
    private static var created: [ObjectIdentifier: NSObject] = [:]
    /// What Whisker created at startup, then the objects of Rust from the oldest to the newest.
    private(set) static var all: [any AppEvents] = []
    private static var classesOfRust: Set<ObjectIdentifier> = []

    fileprivate static func shared(_ type: any AppEvents.Type) -> NSObject {
        lock.lock()
        defer { lock.unlock() }
        if let found = created[ObjectIdentifier(type)] { return found }
        if type is ModuleInstance.Type { fatalError("Rust creates the objects of \(type)") }
        let object = (type as! NSObject.Type).init()
        created[ObjectIdentifier(type)] = object
        return object
    }

    /// Creates the objects of the Swift modules `modules`, which are linked into the app that also
    /// contains `anchor`.
    public static func start(_ modules: [String], beside anchor: AnyClass) {
        start(classes(of: modules, beside: anchor))
    }

    static func start(_ types: [any AppEvents.Type]) {
        if let conflict = conflict(between: types) { fatalError(conflict) }
        for type in types {
            if type is ModuleInstance.Type {
                classesOfRust.insert(ObjectIdentifier(type))
            } else {
                all.append(shared(type) as! any AppEvents)
            }
        }
    }

    static func add(_ object: ModuleInstance) {
        if classesOfRust.isEmpty || !classesOfRust.contains(ObjectIdentifier(type(of: object))) {
            return
        }
        all.append(object as! any AppEvents)
    }

    static func remove(_ object: ModuleInstance) {
        if classesOfRust.isEmpty { return }
        all.removeAll { $0 === object }
    }

    /// The classes that adopt `AppEvents`, by name.
    static func classes(of modules: [String], beside anchor: AnyClass) -> [any AppEvents.Type] {
        // A nested, generic or private class keeps its mangled name, such as `_TtCC6Module5Outer5Inner`.
        let plain = modules.map { "\($0)." }
        let mangled = modules.map { "\($0.utf8.count)\($0)" }
        var found: [String: any AppEvents.Type] = [:]
        for listed in classes(beside: anchor) {
            // Any other use of a class prepares it, which takes longer than reading its name.
            let name = class_getName(listed)
            let isOfModule =
                strncmp(name, "_Tt", 3) == 0
                ? mangled.contains { strstr(name, $0) != nil }
                : plain.contains { strncmp(name, $0, $0.utf8.count) == 0 }
            if isOfModule, let type = objc_lookUpClass(name) as? any AppEvents.Type {
                found[String(cString: name)] = type
            }
        }
        return found.sorted { $0.key < $1.key }.map(\.value)
    }

    /// Every class in the images of the app or test bundle that contains `anchor`.
    ///
    /// `objc_copyClassNamesForImage` compares the path of every loaded image, which took 60 ms in
    /// the Simulator.
    private static func classes(beside anchor: AnyClass) -> [AnyClass] {
        guard let path = class_getImageName(anchor).map({ String(cString: $0) }) else { return [] }
        // Frameworks and the debug dylib of an app are images of their own in the same folder.
        let end = path.range(of: ".app/", options: .backwards) ?? path.range(of: "/", options: .backwards)
        let folder = String(path[..<(end?.upperBound ?? path.startIndex)])
        var found: [AnyClass] = []
        for index in 0..<_dyld_image_count() {
            guard let name = _dyld_get_image_name(index), strncmp(name, folder, folder.utf8.count) == 0,
                let header = _dyld_get_image_header(index)
            else { continue }
            for segment in ["__DATA_CONST", "__DATA", "__DATA_DIRTY"] {
                var size: UInt = 0
                let section = header.withMemoryRebound(to: mach_header_64.self, capacity: 1) {
                    getsectiondata($0, segment, "__objc_classlist", &size)
                }
                guard let section else { continue }
                let count = Int(size) / MemoryLayout<AnyClass?>.stride
                section.withMemoryRebound(to: AnyClass?.self, capacity: count) {
                    found += UnsafeBufferPointer(start: $0, count: count).compactMap { $0 }
                }
            }
        }
        return found
    }

    /// Why `types` cannot be in one app.
    static func conflict(between types: [any AppEvents.Type]) -> String? {
        let questions = [
            #selector(AppEvents.prefersStatusBarHidden(_:)),
            #selector(AppEvents.preferredStatusBarStyle(_:)),
        ]
        for question in questions {
            let answering = types.filter { ($0 as! NSObject.Type).instancesRespond(to: question) }
            if answering.count > 1 {
                let names = answering.map { String(reflecting: $0) }.joined(separator: ", ")
                return "only one class in an app can answer \(question): \(names)"
            }
        }
        return nil
    }
}
#endif
