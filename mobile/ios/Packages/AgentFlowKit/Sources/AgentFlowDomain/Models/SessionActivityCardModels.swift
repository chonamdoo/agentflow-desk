import Foundation

public enum SecretRedactionMask {
    public static let token = "[REDACTED]"
    public static let noticeKo = "비밀 값이 있을 수 있어 출력을 가렸어요."

    private static let serverMarkerRegex = try? NSRegularExpression(
        pattern: #"\[REDACTED sha256:[0-9a-fA-F]{12}\]"#
    )

    public static func containsMarker(_ raw: String) -> Bool {
        if raw.localizedCaseInsensitiveContains(token) || raw.localizedCaseInsensitiveContains("<redacted>") {
            return true
        }
        guard let serverMarkerRegex else { return false }
        let range = NSRange(raw.startIndex..<raw.endIndex, in: raw)
        return serverMarkerRegex.firstMatch(in: raw, options: [], range: range) != nil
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
        self.id = id
        self.turnId = turnId
        self.position = position
        self.kind = kind
        self.title = title
        self.detail = detail
        self.status = status
        self.exitCode = exitCode
        self.hasRedaction = hasRedaction
            || SecretRedactionMask.containsMarker(title)
            || (detail.map(SecretRedactionMask.containsMarker) ?? false)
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
