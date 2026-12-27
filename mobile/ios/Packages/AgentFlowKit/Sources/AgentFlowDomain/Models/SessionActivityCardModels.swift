import Foundation

public enum SecretRedactionMask {
    public static let token = "[REDACTED]"

    private static let patterns: [NSRegularExpression] = {
        let specs = [
            #"(?i)bearer\s+[A-Za-z0-9._\-+=/]{8,}"#,
            #"\bsk-[A-Za-z0-9_\-]{12,}"#,
            #"\bgh[pousr]_[A-Za-z0-9]{12,}"#,
            #"\bgithub_pat_[A-Za-z0-9_]{16,}"#,
            #"\bAKIA[0-9A-Z]{16}\b"#,
            #"\bAIza[0-9A-Za-z_\-]{20,}"#,
            #"(?i)\b(api[_-]?key|access[_-]?token|refresh[_-]?token|auth[_-]?token|client[_-]?secret|password|secret)\s*([=:])\s*['"]?([^\s'",;}]{6,})['"]?"#,
            #"<redacted>"#
        ]
        return specs.compactMap { try? NSRegularExpression(pattern: $0) }
    }()

    public static func mask(_ raw: String) -> (text: String, containsRedaction: Bool) {
        var result = raw
        for (index, regex) in patterns.enumerated() {
            let nsRange = NSRange(result.startIndex..<result.endIndex, in: result)
            if index == 0 {
                result = regex.stringByReplacingMatches(in: result, options: [], range: nsRange, withTemplate: "Bearer \(token)")
            } else if index == 6 {
                result = regex.stringByReplacingMatches(in: result, options: [], range: nsRange, withTemplate: "$1$2\(token)")
            } else {
                result = regex.stringByReplacingMatches(in: result, options: [], range: nsRange, withTemplate: token)
            }
        }
        let hasMarker = result.localizedCaseInsensitiveContains(token)
        return (result, hasMarker)
    }

    public static func containsMarker(_ raw: String) -> Bool {
        raw.localizedCaseInsensitiveContains(token) || raw.localizedCaseInsensitiveContains("<redacted>")
    }
}

public enum SessionActivityCardKind: String, Codable, Sendable, Equatable, Hashable {
    case command
    case fileChange = "file_change"
    case toolCall = "tool_call"

    public var labelKo: String {
        switch self {
        case .command: return "명령"
        case .fileChange: return "파일 변경"
        case .toolCall: return "도구 호출"
        }
    }

    public var systemImage: String {
        switch self {
        case .command: return "terminal"
        case .fileChange: return "doc.badge.gearshape"
        case .toolCall: return "wrench.and.screwdriver"
        }
    }
}

public struct SessionActivityCard: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let id: String
    public let turnId: String?
    public let position: Int?
    public let kind: SessionActivityCardKind
    public let title: String
    public let detail: String?
    public let status: String?
    public let exitCode: Int?
    public let hasRedaction: Bool

    public init(
        id: String,
        turnId: String? = nil,
        position: Int? = nil,
        kind: SessionActivityCardKind,
        title: String,
        detail: String? = nil,
        status: String? = nil,
        exitCode: Int? = nil,
        hasRedaction: Bool = false
    ) {
        let maskedTitle = SecretRedactionMask.mask(title)
        let maskedDetail = detail.map { SecretRedactionMask.mask($0) }
        self.id = id
        self.turnId = turnId
        self.position = position
        self.kind = kind
        self.title = maskedTitle.text
        self.detail = maskedDetail?.text
        self.status = status
        self.exitCode = exitCode
        self.hasRedaction = hasRedaction || maskedTitle.containsRedaction || (maskedDetail?.containsRedaction ?? false)
    }

    public var statusLabelKo: String? {
        if let exitCode, exitCode != 0 {
            return "실패 (\(exitCode))"
        }
        guard let normalized = status?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !normalized.isEmpty else {
            return exitCode == 0 ? "완료" : nil
        }
        switch normalized {
        case "completed", "done", "succeeded", "ok", "success": return "완료"
        case "running", "in_progress", "pending", "starting": return "실행 중"
        case "failed", "error": return "실패"
        case "cancelled", "canceled": return "취소됨"
        case "declined", "rejected": return "거절됨"
        default: return status
        }
    }
}
