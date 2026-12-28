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

public enum KeychainStoreError: Error, LocalizedError, Sendable, Equatable {
    case unhandledStatus(OSStatus)

    public var errorDescription: String? {
        switch self {
        case .unhandledStatus(let status):
            return Self.userFacingMessageKo(for: status)
        }
    }

    public static func userFacingMessageKo(for status: OSStatus) -> String {
        if status == errSecInteractionNotAllowed {
            return "기기 잠금을 해제한 뒤 다시 시도해 주세요."
        }
        return "보안 저장소(Keychain)에 접근하지 못했습니다. 앱 서명 또는 기기 설정을 확인해 주세요."
    }
}

public struct KeychainOperations: Sendable {
    public let copyMatching: @Sendable ([String: Any]) -> (OSStatus, Data?)
    public let update: @Sendable ([String: Any], [String: Any]) -> OSStatus
    public let add: @Sendable ([String: Any]) -> OSStatus
    public let delete: @Sendable ([String: Any]) -> OSStatus

    public init(
        copyMatching: @escaping @Sendable ([String: Any]) -> (OSStatus, Data?),
        update: @escaping @Sendable ([String: Any], [String: Any]) -> OSStatus,
        add: @escaping @Sendable ([String: Any]) -> OSStatus,
        delete: @escaping @Sendable ([String: Any]) -> OSStatus
    ) {
        self.copyMatching = copyMatching
        self.update = update
        self.add = add
        self.delete = delete
    }

    public static let live = KeychainOperations(
        copyMatching: { query in
            var item: CFTypeRef?
            let status = SecItemCopyMatching(query as CFDictionary, &item)
            return (status, item as? Data)
        },
        update: { query, attrs in
            SecItemUpdate(query as CFDictionary, attrs as CFDictionary)
        },
        add: { attrs in
            SecItemAdd(attrs as CFDictionary, nil)
        },
        delete: { query in
            SecItemDelete(query as CFDictionary)
        }
    )
}

public final class KeychainTokenStore: SecureTokenStore, Sendable {
    private let service: String
    private let ops: KeychainOperations

    public init(
        service: String = "app.agentflow.ios.tokens",
        ops: KeychainOperations = .live
    ) {
        self.service = service
        self.ops = ops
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
        let updateStatus = ops.update(query, attributesToUpdate)
        if updateStatus == errSecSuccess {
            return
        }
        if updateStatus != errSecItemNotFound {
            throw KeychainStoreError.unhandledStatus(updateStatus)
        }

        var insert = query
        insert[kSecValueData as String] = data
        insert[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        let addStatus = ops.add(insert)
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
        let (status, data) = ops.copyMatching(query)
        if status == errSecItemNotFound {
            return .notFound
        }
        guard status == errSecSuccess else {
            return .lockedOrUnavailable(status)
        }
        guard let data, let value = String(data: data, encoding: .utf8) else {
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
        _ = ops.delete(query)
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
