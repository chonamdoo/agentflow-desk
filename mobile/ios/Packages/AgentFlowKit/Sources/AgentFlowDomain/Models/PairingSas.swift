import CryptoKit
import Foundation

/// Six-character comparison code both the desktop and the phone derive from the same pairing grant.
public enum PairingSas {
    static let preimagePrefix = "af-pair-sas-v1"

    /// `ABC — DEF` from the first three bytes of SHA-256 over
    /// `af-pair-sas-v1|code|normalized host|env|normalized scope`; nil when there is no exchange code.
    public static func verificationCode(
        code: String?,
        host: String,
        environmentId: String?,
        scope: String
    ) -> String? {
        guard let trimmedCode = code?.trimmingCharacters(in: .whitespacesAndNewlines), !trimmedCode.isEmpty else {
            return nil
        }
        let preimage = [
            preimagePrefix,
            trimmedCode,
            normalizedHost(host),
            (environmentId ?? "").trimmingCharacters(in: .whitespacesAndNewlines),
            normalizedScope(scope)
        ].joined(separator: "|")
        let hex = SHA256.hash(data: Data(preimage.utf8))
            .prefix(3)
            .map { String(format: "%02X", $0) }
            .joined()
        return "\(hex.prefix(3)) \u{2014} \(hex.suffix(3))"
    }

    /// The code for what the QR carried, which is exactly what the desktop hashed.
    public static func verificationCode(for payload: PairingPayload) -> String? {
        guard let environmentId = payload.environmentId?.trimmingCharacters(in: .whitespacesAndNewlines),
              !environmentId.isEmpty else {
            return nil
        }
        return verificationCode(
            code: payload.pairingCode,
            host: payload.primaryURL.absoluteString,
            environmentId: environmentId,
            scope: payload.scope.rawValue
        )
    }

    /// Lowercase `scheme://host[:port]` with no path, no trailing slash and no default port.
    public static func normalizedHost(_ raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let components = URLComponents(string: trimmed),
              let scheme = components.scheme?.lowercased(),
              let host = components.host,
              !host.isEmpty else {
            return String(trimmed.lowercased().reversed().drop(while: { $0 == "/" }).reversed())
        }
        let bareHost = host.lowercased().trimmingCharacters(in: CharacterSet(charactersIn: "[]"))
        let formattedHost = bareHost.contains(":") ? "[\(bareHost)]" : bareHost
        guard let port = components.port,
              !(scheme == "https" && port == 443),
              !(scheme == "http" && port == 80) else {
            return "\(scheme)://\(formattedHost)"
        }
        return "\(scheme)://\(formattedHost):\(port)"
    }

    public static func normalizedScope(_ raw: String) -> String {
        raw == MobileScope.readonly.rawValue ? MobileScope.readonly.rawValue : MobileScope.standard.rawValue
    }
}
