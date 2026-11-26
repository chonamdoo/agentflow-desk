import Foundation

/// Host-check helpers for the pairing flow.
public enum PairingVerification {
    /// First six letters and digits of the exchange code the desktop shows, as `7K2 — 9QD`.
    /// A URI that carries no exchange code has nothing to compare, so this returns nil.
    public static func comparison(code: String?) -> String? {
        guard let code else { return nil }
        let compact = code.filter { $0.isLetter || $0.isNumber }.uppercased()
        guard compact.count >= 6 else { return nil }
        return String(compact.prefix(3)) + " — " + String(compact.dropFirst(3).prefix(3))
    }

    public static func comparison(for payload: PairingPayload) -> String? {
        comparison(code: payload.pairingCode)
    }

    /// Tailnet name of a MagicDNS host (`m5-studio.tail8f2.ts.net` → `tail8f2`).
    public static func tailnetName(host: String) -> String? {
        let parts = host.lowercased().split(separator: ".")
        guard parts.count >= 3, parts.suffix(2) == ["ts", "net"] else { return nil }
        return String(parts[parts.count - 3])
    }

    /// Redacted pairing URI summary that exposes only the sanitized host endpoint and never credentials.
    public static func redactedSummaryURI(for payload: PairingPayload) -> String {
        let safeHost = sanitizedEndpointString(from: payload.primaryURL)
        return "agentflow-pair://v1?host=\(safeHost)"
    }

    /// Real hardware with a Secure Enclave requires biometric registration; simulator / non-SE environments allow local fallback completion.
    public static func canCompletePairing(
        biometricRegistered: Bool,
        hardwareSecureEnclaveAvailable: Bool
    ) -> Bool {
        hardwareSecureEnclaveAvailable ? biometricRegistered : true
    }

    private static func sanitizedEndpointString(from url: URL) -> String {
        guard var components = URLComponents(url: url, resolvingAgainstBaseURL: false) else {
            return url.host ?? ""
        }
        components.user = nil
        components.password = nil
        components.query = nil
        components.fragment = nil
        if components.path == "/" {
            components.path = ""
        }
        return components.string ?? (url.host ?? "")
    }
}

public extension MobileScope {
    /// Wire-aligned scope label shown in diagnostics (`mobile:standard` or `mobile:readonly`).
    var designLabel: String {
        rawValue
    }
}

public extension AfExitCode {
    var summaryKo: String {
        switch self {
        case .completed: return "요청한 작업을 완료했습니다. 이미 해당 상태일 때도 정상 종료됩니다."
        case .error: return "오류: 입출력 또는 데이터 손상이 발생했습니다."
        case .refused: return "거부: 요청한 작업은 실행되지 않았습니다."
        case .busy: return "바쁨: 다른 작업이 진행 중이라 잠시 후 다시 시도해 주세요."
        case .cleanupPending: return "접수했습니다. 남은 정리와 기록을 이어서 처리합니다."
        case .remoteUnreachable: return "접수 여부 미확인: 원격 호스트와 연결이 끊어져 접수 결과를 확인하지 못했습니다."
        case .configError: return "설정 오류: 프로젝트 설정이나 호스트 버전을 확인해 주세요."
        }
    }
}
