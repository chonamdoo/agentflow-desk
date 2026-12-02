import Darwin
import Foundation
import Security

public enum PeerAuth {
    public static func loadToken(fromPath path: String) throws -> String {
        let raw: String
        do {
            raw = try String(contentsOfFile: path, encoding: .utf8)
        } catch {
            throw HelperError(
                code: .internalError,
                message: "failed to read token file: \(error.localizedDescription)"
            )
        }
        let token = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !token.isEmpty else {
            throw HelperError(code: .invalidParams, message: "token file is empty")
        }
        return token
    }

    public static func constantTimeEquals(_ lhs: String, _ rhs: String) -> Bool {
        let lhsBytes = Array(lhs.utf8)
        let rhsBytes = Array(rhs.utf8)
        guard !lhsBytes.isEmpty else {
            return false
        }
        var diff: UInt8 = lhsBytes.count == rhsBytes.count ? 0 : 1
        let maxCount = max(lhsBytes.count, rhsBytes.count)
        for index in 0..<maxCount {
            let leftByte: UInt8 = index < lhsBytes.count ? lhsBytes[index] : 0
            let rightByte: UInt8 = index < rhsBytes.count ? rhsBytes[index] : 0
            diff |= (leftByte ^ rightByte)
        }
        return diff == 0
    }

    public static func verifyPeer(socketFD: Int32, allowUnsignedPeer: Bool) -> Bool {
        guard verifyPeerUID(socketFD: socketFD) else {
            return false
        }
        if allowUnsignedPeer {
            return true
        }
        return verifyPeerCodeSignature(socketFD: socketFD)
    }

    public static func verifyPeerUID(socketFD: Int32) -> Bool {
        var peerUID: uid_t = 0
        var peerGID: gid_t = 0
        guard getpeereid(socketFD, &peerUID, &peerGID) == 0 else {
            return false
        }
        return peerUID == getuid()
    }

    public static func teamRequirementString(for teamIdentifier: String) -> String? {
        guard !teamIdentifier.isEmpty else {
            return nil
        }
        for scalar in teamIdentifier.unicodeScalars {
            let isUpper = scalar.value >= 0x41 && scalar.value <= 0x5A
            let isLower = scalar.value >= 0x61 && scalar.value <= 0x7A
            let isDigit = scalar.value >= 0x30 && scalar.value <= 0x39
            guard isUpper || isLower || isDigit else {
                return nil
            }
        }
        return "anchor apple generic and certificate leaf[subject.OU] = \"\(teamIdentifier)\""
    }

    private static func verifyPeerCodeSignature(socketFD: Int32) -> Bool {
        var selfCode: SecCode?
        guard SecCodeCopySelf([], &selfCode) == errSecSuccess,
              let resolvedSelfCode = selfCode,
              let selfTeamId = extractTeamIdentifier(from: resolvedSelfCode),
              let requirementString = teamRequirementString(for: selfTeamId) else {
            return false
        }

        var requirement: SecRequirement?
        guard SecRequirementCreateWithString(
            requirementString as CFString,
            [],
            &requirement
        ) == errSecSuccess,
        let resolvedRequirement = requirement else {
            return false
        }

        var auditToken = audit_token_t()
        var tokenLength = socklen_t(MemoryLayout<audit_token_t>.size)
        let status = withUnsafeMutablePointer(to: &auditToken) { pointer in
            getsockopt(socketFD, SOL_LOCAL, LOCAL_PEERTOKEN, pointer, &tokenLength)
        }
        guard status == 0, Int(tokenLength) == MemoryLayout<audit_token_t>.size else {
            return false
        }

        let auditData = withUnsafeBytes(of: &auditToken) { Data($0) }
        let attributes: [CFString: Any] = [
            kSecGuestAttributeAudit: auditData
        ]
        var peerCode: SecCode?
        guard SecCodeCopyGuestWithAttributes(nil, attributes as CFDictionary, [], &peerCode) == errSecSuccess,
              let resolvedPeerCode = peerCode else {
            return false
        }
        guard SecCodeCheckValidity(resolvedPeerCode, [], resolvedRequirement) == errSecSuccess else {
            return false
        }

        guard let peerTeamId = extractTeamIdentifier(from: resolvedPeerCode) else {
            return false
        }
        return constantTimeEquals(peerTeamId, selfTeamId)
    }

    private static func extractTeamIdentifier(from code: SecCode) -> String? {
        var staticCode: SecStaticCode?
        guard SecCodeCopyStaticCode(code, [], &staticCode) == errSecSuccess,
              let resolvedStaticCode = staticCode else {
            return nil
        }
        var infoRef: CFDictionary?
        let flags = SecCSFlags(rawValue: kSecCSSigningInformation)
        guard SecCodeCopySigningInformation(resolvedStaticCode, flags, &infoRef) == errSecSuccess,
              let info = infoRef as? [String: Any] else {
            return nil
        }
        guard let teamId = info[kSecCodeInfoTeamIdentifier as String] as? String,
              !teamId.isEmpty else {
            return nil
        }
        return teamId
    }
}
