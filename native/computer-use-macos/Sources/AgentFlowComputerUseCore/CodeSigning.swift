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
    public let matchesDeveloperIdRequirement: Bool

    public init(flags: UInt32?, teamIdentifier: String?, matchesDeveloperIdRequirement: Bool) {
        self.flags = flags
        self.teamIdentifier = teamIdentifier
        self.matchesDeveloperIdRequirement = matchesDeveloperIdRequirement
    }
}

public enum CodeSigningInspector {
    public static let developerIdRequirement =
        "anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists"

    public static func classify(_ snapshot: CodeSigningSnapshot?) -> HelperSigning {
        guard let snapshot else {
            return .unknown
        }
        if let flags = snapshot.flags, flags & SecCodeSignatureFlags.adhoc.rawValue != 0 {
            return .adhoc
        }
        guard let teamIdentifier = snapshot.teamIdentifier,
              !teamIdentifier.isEmpty,
              snapshot.matchesDeveloperIdRequirement else {
            return .unknown
        }
        return .developerId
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
        return snapshot(of: resolvedStaticCode)
    }

    public static func snapshot(atPath path: String) -> CodeSigningSnapshot? {
        var staticCode: SecStaticCode?
        guard SecStaticCodeCreateWithPath(URL(fileURLWithPath: path) as CFURL, [], &staticCode) == errSecSuccess,
              let resolvedStaticCode = staticCode else {
            return nil
        }
        return snapshot(of: resolvedStaticCode)
    }

    private static func snapshot(of staticCode: SecStaticCode) -> CodeSigningSnapshot? {
        var infoRef: CFDictionary?
        let flags = SecCSFlags(rawValue: kSecCSSigningInformation)
        guard SecCodeCopySigningInformation(staticCode, flags, &infoRef) == errSecSuccess,
              let info = infoRef as? [String: Any] else {
            return nil
        }
        return CodeSigningSnapshot(
            flags: (info[kSecCodeInfoFlags as String] as? NSNumber)?.uint32Value,
            teamIdentifier: info[kSecCodeInfoTeamIdentifier as String] as? String,
            matchesDeveloperIdRequirement: satisfiesDeveloperIdRequirement(staticCode)
        )
    }

    private static func satisfiesDeveloperIdRequirement(_ staticCode: SecStaticCode) -> Bool {
        var requirement: SecRequirement?
        guard SecRequirementCreateWithString(developerIdRequirement as CFString, [], &requirement) == errSecSuccess,
              let resolvedRequirement = requirement else {
            return false
        }
        return SecStaticCodeCheckValidity(staticCode, [], resolvedRequirement) == errSecSuccess
    }
}
