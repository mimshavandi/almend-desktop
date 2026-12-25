import Foundation
import Security

/// This phone's keys in the iOS Keychain, for the Rust core (`KeyStore` in dn-mobile).
/// Items stay on this device: `WhenUnlockedThisDeviceOnly`, never synced to iCloud or
/// restored from a backup to another phone.
final class Keychain: KeyStore, @unchecked Sendable {
    private let service = "ai.almend.phone"
    /// What the earlier build called this phone's keychain service: read once, then moved.
    private let oldService = "io.demios.phone"

    private func query(_ name: String, service: String? = nil) -> [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service ?? self.service,
            kSecAttrAccount as String: name,
            kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
        ]
    }

    private func failure(_ status: OSStatus) -> MobileError {
        let text = SecCopyErrorMessageString(status, nil) as String? ?? "error \(status)"
        return .Keychain(reason: text)
    }

    private func read(_ name: String, service: String) throws -> String? {
        var q = query(name, service: service)
        q[kSecReturnData as String] = true
        q[kSecMatchLimit as String] = kSecMatchLimitOne
        var item: CFTypeRef?
        let status = SecItemCopyMatching(q as CFDictionary, &item)
        switch status {
        case errSecSuccess:
            guard let data = item as? Data, let text = String(data: data, encoding: .utf8) else {
                throw MobileError.Keychain(reason: "an item isn't readable text")
            }
            return text
        case errSecItemNotFound:
            return nil
        default:
            throw failure(status)
        }
    }

    /// An item under the current service; one only under the earlier service is moved to the
    /// current one first (written, read back, then removed from the old), and any failure of
    /// that is thrown, never skipped.
    func get(name: String) throws -> String? {
        if let found = try read(name, service: service) { return found }
        guard let old = try read(name, service: oldService) else { return nil }
        try writeNew(name: name, value: old)
        guard try read(name, service: service) == old else {
            throw MobileError.Keychain(reason: "an item moved from the earlier version isn't readable")
        }
        try removeOld(name)
        return old
    }

    /// The earlier service's copy of an item, so a deleted or replaced key can't come back.
    @discardableResult
    private func removeOld(_ name: String) throws -> Bool {
        let status = SecItemDelete(query(name, service: oldService) as CFDictionary)
        switch status {
        case errSecSuccess: return true
        case errSecItemNotFound: return false
        default: throw failure(status)
        }
    }

    func set(name: String, value: String) throws {
        try writeNew(name: name, value: value)
        try removeOld(name)
    }

    private func writeNew(name: String, value: String) throws {
        let data = Data(value.utf8)
        let update = [kSecValueData as String: data]
        let status = SecItemUpdate(query(name) as CFDictionary, update as CFDictionary)
        if status == errSecItemNotFound {
            var add = query(name)
            add[kSecValueData as String] = data
            add[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
            let added = SecItemAdd(add as CFDictionary, nil)
            if added != errSecSuccess { throw failure(added) }
        } else if status != errSecSuccess {
            throw failure(status)
        }
    }

    func delete(name: String) throws -> Bool {
        let hadOld = try removeOld(name)
        let status = SecItemDelete(query(name) as CFDictionary)
        switch status {
        case errSecSuccess: return true
        case errSecItemNotFound: return hadOld
        default: throw failure(status)
        }
    }
}
