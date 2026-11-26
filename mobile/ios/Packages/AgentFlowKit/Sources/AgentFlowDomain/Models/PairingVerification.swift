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
}

public extension MobileScope {
    /// Name shown on screen; the wire value stays `mobile:standard`.
    var designLabel: String {
        switch self {
        case .standard: return "mobile:rw"
        case .readonly: return "mobile:readonly"
        }
    }
}

public extension AfExitCode {
    var summaryKo: String {
        switch self {
        case .completed: return "요청한 일을 했습니다. 이미 그 상태일 때도 0입니다."
        case .error: return "오류: 입출력 또는 손상입니다."
        case .refused: return "거부: 요청한 일은 하지 않았습니다."
        case .busy: return "바쁨: 기한 안에 lock을 잡지 못했습니다."
        case .cleanupPending: return "접수했습니다. 정리나 원장 기록이 남았습니다."
        case .configError: return "설정 오류: scope.json 없음, 등급 미달, kit가 옛 버전입니다."
        }
    }
}
