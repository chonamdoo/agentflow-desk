import Foundation

public enum SecretRedactionMask {
    public static let token = "[REDACTED]"
    public static let noticeKo = "비밀 값이 있을 수 있어 출력을 가렸어요."

    private static let serverMarkerRegex = try? NSRegularExpression(
        pattern: #"\[REDACTED sha256:[0-9a-fA-F]{12}\]"#
    )

    private static let keyValueRegex = try? NSRegularExpression(
        pattern: #"(?i)(["']?(?:api[_-]?key|access[_-]?token|refresh[_-]?token|auth[_-]?token|client[_-]?secret|password|secret)["']?\s*[=:]\s*)("(?:[^"\\]|\\.)*"|"(?:[^"\\]|\\.)*$|'(?:[^'\\]|\\.)*'|'(?:[^'\\]|\\.)*$|\[REDACTED sha256:[0-9a-fA-F]{12}\]|\[REDACTED\]|[^\s'",;}]{6,})"#
    )

    private static let tokenPatterns: [(regex: NSRegularExpression, replacement: String)] = {
        let specs: [(String, String)] = [
            (#"(?i)bearer\s+[A-Za-z0-9._\-+=/]{8,}"#, "Bearer [REDACTED]"),
            (#"\bsk-[A-Za-z0-9_\-]{12,}"#, "[REDACTED]"),
            (#"\bgh[pousr]_[A-Za-z0-9]{12,}"#, "[REDACTED]"),
            (#"\bgithub_pat_[A-Za-z0-9_]{16,}"#, "[REDACTED]"),
            (#"\bAKIA[0-9A-Z]{16}\b"#, "[REDACTED]"),
            (#"\bAIza[0-9A-Za-z_\-]{20,}"#, "[REDACTED]"),
            (#"<redacted>"#, "[REDACTED]")
        ]
        return specs.compactMap { pattern, replacement in
            guard let regex = try? NSRegularExpression(pattern: pattern) else { return nil }
            return (regex, replacement)
        }
    }()

    public static func mask(_ raw: String) -> (text: String, containsRedaction: Bool) {
        var result = raw
        for entry in tokenPatterns {
            let range = NSRange(result.startIndex..<result.endIndex, in: result)
            result = entry.regex.stringByReplacingMatches(
                in: result,
                options: [],
                range: range,
                withTemplate: entry.replacement
            )
        }
        if let keyValueRegex {
            let nsString = result as NSString
            let fullRange = NSRange(location: 0, length: nsString.length)
            let matches = keyValueRegex.matches(in: result, options: [], range: fullRange)
            if !matches.isEmpty {
                let mutable = NSMutableString(string: result)
                for match in matches.reversed() {
                    let prefixRange = match.range(at: 1)
                    let valueRange = match.range(at: 2)
                    guard prefixRange.location != NSNotFound, valueRange.location != NSNotFound else { continue }
                    let rawValue = nsString.substring(with: valueRange)
                    if isPreservedRedactedMarker(rawValue) {
                        continue
                    }
                    let maskedValue: String
                    if rawValue.hasPrefix("\"") {
                        maskedValue = rawValue.count >= 2 && rawValue.hasSuffix("\"") ? "\"\(token)\"" : "\"\(token)"
                    } else if rawValue.hasPrefix("'") {
                        maskedValue = rawValue.count >= 2 && rawValue.hasSuffix("'") ? "'\(token)'" : "'\(token)"
                    } else {
                        maskedValue = token
                    }
                    mutable.replaceCharacters(in: valueRange, with: maskedValue)
                }
                result = mutable as String
            }
        }
        return (result, containsMarker(result))
    }

    private static func isPreservedRedactedMarker(_ value: String) -> Bool {
        if value == token {
            return true
        }
        guard let serverMarkerRegex else { return false }
        let range = NSRange(value.startIndex..<value.endIndex, in: value)
        guard let match = serverMarkerRegex.firstMatch(in: value, options: [], range: range) else {
            return false
        }
        return match.range.location == 0 && match.range.length == range.length
    }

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
