import Foundation
import Security

public enum KeychainLoadResult: Sendable, Equatable {
    case found(String)
    case notFound
    case lockedOrUnavailable(OSStatus)
}

public protocol SecureTokenStore: Sendable {
    func saveToken(_ token: String, forKey key: String) throws
    func loadToken(forKey key: String) -> String?
    func loadTokenResult(forKey key: String) -> KeychainLoadResult
    func deleteToken(forKey key: String)
}

public extension SecureTokenStore {
    func loadTokenResult(forKey key: String) -> KeychainLoadResult {
        if let token = loadToken(forKey: key) {
            return .found(token)
        }
        return .notFound
    }
}

public enum KeychainStoreError: Error, Sendable, Equatable {
    case unhandledStatus(OSStatus)
}

public final class KeychainTokenStore: SecureTokenStore, Sendable {
    private let service: String

    public init(service: String = "app.agentflow.ios.tokens") {
        self.service = service
    }

    public func saveToken(_ token: String, forKey key: String) throws {
        let data = Data(token.utf8)
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: key
        ]
        let attributesToUpdate: [String: Any] = [
            kSecValueData as String: data,
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        ]
        let updateStatus = SecItemUpdate(query as CFDictionary, attributesToUpdate as CFDictionary)
        if updateStatus == errSecSuccess {
            return
        }
        if updateStatus != errSecItemNotFound {
            throw KeychainStoreError.unhandledStatus(updateStatus)
        }

        var insert = query
        insert[kSecValueData as String] = data
        insert[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        let addStatus = SecItemAdd(insert as CFDictionary, nil)
        guard addStatus == errSecSuccess else {
            throw KeychainStoreError.unhandledStatus(addStatus)
        }
    }

    public func loadTokenResult(forKey key: String) -> KeychainLoadResult {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: key,
            kSecReturnData as String: true,
            kSecMatchLimit as String: kSecMatchLimitOne
        ]
        var item: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &item)
        if status == errSecItemNotFound {
            return .notFound
        }
        guard status == errSecSuccess else {
            return .lockedOrUnavailable(status)
        }
        guard let data = item as? Data, let value = String(data: data, encoding: .utf8) else {
            return .lockedOrUnavailable(errSecDecode)
        }
        return .found(value)
    }

    public func loadToken(forKey key: String) -> String? {
        switch loadTokenResult(forKey: key) {
        case .found(let token):
            return token
        case .notFound, .lockedOrUnavailable:
            return nil
        }
    }

    public func deleteToken(forKey key: String) {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: key
        ]
        SecItemDelete(query as CFDictionary)
    }
}

public final class InMemoryTokenStore: SecureTokenStore, @unchecked Sendable {
    private let lock = NSLock()
    private var storage: [String: String] = [:]
    public var simulatedReadError: OSStatus?
    public var simulatedWriteError: OSStatus?

    public init() {}

    public func saveToken(_ token: String, forKey key: String) throws {
        lock.lock()
        defer { lock.unlock() }
        if let err = simulatedWriteError {
            throw KeychainStoreError.unhandledStatus(err)
        }
        storage[key] = token
    }

    public func loadTokenResult(forKey key: String) -> KeychainLoadResult {
        lock.lock()
        defer { lock.unlock() }
        if let err = simulatedReadError {
            return .lockedOrUnavailable(err)
        }
        if let value = storage[key] {
            return .found(value)
        }
        return .notFound
    }

    public func loadToken(forKey key: String) -> String? {
        switch loadTokenResult(forKey: key) {
        case .found(let token):
            return token
        case .notFound, .lockedOrUnavailable:
            return nil
        }
    }

    public func deleteToken(forKey key: String) {
        lock.lock()
        defer { lock.unlock() }
        storage.removeValue(forKey: key)
    }
}
