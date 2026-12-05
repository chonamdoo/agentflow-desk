import Foundation
import Security

public enum HelperSigning: String, Codable, Sendable, Equatable {
    case adhoc
    case developerId = "developer_id"
    case unknown
}

public struct CodeSigningSnapshot: Sendable, Equatable {
    public let flags: UInt32?
    public let teamIdentifier: String?

    public init(flags: UInt32?, teamIdentifier: String?) {
        self.flags = flags
        self.teamIdentifier = teamIdentifier
    }
}

public enum CodeSigningInspector {
    public static func classify(_ snapshot: CodeSigningSnapshot?) -> HelperSigning {
        guard let snapshot else {
            return .unknown
        }
        if let flags = snapshot.flags, flags & SecCodeSignatureFlags.adhoc.rawValue != 0 {
            return .adhoc
        }
        if let teamIdentifier = snapshot.teamIdentifier, !teamIdentifier.isEmpty {
            return .developerId
        }
        return .unknown
    }

    public static func currentProcessSigning() -> HelperSigning {
        classify(currentProcessSnapshot())
    }

    public static func currentProcessSnapshot() -> CodeSigningSnapshot? {
        var selfCode: SecCode?
        guard SecCodeCopySelf([], &selfCode) == errSecSuccess, let resolvedSelfCode = selfCode else {
            return nil
        }
        var staticCode: SecStaticCode?
        guard SecCodeCopyStaticCode(resolvedSelfCode, [], &staticCode) == errSecSuccess,
              let resolvedStaticCode = staticCode else {
            return nil
        }
        var infoRef: CFDictionary?
        let flags = SecCSFlags(rawValue: kSecCSSigningInformation)
        guard SecCodeCopySigningInformation(resolvedStaticCode, flags, &infoRef) == errSecSuccess,
              let info = infoRef as? [String: Any] else {
            return nil
        }
        return CodeSigningSnapshot(
            flags: (info[kSecCodeInfoFlags as String] as? NSNumber)?.uint32Value,
            teamIdentifier: info[kSecCodeInfoTeamIdentifier as String] as? String
        )
    }
}
