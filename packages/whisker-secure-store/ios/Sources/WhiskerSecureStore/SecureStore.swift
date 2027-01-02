import Foundation
import Security
import WhiskerModule

/// Keeps strings in the Keychain. They persist across launches.
final class SecureStore: SecureStoreSpec {
    /// Keeps our items apart from other generic passwords in the app's Keychain.
    private static let service = "WhiskerSecureStore"

    /// Readable once the device was unlocked after a boot, so background work can use it.
    /// Never leaves the device through iCloud Keychain or a backup.
    private static let accessible = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly

    init(context: ModuleContext) {}

    func save(_ key: String, _ value: String) throws {
        let data = Data(value.utf8)
        let item = query(key)
        let updated = SecItemUpdate(
            item as CFDictionary,
            [kSecValueData as String: data] as CFDictionary
        )
        guard updated == errSecItemNotFound else {
            return try check(updated, "save: SecItemUpdate")
        }
        let added = item.merging([
            kSecValueData as String: data,
            kSecAttrAccessible as String: Self.accessible,
        ]) { _, new in new }
        try check(SecItemAdd(added as CFDictionary, nil), "save: SecItemAdd")
    }

    func load(_ key: String) throws -> String? {
        let one = query(key).merging([
            kSecReturnData as String: true,
            kSecMatchLimit as String: kSecMatchLimitOne,
        ]) { _, new in new }
        var item: CFTypeRef?
        let status = SecItemCopyMatching(one as CFDictionary, &item)
        if status == errSecItemNotFound { return nil }
        try check(status, "load: SecItemCopyMatching")
        guard let data = item as? Data, let value = String(data: data, encoding: .utf8) else {
            throw ModuleError.host(message: "load: the stored value is not valid UTF-8")
        }
        return value
    }

    func remove(_ key: String) throws {
        let status = SecItemDelete(query(key) as CFDictionary)
        if status != errSecItemNotFound { try check(status, "remove: SecItemDelete") }
    }

    func close() {}

    private func query(_ key: String) -> [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: Self.service,
            kSecAttrAccount as String: key,
        ]
    }

    private func check(_ status: OSStatus, _ operation: String) throws {
        if status != errSecSuccess {
            throw ModuleError.host(message: "\(operation) failed (OSStatus \(status))")
        }
    }
}
