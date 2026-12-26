import Foundation
import WhiskerModule

final class LocalStore: LocalStoreSpec {
    init(context: ModuleContext) {}

    func save(_ key: String, _ value: String) {
        UserDefaults.standard.set(value, forKey: key)
    }

    func load(_ key: String) -> String? {
        UserDefaults.standard.string(forKey: key)
    }

    func remove(_ key: String) {
        UserDefaults.standard.removeObject(forKey: key)
    }

    func close() {}
}
