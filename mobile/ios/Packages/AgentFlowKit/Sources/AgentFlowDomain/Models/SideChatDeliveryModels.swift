import Foundation

public struct SideChatDeliveryOrigin: Codable, Sendable, Equatable, Hashable {
    public let sessionId: String
    public let title: String
    public let turnId: String?

    public init(sessionId: String, title: String, turnId: String? = nil) {
        self.sessionId = sessionId
        self.title = title
        self.turnId = turnId
    }

    public var shortId: String {
        String(sessionId.prefix(8))
    }

    public var displayLabelKo: String {
        let trimmedTitle = title.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmedTitle.isEmpty {
            return "곁가지 대화에서 전달 (\(shortId))"
        }
        return "곁가지 대화에서 전달 · \(trimmedTitle) (\(shortId))"
    }

    public static func parseFallbackPrefix(from text: String) -> SideChatDeliveryOrigin? {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmed.hasPrefix("[From side chat ") else { return nil }
        guard let closeIndex = trimmed.firstIndex(of: "]") else { return nil }
        let start = trimmed.index(trimmed.startIndex, offsetBy: "[From side chat ".count)
        guard start < closeIndex else { return nil }
        let rawId = String(trimmed[start..<closeIndex]).trimmingCharacters(in: .whitespacesAndNewlines)
        guard !rawId.isEmpty else { return nil }
        return SideChatDeliveryOrigin(sessionId: rawId, title: "")
    }
}

public enum SideChatDeliveryStatus: String, Codable, Sendable, Equatable, Hashable {
    case delivered
    case completed
    case started
    case queued
    case interrupted
    case failed

    public init?(wire: String?) {
        guard let normalized = wire?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !normalized.isEmpty else {
            return nil
        }
        self.init(rawValue: normalized)
    }

    public var labelKo: String {
        switch self {
        case .delivered, .completed:
            return "바로 들어감"
        case .started:
            return "새로 시작함"
        case .queued:
            return "줄 섬"
        case .interrupted:
            return "중단됨"
        case .failed:
            return "전달 실패"
        }
    }
}

public enum SideChatComposerInsertPolicy {
    public static func canInsertIntoMainChat(
        isSideChat: Bool,
        parentSessionId: String?,
        parentSession: ProjectSessionSummary? = nil,
        parentLookupKnown: Bool = false,
        hasInsertHandler: Bool = true,
        canCompose: Bool,
        isDisconnected: Bool,
        isArchived: Bool
    ) -> Bool {
        guard isSideChat,
              hasInsertHandler,
              let parentSessionId,
              !parentSessionId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              canCompose,
              !isDisconnected,
              !isArchived else {
            return false
        }
        if parentLookupKnown && parentSession == nil {
            return false
        }
        if let parentSession, parentSession.isArchived {
            return false
        }
        return true
    }

    public static func appendReply(_ reply: String, into existingDraft: String) -> String {
        let trimmedReply = reply.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedReply.isEmpty else { return existingDraft }
        let trimmedExisting = existingDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedExisting.isEmpty else { return trimmedReply }
        return "\(trimmedExisting)\n\n\(trimmedReply)"
    }
}
